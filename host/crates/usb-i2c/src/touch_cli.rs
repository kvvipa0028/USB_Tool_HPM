use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::{ensure, Result};
use clap::{Args, Subcommand, ValueEnum};
use serde_json::{json, Value};
use usb_i2c::{
    device::Device,
    i2c_int::{I2cIntConfig, I2cIntStatus, IntEdge, IntPull, I2C_INT_READ_MAX_BYTES},
    touch::{decode_touch_frame, format_csv_rows, CustomTouchLayout, TouchPreset},
};

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum PresetArg {
    Gt911,
    Ft5x06,
    Cst816,
    Custom,
}

impl From<PresetArg> for TouchPreset {
    fn from(v: PresetArg) -> Self {
        match v {
            PresetArg::Gt911 => Self::Gt911,
            PresetArg::Ft5x06 => Self::Ft5x06,
            PresetArg::Cst816 => Self::Cst816,
            PresetArg::Custom => Self::Custom,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum EdgeArg {
    Falling,
    Rising,
    Both,
}

impl From<EdgeArg> for IntEdge {
    fn from(v: EdgeArg) -> Self {
        match v {
            EdgeArg::Falling => Self::Falling,
            EdgeArg::Rising => Self::Rising,
            EdgeArg::Both => Self::Both,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum PullArg {
    None,
    Up,
    Down,
}

impl From<PullArg> for IntPull {
    fn from(v: PullArg) -> Self {
        match v {
            PullArg::None => Self::None,
            PullArg::Up => Self::Up,
            PullArg::Down => Self::Down,
        }
    }
}

#[derive(Debug, Clone, Args)]
pub struct ArmArgs {
    #[arg(long, value_enum, default_value = "gt911")]
    pub preset: PresetArg,
    #[arg(long, value_parser = super::parse_addr)]
    pub addr: Option<u8>,
    #[arg(long, value_enum)]
    pub edge: Option<EdgeArg>,
    #[arg(long, value_enum)]
    pub pull: Option<PullArg>,
    #[arg(long, num_args = 0.., value_parser = super::parse_hex_byte)]
    pub write: Option<Vec<u8>>,
    #[arg(long)]
    pub read_len: Option<u16>,
    #[arg(long, num_args = 0.., value_parser = super::parse_hex_byte)]
    pub post_write: Option<Vec<u8>>,
    #[arg(long)]
    pub speed: Option<u32>,
    #[arg(long)]
    pub min_interval_us: Option<u32>,
    #[arg(long)]
    pub initial_read: bool,
}

impl ArmArgs {
    pub fn build_config(&self) -> I2cIntConfig {
        let preset: TouchPreset = self.preset.into();
        let mut cfg = preset.default_config();
        if let Some(addr) = self.addr {
            cfg.slave_addr = addr;
        }
        if let Some(edge) = self.edge {
            cfg.edge = edge.into();
        }
        if let Some(pull) = self.pull {
            cfg.pull = pull.into();
        }
        if let Some(write) = &self.write {
            cfg.write_data = write.clone();
        }
        if let Some(read_len) = self.read_len {
            cfg.read_len = read_len;
        }
        if let Some(post_write) = &self.post_write {
            cfg.post_write_data = post_write.clone();
        }
        if let Some(speed) = self.speed {
            cfg.speed_hz = speed;
        }
        if let Some(min_interval_us) = self.min_interval_us {
            cfg.min_interval_us = min_interval_us;
        }
        if self.initial_read {
            cfg.initial_read = true;
        }
        cfg
    }
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Query firmware I2C INT auto-read capabilities and pin assignment.
    Caps,
    /// Query current I2C INT arm state, pin level, and counters.
    Status,
    /// Arm PZ06 external interrupt edge-triggered I2C auto-read.
    Start(ArmArgs),
    /// Disarm PZ06 external interrupt auto-read.
    Stop,
    /// Read currently buffered trigger records.
    Read {
        #[arg(long, default_value_t = 2048)]
        max_bytes: u16,
        #[arg(long, value_enum, default_value = "gt911")]
        preset: PresetArg,
    },
    /// Clear buffered trigger records and counters.
    Clear,
    /// Arm, poll trigger records up to --count or --duration-ms, optionally save CSV, and disarm on exit.
    Watch {
        #[command(flatten)]
        arm: ArmArgs,
        #[arg(long, default_value_t = 20)]
        count: usize,
        #[arg(long, default_value_t = 10_000)]
        duration_ms: u64,
        #[arg(long)]
        csv: Option<PathBuf>,
    },
}

fn status_json(s: &I2cIntStatus) -> Value {
    json!({
        "version": s.version,
        "port": s.port,
        "armed": s.armed,
        "pin_level": s.pin_level,
        "edge": s.edge.as_str(),
        "pull": s.pull.as_str(),
        "slave_addr": s.slave_addr,
        "last_status": s.last_status,
        "irq_count": s.irq_count,
        "completed_count": s.completed_count,
        "error_count": s.error_count,
        "dropped_count": s.dropped_count,
        "queued_records": s.queued_records,
        "queued_bytes": s.queued_bytes,
        "last_hpm_stat": s.last_hpm_stat,
    })
}

fn frame_json(f: &usb_i2c::touch::TouchFrame) -> Value {
    let pts: Vec<Value> = f
        .points
        .iter()
        .map(|p| {
            json!({
                "id": p.id,
                "x": p.x,
                "y": p.y,
                "size": p.size,
                "event": p.event.as_str(),
            })
        })
        .collect();
    json!({
        "preset": f.preset.slug(),
        "gesture": f.gesture,
        "reported_count": f.reported_count,
        "ready": f.ready,
        "points": pts,
    })
}

fn record_json(
    r: &usb_i2c::i2c_int::I2cIntRecord,
    preset: TouchPreset,
    custom: &CustomTouchLayout,
) -> (Value, Option<usb_i2c::touch::TouchFrame>) {
    let decoded = if r.is_ok() || r.post_write_failed() {
        decode_touch_frame(preset, Some(custom), &r.data)
            .ok()
            .flatten()
    } else {
        None
    };
    let val = json!({
        "seq": r.seq,
        "timestamp_us": r.timestamp_us,
        "status": r.status,
        "trigger_flags": r.trigger_flags,
        "rising": r.is_rising(),
        "initial_read": r.is_initial(),
        "post_write_failed": r.post_write_failed(),
        "coalesced": r.coalesced(),
        "hpm_stat": r.hpm_stat,
        "data": r.data,
        "touch": decoded.as_ref().map(frame_json),
    });
    (val, decoded)
}

pub fn run(device: &mut Device, cmd: &Command) -> Result<Value> {
    let caps = device.i2c_int_caps()?;
    if matches!(cmd, Command::Caps) {
        return Ok(match caps {
            Some(c) => json!({
                "supported": true,
                "version": c.version,
                "port_count": c.port_count,
                "edge_mask": c.edge_mask,
                "pull_mask": c.pull_mask,
                "flags": c.flags,
                "max_write_len": c.max_write_len,
                "max_post_write_len": c.max_post_write_len,
                "max_read_len": c.max_read_len,
                "ring_bytes": c.ring_bytes,
                "min_speed_hz": c.min_speed_hz,
                "max_speed_hz": c.max_speed_hz,
                "pin_name": c.pin_name,
            }),
            None => json!({"supported": false}),
        });
    }
    ensure!(caps.is_some(), "firmware does not support I2C INT auto-read");
    let custom = CustomTouchLayout::default();

    match cmd {
        Command::Caps => unreachable!(),
        Command::Status => Ok(status_json(&device.i2c_int_status()?)),
        Command::Start(arm) => {
            let cfg = arm.build_config();
            Ok(status_json(&device.i2c_int_config(&cfg)?))
        }
        Command::Stop => Ok(status_json(&device.i2c_int_config(&I2cIntConfig::disarm())?)),
        Command::Clear => {
            device.i2c_int_clear()?;
            Ok(json!({"cleared": true}))
        }
        Command::Read { max_bytes, preset } => {
            ensure!(
                *max_bytes >= 1 && *max_bytes <= I2C_INT_READ_MAX_BYTES,
                "max-bytes must be 1..={I2C_INT_READ_MAX_BYTES}"
            );
            let res = device.i2c_int_read(*max_bytes)?;
            let preset: TouchPreset = (*preset).into();
            let recs: Vec<Value> = res
                .records
                .iter()
                .map(|r| record_json(r, preset, &custom).0)
                .collect();
            Ok(json!({
                "armed": res.armed,
                "pin_level": res.pin_level,
                "irq_count": res.irq_count,
                "dropped_count": res.dropped_count,
                "remaining_records": res.remaining_records,
                "payload_bytes": res.payload_bytes,
                "records": recs,
            }))
        }
        Command::Watch {
            arm,
            count,
            duration_ms,
            csv,
        } => {
            let cfg = arm.build_config();
            let preset: TouchPreset = arm.preset.into();
            device.i2c_int_config(&cfg)?;

            let deadline = Instant::now() + Duration::from_millis(*duration_ms);
            let mut collected = Vec::new();
            let mut csv_rows = Vec::new();
            let loop_res: Result<()> = (|| {
                while collected.len() < *count && Instant::now() < deadline {
                    let batch = device.i2c_int_read(I2C_INT_READ_MAX_BYTES)?;
                    if batch.records.is_empty() {
                        std::thread::sleep(Duration::from_millis(10));
                        continue;
                    }
                    for r in batch.records {
                        let (val, frame) = record_json(&r, preset, &custom);
                        collected.push(val);
                        if csv.is_some() {
                            csv_rows.push((
                                r.seq,
                                r.timestamp_us,
                                r.status,
                                r.trigger_flags,
                                r.data,
                                frame,
                            ));
                        }
                        if collected.len() >= *count {
                            break;
                        }
                    }
                }
                Ok(())
            })();

            let stop_res = device.i2c_int_config(&I2cIntConfig::disarm());
            loop_res?;
            let final_status = stop_res?;

            if let Some(path) = csv {
                let text = format_csv_rows(&csv_rows);
                std::fs::write(path, text)?;
            }

            Ok(json!({
                "preset": preset.slug(),
                "count": collected.len(),
                "records": collected,
                "final_status": status_json(&final_status),
            }))
        }
    }
}
