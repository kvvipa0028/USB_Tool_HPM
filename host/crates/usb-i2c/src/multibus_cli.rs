use anyhow::{ensure, Result};
use clap::{Subcommand, ValueEnum};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};
use usb_i2c::{
    device::Device,
    flash,
    multibus::{Request, Response, State},
};

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum FlashOp {
    Identify,
    Read,
    Program,
    Erase,
    Verify,
}
#[derive(Debug, Subcommand)]
pub enum Command {
    Caps,
    State,
    Stop,
    /// Run a finite PWM session, optionally sampling the loopback input; stops on exit.
    Pwm {
        #[arg(long, default_value_t = 1000.0)]
        hz: f64,
        #[arg(long, default_value_t = 50.0)]
        duty: f64,
        #[arg(long,default_value_t=2,value_parser=clap::value_parser!(u32).range(1..=3600))]
        seconds: u32,
        #[arg(long)]
        capture: bool,
    },
    /// Sample frequency/duty for a finite session. Does not start PWM.
    Capture {
        #[arg(long,default_value_t=5,value_parser=clap::value_parser!(u32).range(1..=3600))]
        seconds: u32,
        #[arg(long, default_value_t = 3000)]
        timeout_ms: u32,
    },
    Spi {
        #[arg(long, default_value_t = 1_000_000)]
        hz: u32,
        #[arg(long, default_value_t = 0)]
        mode: u8,
        #[arg(long)]
        lsb: bool,
        #[arg(required=true,value_parser=super::parse_hex_byte)]
        data: Vec<u8>,
    },
    /// W25Q128 job; program/erase require --confirm-erasure. A new backup/report directory is always created.
    Flash {
        #[arg(value_enum)]
        operation: FlashOp,
        #[arg(long,default_value="0",value_parser=parse_u32)]
        offset: u32,
        #[arg(long,default_value="4096",value_parser=parse_u32)]
        length: u32,
        #[arg(long)]
        input: Option<PathBuf>,
        #[arg(long, default_value = "outputs/flash-jobs")]
        output_dir: PathBuf,
        #[arg(long, default_value_t = 1_000_000)]
        hz: u32,
        #[arg(long)]
        confirm_erasure: bool,
    },
}
fn parse_u32(s: &str) -> Result<u32, String> {
    if let Some(s) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        u32::from_str_radix(s, 16)
    } else {
        s.parse()
    }
    .map_err(|e| e.to_string())
}
fn state(s: &State) -> Value {
    json!({"pwm_enabled":s.pwm_enabled,"capture_enabled":s.capture_enabled,
    "requested_hz":s.requested_hz(),"requested_millihz":s.requested_millihz,"clock_hz":s.clock_hz,"period_ticks":s.period,"high_ticks":s.high,
    "calculated_output_hz":s.output_hz(),"capture_status":format!("{:?}",s.capture_status),
    "capture_hz":s.capture_hz(),"capture_duty_percent":s.capture_duty(),"capture_period_ticks":s.capture_period,
    "capture_high_ticks":s.capture_high,"sequence":s.sequence,"age_ms":s.age_ms,
    "input_high":s.input_high,"lease_left_ms":s.lease_left_ms,"timeout_ms":s.timeout_ms})
}
fn response(r: Response) -> Value {
    match r {
        Response::Capabilities(Some(c)) => {
            json!({"supported":true,"version":c.version,"max_spi":c.max_spi,"pwm_min_hz":c.pwm_min_hz,"pwm_max_hz":c.pwm_max_hz,
        "spi_min_hz":c.spi_min_hz,"spi_max_hz":c.spi_max_hz,"lease_ms":c.lease_ms,"capture_max_hz":c.capture_max_hz})
        }
        Response::Capabilities(None) => json!({"supported":false}),
        Response::State(s) => state(&s),
        Response::Spi { actual_hz, rx } => json!({"actual_hz":actual_hz,"rx":rx}),
        Response::Alive => json!({"alive":true}),
    }
}
fn capture_samples(device: &mut Device, seconds: u32) -> Result<Vec<Value>> {
    let start = Instant::now();
    let mut samples = vec![];
    while start.elapsed() < Duration::from_secs(u64::from(seconds)) {
        samples.push(response(device.multibus(&Request::State)?));
        std::thread::sleep(Duration::from_millis(250));
    }
    Ok(samples)
}
pub fn run(device: &mut Device, cmd: &Command) -> Result<Value> {
    let caps = device.multibus(&Request::Capabilities)?;
    if matches!(cmd, Command::Caps) {
        return Ok(response(caps));
    }
    let Response::Capabilities(Some(caps)) = caps else {
        anyhow::bail!("firmware does not support multibus");
    };
    match cmd {
        Command::Caps => unreachable!(),
        Command::State => Ok(response(device.multibus(&Request::State)?)),
        Command::Stop => Ok(response(device.multibus(&Request::Stop)?)),
        Command::Spi {
            hz,
            mode,
            lsb,
            data,
        } => Ok(response(device.multibus(&Request::Spi {
            hz: *hz,
            mode: *mode,
            lsb: *lsb,
            tx: data.clone(),
        })?)),
        Command::Pwm {
            hz,
            duty,
            seconds,
            capture,
        } => {
            ensure!(
                duty.is_finite() && (0.0..=100.0).contains(duty),
                "duty must be 0..100 percent"
            );
            let result = (|| -> Result<Value> {
                device.multibus(&Request::pwm(&caps, *hz, *duty).map_err(anyhow::Error::msg)?)?;
                if *capture {
                    device.multibus(&Request::Capture {
                        enabled: true,
                        timeout_ms: 3000,
                    })?;
                }
                Ok(json!({"samples":capture_samples(device,*seconds)?}))
            })();
            let stop = device.multibus(&Request::Stop);
            let value = result?;
            stop?;
            Ok(value)
        }
        Command::Capture {
            seconds,
            timeout_ms,
        } => {
            device.multibus(&Request::Capture {
                enabled: true,
                timeout_ms: *timeout_ms,
            })?;
            let result = capture_samples(device, *seconds);
            let stop = device.multibus(&Request::Capture {
                enabled: false,
                timeout_ms: 0,
            });
            let samples = result?;
            stop?;
            Ok(json!({"samples":samples}))
        }
        Command::Flash {
            operation,
            offset,
            length,
            input,
            output_dir,
            hz,
            confirm_erasure,
        } => {
            ensure!(
                !matches!(operation, FlashOp::Erase | FlashOp::Program) || *confirm_erasure,
                "program/erase require --confirm-erasure after reviewing the 4 KiB rounded range"
            );
            let read_file = || -> Result<Vec<u8>> {
                let p = input
                    .as_ref()
                    .ok_or_else(|| anyhow::anyhow!("--input is required"))?;
                let n = std::fs::metadata(p)?.len();
                ensure!(
                    n > 0 && n <= u64::from(flash::CAPACITY),
                    "BIN must be 1 B..16 MiB"
                );
                Ok(std::fs::read(p)?)
            };
            let op = match operation {
                FlashOp::Identify => flash::Operation::Identify,
                FlashOp::Read => flash::Operation::Read(*length),
                FlashOp::Erase => flash::Operation::Erase(*length),
                FlashOp::Program => flash::Operation::Program(read_file()?),
                FlashOp::Verify => flash::Operation::Verify(read_file()?),
            };
            let r = flash::Request {
                offset: *offset,
                hz: *hz,
                operation: op,
                output_dir: output_dir.clone(),
            };
            r.validate()?;
            let report = flash::execute(device, r, &AtomicBool::new(false), |_| {});
            Ok(report.value())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cli_parses_hex_and_rejects_overflow() {
        assert_eq!(parse_u32("0x100").unwrap(), 256);
        assert!(parse_u32("0x100000000").is_err());
    }
}
