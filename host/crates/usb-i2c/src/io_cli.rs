use anyhow::{ensure, Result};
use clap::{Subcommand, ValueEnum};
use serde_json::{json, Value};
use std::time::{Duration, Instant};
use usb_i2c::{
    device::Device,
    io::{GpioConfig, GpioPull, UartOpenRequest, UartParity, UART_MAX_CHUNK},
};

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum PinDir {
    In,
    Out,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum PullMode {
    None,
    Up,
    Down,
}

impl From<PullMode> for GpioPull {
    fn from(p: PullMode) -> Self {
        match p {
            PullMode::None => Self::None,
            PullMode::Up => Self::Up,
            PullMode::Down => Self::Down,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum ParityArg {
    None,
    Odd,
    Even,
}

impl From<ParityArg> for UartParity {
    fn from(p: ParityArg) -> Self {
        match p {
            ParityArg::None => Self::None,
            ParityArg::Odd => Self::Odd,
            ParityArg::Even => Self::Even,
        }
    }
}

#[derive(Debug, Subcommand)]
pub enum GpioCommand {
    Caps,
    State,
    Set {
        #[arg(long, value_parser = clap::value_parser!(u8).range(0..=7))]
        pin: u8,
        #[arg(long, value_enum)]
        dir: PinDir,
        #[arg(long, value_parser = clap::value_parser!(u8).range(0..=1), default_value_t = 0)]
        level: u8,
        #[arg(long, value_enum, default_value = "none")]
        pull: PullMode,
    },
    Reset,
}

#[derive(Debug, Subcommand)]
pub enum UartCommand {
    Caps,
    Open {
        #[arg(long, default_value_t = 115_200)]
        baud: u32,
        #[arg(long, default_value_t = 8)]
        data_bits: u8,
        #[arg(long, value_enum, default_value = "none")]
        parity: ParityArg,
        #[arg(long, default_value_t = 1)]
        stop_bits: u8,
    },
    Close,
    Status,
    Write {
        #[arg(long)]
        text: Option<String>,
        #[arg(value_parser = super::parse_hex_byte)]
        hex: Vec<u8>,
    },
    Read {
        #[arg(long, default_value_t = 1024)]
        max_len: u16,
    },
    Clear,
    /// Open UART1, write pattern bytes, read back via PC24<->PC25 loopback, and close.
    Loopback {
        #[arg(long, default_value_t = 115_200)]
        baud: u32,
        #[arg(long, default_value_t = 8)]
        data_bits: u8,
        #[arg(long, value_enum, default_value = "none")]
        parity: ParityArg,
        #[arg(long, default_value_t = 1)]
        stop_bits: u8,
        #[arg(long, default_value_t = 64)]
        bytes: usize,
    },
}

fn gpio_state_json(s: &usb_i2c::io::GpioState) -> Value {
    json!({
        "version": s.version,
        "pin_count": s.pin_count,
        "dir_mask": s.dir_mask,
        "out_mask": s.out_mask,
        "in_mask": s.in_mask,
        "pull_up_mask": s.pull_up_mask,
        "pull_down_mask": s.pull_down_mask,
    })
}

pub fn run_gpio(device: &mut Device, cmd: &GpioCommand) -> Result<Value> {
    let caps = device.gpio_caps()?;
    if matches!(cmd, GpioCommand::Caps) {
        return Ok(match caps {
            Some(c) => json!({
                "supported": true,
                "version": c.version,
                "pin_count": c.pin_count,
                "supports_pull_up": c.supports_pull_up,
                "supports_pull_down": c.supports_pull_down,
                "valid_mask": c.valid_mask,
            }),
            None => json!({"supported": false}),
        });
    }
    let Some(caps) = caps else {
        anyhow::bail!("firmware does not support GPIO");
    };
    match cmd {
        GpioCommand::Caps => unreachable!(),
        GpioCommand::State => Ok(gpio_state_json(&device.gpio_state()?)),
        GpioCommand::Reset => Ok(gpio_state_json(&device.gpio_reset()?)),
        GpioCommand::Set {
            pin,
            dir,
            level,
            pull,
        } => {
            let bit = 1u32 << *pin;
            ensure!(caps.valid_mask & bit != 0, "pin D{pin} unsupported");
            let cfg = GpioConfig {
                apply_mask: bit,
                dir_mask: if matches!(dir, PinDir::Out) { bit } else { 0 },
                out_mask: if *level != 0 { bit } else { 0 },
                pull_up_mask: if matches!(pull, PullMode::Up) { bit } else { 0 },
                pull_down_mask: if matches!(pull, PullMode::Down) { bit } else { 0 },
            };
            Ok(gpio_state_json(&device.gpio_config(&cfg)?))
        }
    }
}

pub fn run_uart(device: &mut Device, cmd: &UartCommand) -> Result<Value> {
    let caps = device.uart_caps()?;
    if matches!(cmd, UartCommand::Caps) {
        return Ok(match caps {
            Some(c) => json!({
                "supported": true,
                "version": c.version,
                "port_count": c.port_count,
                "supports_7bit": c.supports_7bit,
                "supports_8bit": c.supports_8bit,
                "supports_parity": c.supports_parity,
                "supports_2stop": c.supports_2stop,
                "supports_rts_cts": c.supports_rts_cts,
                "min_baud": c.min_baud,
                "max_baud": c.max_baud,
                "max_tx_chunk": c.max_tx_chunk,
                "max_rx_chunk": c.max_rx_chunk,
                "rx_buf_size": c.rx_buf_size,
            }),
            None => json!({"supported": false}),
        });
    }
    ensure!(caps.is_some(), "firmware does not support UART");
    match cmd {
        UartCommand::Caps => unreachable!(),
        UartCommand::Open {
            baud,
            data_bits,
            parity,
            stop_bits,
        } => {
            let opened = device.uart_open(&UartOpenRequest {
                channel: 0,
                data_bits: *data_bits,
                parity: (*parity).into(),
                stop_bits: *stop_bits,
                baud: *baud,
                rts_cts: false,
            })?;
            Ok(json!({
                "channel": opened.channel,
                "open": opened.open,
                "actual_baud": opened.actual_baud,
                "clock_hz": opened.clock_hz,
            }))
        }
        UartCommand::Close => {
            device.uart_close(0)?;
            Ok(json!({"channel": 0, "open": false}))
        }
        UartCommand::Status => {
            let st = device.uart_status(0)?;
            Ok(json!({
                "channel": st.channel,
                "open": st.open,
                "data_bits": st.data_bits,
                "parity": st.parity as u8,
                "stop_bits": st.stop_bits,
                "baud": st.baud,
                "rx_available": st.rx_available,
                "rx_dropped": st.rx_dropped,
                "rx_errors": st.rx_errors,
                "tx_total": st.tx_total,
            }))
        }
        UartCommand::Write { text, hex } => {
            let bytes = match (text, hex.is_empty()) {
                (Some(t), true) => t.as_bytes().to_vec(),
                (None, false) => hex.clone(),
                (Some(_), false) => anyhow::bail!("provide either --text or hex bytes, not both"),
                (None, true) => anyhow::bail!("provide --text or hex bytes"),
            };
            let st = device.uart_status(0)?;
            let baud = if st.open && st.baud > 0 {
                st.baud
            } else {
                115_200
            };
            let res = device.uart_write(0, &bytes, baud)?;
            Ok(json!({"written": res.written, "rx_available": res.rx_available}))
        }
        UartCommand::Read { max_len } => {
            let res = device.uart_read(0, *max_len)?;
            Ok(json!({
                "count": res.data.len(),
                "remaining": res.remaining,
                "rx_dropped": res.rx_dropped,
                "rx_errors": res.rx_errors,
                "data": res.data,
                "text": String::from_utf8_lossy(&res.data),
            }))
        }
        UartCommand::Clear => {
            device.uart_clear(0)?;
            Ok(json!({"cleared": true}))
        }
        UartCommand::Loopback {
            baud,
            data_bits,
            parity,
            stop_bits,
            bytes,
        } => {
            ensure!(*bytes > 0 && *bytes <= 4096, "bytes must be 1..=4096");
            let mask = if *data_bits == 7 { 0x7Fu8 } else { 0xFFu8 };
            let pattern: Vec<u8> = (0..*bytes)
                .map(|i| (((i * 37 + 0x11) & 0xFF) as u8) & mask)
                .collect();
            let opened = device.uart_open(&UartOpenRequest {
                channel: 0,
                data_bits: *data_bits,
                parity: (*parity).into(),
                stop_bits: *stop_bits,
                baud: *baud,
                rts_cts: false,
            })?;
            let result = (|| -> Result<Value> {
                let mut rx = Vec::with_capacity(*bytes);
                let mut pos = 0usize;
                while pos < pattern.len() {
                    let chunk = &pattern[pos..(pos + UART_MAX_CHUNK).min(pattern.len())];
                    device.uart_write(0, chunk, *baud)?;
                    pos += chunk.len();
                    let deadline = Instant::now() + Duration::from_millis(1000);
                    while rx.len() < pos && Instant::now() < deadline {
                        let r = device.uart_read(0, UART_MAX_CHUNK as u16)?;
                        ensure!(
                            r.rx_dropped == 0 && r.rx_errors == 0,
                            "uart loopback error: dropped={}, errors={}",
                            r.rx_dropped,
                            r.rx_errors
                        );
                        rx.extend_from_slice(&r.data);
                        if rx.len() < pos {
                            std::thread::sleep(Duration::from_millis(2));
                        }
                    }
                }
                let st = device.uart_status(0)?;
                ensure!(
                    rx == pattern,
                    "uart loopback mismatch: sent {} B, got {} B",
                    pattern.len(),
                    rx.len()
                );
                Ok(json!({
                    "baud": *baud,
                    "actual_baud": opened.actual_baud,
                    "clock_hz": opened.clock_hz,
                    "data_bits": *data_bits,
                    "parity": (*parity) as u8,
                    "stop_bits": *stop_bits,
                    "bytes": *bytes,
                    "matched": true,
                    "rx_dropped": st.rx_dropped,
                    "rx_errors": st.rx_errors,
                }))
            })();
            let close_res = device.uart_close(0);
            let value = result?;
            close_res?;
            Ok(value)
        }
    }
}
