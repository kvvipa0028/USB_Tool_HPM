//! I2C batch command sequences (write / read / write_read / delay + repeat).
//!
//! Shared between the CLI (`usb-i2c seq`), GUI (`Page::I2c` 命令序列), and tests.
//! Failed writes that leave `result_unknown` or `session_invalidated` abort
//! immediately and are never replayed automatically.

use std::fmt::Write as _;
use std::time::{Duration, Instant};

use serde_json::{json, Map, Value};

use crate::device::Device;
use crate::proto::{Capabilities, TransferRequest};

pub const FORMAT_NAME: &str = "usb-i2c-sequence";
pub const FORMAT_VERSION: u32 = 1;
pub const MAX_STEPS: usize = 256;
pub const MAX_DELAY_MS: u32 = 60_000;
pub const MAX_REPEAT: u32 = 100_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepKind {
    Write,
    Read,
    WriteRead,
    Delay,
}

impl StepKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Write => "write",
            Self::Read => "read",
            Self::WriteRead => "write_read",
            Self::Delay => "delay",
        }
    }

    pub fn parse(s: &str) -> Result<Self, String> {
        match s.trim().to_ascii_lowercase().as_str() {
            "write" => Ok(Self::Write),
            "read" => Ok(Self::Read),
            "write_read" | "wr" => Ok(Self::WriteRead),
            "delay" | "sleep" | "wait" => Ok(Self::Delay),
            other => Err(format!(
                "unsupported step kind '{other}'; expected write, read, write_read, or delay"
            )),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    pub enabled: bool,
    pub label: String,
    pub kind: StepKind,
    pub addr: u8,
    pub wdata: Vec<u8>,
    pub rlen: usize,
    pub delay_ms: u32,
    pub speed_hz: Option<u32>,
}

impl Step {
    pub fn transfer_request(&self, port: u8, default_speed_hz: u32) -> Option<TransferRequest> {
        let speed_hz = self.speed_hz.unwrap_or(default_speed_hz);
        match self.kind {
            StepKind::Write => Some(TransferRequest {
                port,
                addr: self.addr,
                wdata: self.wdata.clone(),
                rlen: 0,
                speed_hz,
            }),
            StepKind::Read => Some(TransferRequest {
                port,
                addr: self.addr,
                wdata: Vec::new(),
                rlen: self.rlen,
                speed_hz,
            }),
            StepKind::WriteRead => Some(TransferRequest {
                port,
                addr: self.addr,
                wdata: self.wdata.clone(),
                rlen: self.rlen,
                speed_hz,
            }),
            StepKind::Delay => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RepeatMode {
    Once,
    Count(u32),
    Infinite,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sequence {
    pub name: String,
    pub default_speed_hz: u32,
    pub repeat: RepeatMode,
    pub stop_on_error: bool,
    pub steps: Vec<Step>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StepOutcome {
    Ok(Vec<u8>),
    DelayDone(u32),
    Err {
        message: String,
        result_unknown: bool,
        session_invalidated: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StepRecord {
    pub round: u32,
    pub step_index: usize,
    pub label: String,
    pub kind: StepKind,
    pub addr: Option<u8>,
    pub speed_hz: Option<u32>,
    pub elapsed_ms: u64,
    pub outcome: StepOutcome,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunReport {
    pub completed: bool,
    pub cancelled: bool,
    pub rounds_completed: u32,
    pub steps_executed: usize,
    pub steps_failed: usize,
    pub aborted_reason: Option<String>,
    pub records: Vec<StepRecord>,
}

impl Sequence {
    pub fn validate(&self, caps: &Capabilities) -> Result<(), String> {
        caps.validate_transfer(&TransferRequest {
            port: 0,
            addr: 0x50,
            wdata: vec![0],
            rlen: 0,
            speed_hz: self.default_speed_hz,
        })
        .map_err(|e| format!("default speed_hz {}: {e}", self.default_speed_hz))?;

        match self.repeat {
            RepeatMode::Once | RepeatMode::Infinite => {}
            RepeatMode::Count(n) if (1..=MAX_REPEAT).contains(&n) => {}
            RepeatMode::Count(n) => {
                return Err(format!("repeat count {n} must be within 1..={MAX_REPEAT}"));
            }
        }

        if self.steps.len() > MAX_STEPS {
            return Err(format!("step count {} exceeds maximum {MAX_STEPS}", self.steps.len()));
        }

        let mut enabled_count = 0usize;
        for (idx, step) in self.steps.iter().enumerate() {
            if !step.enabled {
                continue;
            }
            enabled_count += 1;
            let no = idx + 1;
            match step.kind {
                StepKind::Delay => {
                    if step.delay_ms > MAX_DELAY_MS {
                        return Err(format!(
                            "step {no}: delay_ms {} exceeds maximum {MAX_DELAY_MS}",
                            step.delay_ms
                        ));
                    }
                }
                StepKind::Write | StepKind::Read | StepKind::WriteRead => {
                    if !(0x08..=0x77).contains(&step.addr) {
                        return Err(format!(
                            "step {no}: I2C 7-bit address 0x{:02x} must be 0x08..=0x77",
                            step.addr
                        ));
                    }
                    match step.kind {
                        StepKind::Write => {
                            if step.wdata.is_empty() {
                                return Err(format!("step {no}: write step requires non-empty data"));
                            }
                            if step.rlen != 0 {
                                return Err(format!("step {no}: write step must not set read_len"));
                            }
                        }
                        StepKind::Read => {
                            if !step.wdata.is_empty() {
                                return Err(format!("step {no}: read step must not set write_hex"));
                            }
                            if step.rlen == 0 {
                                return Err(format!("step {no}: read step requires read_len > 0"));
                            }
                        }
                        StepKind::WriteRead => {
                            if step.wdata.is_empty() || step.rlen == 0 {
                                return Err(format!(
                                    "step {no}: write_read step requires non-empty data and read_len > 0"
                                ));
                            }
                        }
                        StepKind::Delay => unreachable!(),
                    }
                    let req = step
                        .transfer_request(0, self.default_speed_hz)
                        .expect("transfer step");
                    caps.validate_transfer(&req)
                        .map_err(|e| format!("step {no}: {e}"))?;
                }
            }
        }
        if enabled_count == 0 {
            return Err("sequence must contain at least one enabled step".into());
        }
        Ok(())
    }

    pub fn to_json_value(&self) -> Value {
        let (repeat_obj, _) = match self.repeat {
            RepeatMode::Once => (json!({ "mode": "once", "count": 1 }), 1u32),
            RepeatMode::Count(n) => (json!({ "mode": "count", "count": n }), n),
            RepeatMode::Infinite => (json!({ "mode": "infinite", "count": 1 }), 1),
        };
        let steps: Vec<Value> = self
            .steps
            .iter()
            .map(|s| {
                let mut obj = Map::new();
                obj.insert("enabled".into(), Value::Bool(s.enabled));
                if !s.label.is_empty() {
                    obj.insert("label".into(), Value::String(s.label.clone()));
                }
                obj.insert("kind".into(), Value::String(s.kind.as_str().into()));
                match s.kind {
                    StepKind::Delay => {
                        obj.insert("delay_ms".into(), Value::from(s.delay_ms));
                    }
                    StepKind::Write | StepKind::Read | StepKind::WriteRead => {
                        obj.insert("addr".into(), Value::String(format!("0x{:02x}", s.addr)));
                        if matches!(s.kind, StepKind::Write | StepKind::WriteRead) {
                            obj.insert("write_hex".into(), Value::String(format_hex(&s.wdata)));
                        }
                        if matches!(s.kind, StepKind::Read | StepKind::WriteRead) {
                            obj.insert("read_len".into(), Value::from(s.rlen));
                        }
                        if let Some(hz) = s.speed_hz {
                            obj.insert("speed_hz".into(), Value::from(hz));
                        }
                    }
                }
                Value::Object(obj)
            })
            .collect();
        json!({
            "format": FORMAT_NAME,
            "version": FORMAT_VERSION,
            "name": self.name,
            "default_speed_hz": self.default_speed_hz,
            "repeat": repeat_obj,
            "stop_on_error": self.stop_on_error,
            "steps": steps,
        })
    }

    pub fn to_json_pretty(&self) -> String {
        serde_json::to_string_pretty(&self.to_json_value()).unwrap_or_default()
    }

    pub fn from_json_str(raw: &str) -> Result<Self, String> {
        let root: Value = serde_json::from_str(raw).map_err(|e| format!("invalid JSON: {e}"))?;
        let obj = root
            .as_object()
            .ok_or_else(|| "sequence root must be a JSON object".to_string())?;
        if let Some(fmt) = obj.get("format").and_then(Value::as_str) {
            if fmt != FORMAT_NAME {
                return Err(format!("unsupported sequence format '{fmt}'"));
            }
        }
        if let Some(ver) = obj.get("version").and_then(Value::as_u64) {
            if ver != u64::from(FORMAT_VERSION) {
                return Err(format!("unsupported sequence format version {ver}"));
            }
        }
        let name = obj
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("I2C Sequence")
            .to_string();
        let default_speed_hz = obj
            .get("default_speed_hz")
            .and_then(Value::as_u64)
            .map(|v| u32::try_from(v).map_err(|_| "default_speed_hz out of u32 range".to_string()))
            .transpose()?
            .unwrap_or(100_000);
        let stop_on_error = obj
            .get("stop_on_error")
            .and_then(Value::as_bool)
            .unwrap_or(true);

        let repeat = match obj.get("repeat") {
            None => RepeatMode::Once,
            Some(Value::String(s)) => match s.trim().to_ascii_lowercase().as_str() {
                "once" => RepeatMode::Once,
                "infinite" => RepeatMode::Infinite,
                other => return Err(format!("unsupported repeat mode '{other}'")),
            },
            Some(Value::Number(n)) => {
                let c = n
                    .as_u64()
                    .and_then(|v| u32::try_from(v).ok())
                    .ok_or_else(|| "invalid repeat count".to_string())?;
                if c <= 1 {
                    RepeatMode::Once
                } else {
                    RepeatMode::Count(c)
                }
            }
            Some(Value::Object(rep)) => {
                let mode = rep
                    .get("mode")
                    .and_then(Value::as_str)
                    .unwrap_or("once")
                    .trim()
                    .to_ascii_lowercase();
                match mode.as_str() {
                    "once" => RepeatMode::Once,
                    "infinite" => RepeatMode::Infinite,
                    "count" => {
                        let c = rep
                            .get("count")
                            .and_then(Value::as_u64)
                            .and_then(|v| u32::try_from(v).ok())
                            .ok_or_else(|| "repeat count mode requires integer count".to_string())?;
                        RepeatMode::Count(c)
                    }
                    other => return Err(format!("unsupported repeat mode '{other}'")),
                }
            }
            Some(_) => return Err("repeat must be string, integer, or object".into()),
        };

        let raw_steps = obj
            .get("steps")
            .and_then(Value::as_array)
            .ok_or_else(|| "sequence requires a 'steps' array".to_string())?;
        let mut steps = Vec::with_capacity(raw_steps.len());
        for (idx, item) in raw_steps.iter().enumerate() {
            let no = idx + 1;
            let step = item
                .as_object()
                .ok_or_else(|| format!("step {no} must be a JSON object"))?;
            let enabled = step.get("enabled").and_then(Value::as_bool).unwrap_or(true);
            let label = step
                .get("label")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let kind_str = step
                .get("kind")
                .and_then(Value::as_str)
                .ok_or_else(|| format!("step {no}: missing 'kind'"))?;
            let kind = StepKind::parse(kind_str).map_err(|e| format!("step {no}: {e}"))?;
            let addr = match step.get("addr") {
                None => {
                    if kind == StepKind::Delay {
                        0x50
                    } else {
                        return Err(format!("step {no}: missing 'addr'"));
                    }
                }
                Some(Value::Number(n)) => n
                    .as_u64()
                    .and_then(|v| u8::try_from(v).ok())
                    .ok_or_else(|| format!("step {no}: invalid numeric addr"))?,
                Some(Value::String(s)) => parse_addr_str(s).map_err(|e| format!("step {no}: {e}"))?,
                Some(_) => return Err(format!("step {no}: addr must be hex string or integer")),
            };
            let wdata = match step.get("write_hex") {
                None => Vec::new(),
                Some(Value::String(s)) => parse_hex_bytes(s).map_err(|e| format!("step {no}: {e}"))?,
                Some(_) => return Err(format!("step {no}: write_hex must be a string")),
            };
            let rlen = match step.get("read_len") {
                None => 0,
                Some(Value::Number(n)) => n
                    .as_u64()
                    .and_then(|v| usize::try_from(v).ok())
                    .ok_or_else(|| format!("step {no}: invalid read_len"))?,
                Some(_) => return Err(format!("step {no}: read_len must be an integer")),
            };
            let delay_ms = match step.get("delay_ms") {
                None => 0,
                Some(Value::Number(n)) => n
                    .as_u64()
                    .and_then(|v| u32::try_from(v).ok())
                    .ok_or_else(|| format!("step {no}: invalid delay_ms"))?,
                Some(_) => return Err(format!("step {no}: delay_ms must be an integer")),
            };
            let speed_hz = match step.get("speed_hz") {
                None | Some(Value::Null) => None,
                Some(Value::Number(n)) => Some(
                    n.as_u64()
                        .and_then(|v| u32::try_from(v).ok())
                        .ok_or_else(|| format!("step {no}: invalid speed_hz"))?,
                ),
                Some(_) => return Err(format!("step {no}: speed_hz must be an integer or null")),
            };
            steps.push(Step {
                enabled,
                label,
                kind,
                addr,
                wdata,
                rlen,
                delay_ms,
                speed_hz,
            });
        }

        Ok(Self {
            name,
            default_speed_hz,
            repeat,
            stop_on_error,
            steps,
        })
    }
}

pub fn parse_addr_str(s: &str) -> Result<u8, String> {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return Err("empty address".into());
    }
    let val = if let Some(hex) = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
    {
        u16::from_str_radix(hex, 16).map_err(|_| format!("invalid hex address '{trimmed}'"))?
    } else {
        trimmed
            .parse::<u16>()
            .map_err(|_| format!("invalid decimal address '{trimmed}'"))?
    };
    if !(0x08..=0x77).contains(&val) {
        return Err(format!(
            "7-bit I2C address 0x{val:02x} must be within 0x08..=0x77"
        ));
    }
    Ok(val as u8)
}

pub fn parse_hex_bytes(s: &str) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    for tok in s.split(|c: char| c.is_whitespace() || c == ',' || c == ';') {
        let tok = tok.trim();
        if tok.is_empty() {
            continue;
        }
        let hex = tok
            .strip_prefix("0x")
            .or_else(|| tok.strip_prefix("0X"))
            .unwrap_or(tok);
        if hex.len() > 2 && hex.len().is_multiple_of(2) {
            for i in (0..hex.len()).step_by(2) {
                let b = u8::from_str_radix(&hex[i..i + 2], 16)
                    .map_err(|_| format!("invalid hex byte '{tok}'"))?;
                out.push(b);
            }
        } else {
            let b = u8::from_str_radix(hex, 16)
                .map_err(|_| format!("invalid hex byte '{tok}'"))?;
            out.push(b);
        }
    }
    Ok(out)
}

pub fn format_hex(bytes: &[u8]) -> String {
    let mut out = String::new();
    for (idx, b) in bytes.iter().enumerate() {
        if idx > 0 {
            out.push(' ');
        }
        let _ = write!(&mut out, "{b:02X}");
    }
    out
}

pub fn run_on_device(
    device: &mut Device,
    seq: &Sequence,
    port: u8,
    mut cancelled: impl FnMut() -> bool,
    mut on_step: impl FnMut(&StepRecord),
) -> Result<RunReport, String> {
    seq.validate(device.capabilities())?;
    let total_rounds = match seq.repeat {
        RepeatMode::Once => Some(1),
        RepeatMode::Count(n) => Some(n),
        RepeatMode::Infinite => None,
    };

    let mut report = RunReport {
        completed: false,
        cancelled: false,
        rounds_completed: 0,
        steps_executed: 0,
        steps_failed: 0,
        aborted_reason: None,
        records: Vec::new(),
    };

    let mut round = 1u32;
    'outer: loop {
        if let Some(limit) = total_rounds {
            if round > limit {
                report.completed = true;
                break;
            }
        }
        for (idx, step) in seq.steps.iter().enumerate() {
            if !step.enabled {
                continue;
            }
            if cancelled() {
                report.cancelled = true;
                report.aborted_reason = Some("cancelled by caller".into());
                break 'outer;
            }
            let started = Instant::now();
            let (addr, speed_hz, outcome) = match step.transfer_request(port, seq.default_speed_hz)
            {
                Some(req) => match device.i2c(&req) {
                    Ok(data) => (Some(req.addr), Some(req.speed_hz), StepOutcome::Ok(data)),
                    Err(e) => (
                        Some(req.addr),
                        Some(req.speed_hz),
                        StepOutcome::Err {
                            message: e.message,
                            result_unknown: e.result_unknown,
                            session_invalidated: e.session_invalidated,
                        },
                    ),
                },
                None => {
                    if step.delay_ms > 0 {
                        std::thread::sleep(Duration::from_millis(u64::from(step.delay_ms)));
                    }
                    (None, None, StepOutcome::DelayDone(step.delay_ms))
                }
            };
            let elapsed_ms = started.elapsed().as_millis() as u64;
            report.steps_executed += 1;

            let mut fatal_abort = None;
            if let StepOutcome::Err {
                message,
                result_unknown,
                session_invalidated,
            } = &outcome
            {
                report.steps_failed += 1;
                if *result_unknown || *session_invalidated {
                    fatal_abort = Some(format!(
                        "aborted without retry (result_unknown={result_unknown}, session_invalidated={session_invalidated}): {message}"
                    ));
                } else if seq.stop_on_error {
                    fatal_abort = Some(format!("stopped on error: {message}"));
                }
            }

            let rec = StepRecord {
                round,
                step_index: idx,
                label: step.label.clone(),
                kind: step.kind,
                addr,
                speed_hz,
                elapsed_ms,
                outcome,
            };
            on_step(&rec);
            report.records.push(rec);

            if let Some(reason) = fatal_abort {
                report.aborted_reason = Some(reason);
                break 'outer;
            }
        }
        report.rounds_completed = round;
        round += 1;
    }

    Ok(report)
}

pub fn report_to_json(seq: &Sequence, report: &RunReport, offline: bool) -> Value {
    let recs: Vec<Value> = report
        .records
        .iter()
        .map(|r| {
            let outcome = match &r.outcome {
                StepOutcome::Ok(data) => json!({
                    "ok": true,
                    "data": data,
                    "data_hex": format_hex(data),
                }),
                StepOutcome::DelayDone(ms) => json!({
                    "ok": true,
                    "delay_ms": ms,
                }),
                StepOutcome::Err {
                    message,
                    result_unknown,
                    session_invalidated,
                } => json!({
                    "ok": false,
                    "error": message,
                    "result_unknown": result_unknown,
                    "session_invalidated": session_invalidated,
                }),
            };
            json!({
                "round": r.round,
                "step": r.step_index + 1,
                "label": r.label,
                "kind": r.kind.as_str(),
                "addr": r.addr.map(|a| format!("0x{a:02x}")),
                "speed_hz": r.speed_hz,
                "elapsed_ms": r.elapsed_ms,
                "outcome": outcome,
            })
        })
        .collect();
    json!({
        "name": seq.name,
        "source": if offline { "offline_model" } else { "usb" },
        "completed": report.completed,
        "cancelled": report.cancelled,
        "rounds_completed": report.rounds_completed,
        "steps_executed": report.steps_executed,
        "steps_failed": report.steps_failed,
        "aborted_reason": report.aborted_reason,
        "records": recs,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_seq() -> Sequence {
        Sequence {
            name: "eeprom-check".into(),
            default_speed_hz: 100_000,
            repeat: RepeatMode::Count(2),
            stop_on_error: true,
            steps: vec![
                Step {
                    enabled: true,
                    label: "write bytes".into(),
                    kind: StepKind::Write,
                    addr: 0x50,
                    wdata: vec![0x10, 0xAA, 0x55],
                    rlen: 0,
                    delay_ms: 0,
                    speed_hz: None,
                },
                Step {
                    enabled: true,
                    label: "settle".into(),
                    kind: StepKind::Delay,
                    addr: 0x50,
                    wdata: Vec::new(),
                    rlen: 0,
                    delay_ms: 2,
                    speed_hz: None,
                },
                Step {
                    enabled: true,
                    label: "read back".into(),
                    kind: StepKind::WriteRead,
                    addr: 0x50,
                    wdata: vec![0x10],
                    rlen: 2,
                    delay_ms: 0,
                    speed_hz: Some(400_000),
                },
            ],
        }
    }

    #[test]
    fn json_round_trip_and_validation() {
        let seq = sample_seq();
        let raw = seq.to_json_pretty();
        let decoded = Sequence::from_json_str(&raw).unwrap();
        assert_eq!(decoded, seq);

        let offline_caps = Device::offline().capabilities().clone();
        assert!(decoded.validate(&offline_caps).is_ok());

        let legacy_caps = Capabilities::legacy();
        assert!(decoded.validate(&legacy_caps).is_err());

        let mut empty = seq.clone();
        empty.steps.iter_mut().for_each(|s| s.enabled = false);
        assert!(empty.validate(&offline_caps).is_err());

        let mut bad_addr = seq;
        bad_addr.steps[0].addr = 0x05;
        assert!(bad_addr.validate(&offline_caps).is_err());
    }

    #[test]
    fn offline_sequence_runs_multiple_rounds_and_stops_on_error() {
        let mut dev = Device::offline();
        let seq = sample_seq();
        let mut seen = Vec::new();
        let report = run_on_device(&mut dev, &seq, 0, || false, |rec| seen.push(rec.clone())).unwrap();
        assert!(report.completed);
        assert_eq!(report.rounds_completed, 2);
        assert_eq!(report.steps_executed, 6);
        assert_eq!(report.steps_failed, 0);
        assert_eq!(seen.len(), 6);
        assert_eq!(seen[2].outcome, StepOutcome::Ok(vec![0xAA, 0x55]));

        // Missing device 0x48 stops immediately when stop_on_error=true,
        // or continues across steps when stop_on_error=false.
        let err_seq = Sequence {
            name: "missing".into(),
            default_speed_hz: 100_000,
            repeat: RepeatMode::Once,
            stop_on_error: true,
            steps: vec![
                Step {
                    enabled: true,
                    label: "nack".into(),
                    kind: StepKind::Read,
                    addr: 0x48,
                    wdata: Vec::new(),
                    rlen: 2,
                    delay_ms: 0,
                    speed_hz: None,
                },
                Step {
                    enabled: true,
                    label: "should-not-run".into(),
                    kind: StepKind::WriteRead,
                    addr: 0x50,
                    wdata: vec![0x10],
                    rlen: 2,
                    delay_ms: 0,
                    speed_hz: None,
                },
            ],
        };
        let stopped = run_on_device(&mut dev, &err_seq, 0, || false, |_| {}).unwrap();
        assert!(!stopped.completed);
        assert_eq!(stopped.steps_executed, 1);
        assert_eq!(stopped.steps_failed, 1);

        let mut cont = err_seq;
        cont.stop_on_error = false;
        let continued = run_on_device(&mut dev, &cont, 0, || false, |_| {}).unwrap();
        assert!(continued.completed);
        assert_eq!(continued.steps_executed, 2);
        assert_eq!(continued.steps_failed, 1);
        assert_eq!(continued.records[1].outcome, StepOutcome::Ok(vec![0xAA, 0x55]));
    }
}
