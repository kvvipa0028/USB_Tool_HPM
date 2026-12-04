//! Physical SSD1306 session/cancellation and bounded continuous-write checks.
//! This is a bench harness, not a substitute for waveform or readback oracles.
use anyhow::{ensure, Context, Result};
use clap::{Parser, ValueEnum};
use nusb::{
    transfer::{Bulk, In, Out},
    MaybeFuture,
};
use serde_json::{json, Value};
use std::{
    io::{self, Write},
    path::PathBuf,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use usb_i2c::{
    bridge::{list_devices, Bridge},
    control::{PortActivity, PortRole},
    device::Device,
    proto::TransferRequest,
};

#[derive(Clone, Copy, ValueEnum)]
enum Mode {
    Session,
    Soak,
    UsbBoundary,
    ResetDuringWrite,
}

#[derive(Parser)]
struct Args {
    #[arg(long, value_enum)]
    mode: Mode,
    /// Total soak duration, split equally between requested 100 and 400 kHz.
    #[arg(long, default_value_t = 600, value_parser = clap::value_parser!(u64).range(2..=3600))]
    seconds: u64,
    #[arg(long)]
    report: PathBuf,
}

fn save(args: &Args, report: &Value) -> Result<()> {
    std::fs::write(&args.report, serde_json::to_vec_pretty(report)?)?;
    Ok(())
}

fn request(speed: u32, bytes: Vec<u8>) -> TransferRequest {
    TransferRequest {
        port: 0,
        addr: 0x3C,
        speed_hz: speed,
        wdata: bytes,
        rlen: 0,
    }
}

fn record(report: &mut Value, id: &str, detail: Value) {
    report["cases"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id": id, "status": "PASS", "detail": detail}));
}

fn run(args: &Args, report: &mut Value) -> Result<()> {
    let usb_info = nusb::list_devices()
        .wait()?
        .filter(|d| d.vendor_id() == 0x1209 && d.product_id() == 0x0001)
        .collect::<Vec<_>>();
    ensure!(usb_info.len() == 1, "exactly one USB-I2C bridge required");
    let usb = usb_info[0].open().wait()?;
    let iface = usb.claim_interface(0).wait()?;
    let out = iface.endpoint::<Bulk, Out>(0x01)?;
    let inp = iface.endpoint::<Bulk, In>(0x81)?;
    report["usb"] = json!({"speed": format!("{:?}", usb.speed()),
        "out_max_packet_size": out.max_packet_size(), "in_max_packet_size": inp.max_packet_size()});
    drop((out, inp, iface, usb));
    let devices = list_devices()?;
    ensure!(devices.len() == 1, "exactly one USB-I2C bridge required");
    let serial = &devices[0].serial;
    let mut device = Device::open_usb(Some(serial))?;
    let state = device.port_state(0)?;
    ensure!(
        state.config.role == PortRole::Master && state.activity == PortActivity::Idle,
        "CH0 is not an idle master"
    );
    report["firmware"] = json!(device.ping_line()?);

    match args.mode {
        Mode::ResetDuringWrite => {
            // The orchestrator resets the physical bridge after this marker.
            // This exercises reset-induced USB loss, not a cable-disconnect oracle.
            println!("READY-FOR-RESET");
            io::stdout().flush()?;
            let started = Instant::now();
            let mut acknowledged = 0;
            let mut loss = None;
            while started.elapsed() < Duration::from_secs(5) {
                let mut bytes = vec![0xE3; 256];
                bytes[0] = 0;
                match device.i2c(&request(10_000, bytes)) {
                    Ok(_) => acknowledged += 1,
                    Err(error) => {
                        loss = Some(error);
                        break;
                    }
                }
            }
            let error = loss.context("no reset-induced error was observed within 5 seconds")?;
            report["reset_error"] = json!({"message": error.message,
                "session_invalidated": error.session_invalidated, "result_unknown": error.result_unknown,
                "previous_acknowledged_writes": acknowledged});
            ensure!(
                error.session_invalidated && error.result_unknown && !device.is_usable(),
                "in-flight write loss must invalidate the session and leave result unknown"
            );
            let rejected = device.i2c(&request(100_000, vec![0, 0xE3])).unwrap_err();
            ensure!(
                rejected.session_invalidated && !rejected.result_unknown,
                "new request on invalidated session must be rejected before submission"
            );
            record(
                report,
                "RESET-IN-FLIGHT-WRITE",
                json!({"session_invalidated": true,
                "result_unknown": true, "reuse_rejected": true, "automatic_retry_count": 0,
                "physical_cable_disconnect": false, "external_execution_count_measured": false}),
            );
        }
        Mode::UsbBoundary => {
            // CMD_I2C_PORT has 16 B overhead; legacy CMD_I2C has 8 B.
            for len in [
                1, 47, 48, 49, 111, 112, 113, 175, 176, 177, 239, 240, 241, 256,
            ] {
                let mut data = vec![0xE3; len];
                data[0] = 0;
                device.i2c(&request(100_000, data))?;
                record(
                    report,
                    &format!("PORT-OUT-{len}"),
                    json!({"payload_len": len, "unpadded_frame_len": 16 + len}),
                );
            }
            drop(device);
            let mut bridge = Bridge::open_serial(Some(serial))?;
            for len in [55, 56, 57, 119, 120, 121, 183, 184, 185, 247, 248, 249, 256] {
                let mut data = vec![0xE3; len];
                data[0] = 0;
                bridge.i2c(0x3C, &data, 0)?;
                record(
                    report,
                    &format!("LEGACY-OUT-{len}"),
                    json!({"payload_len": len, "unpadded_frame_len": 8 + len}),
                );
            }
            let original = bridge.port_state(0)?;
            let mut slave = original.config.clone();
            slave.role = PortRole::Slave;
            bridge.configure_port(0, &slave, Some(original.config_generation))?;
            let mut saved = None;
            let test = (|| -> Result<()> {
                saved = Some(bridge.table_read(0, 0, 256)?.data);
                let model = (0..256).map(|n| (n * 37 + 19) as u8).collect::<Vec<_>>();
                bridge.table_write(0, 0, &model, None)?;
                // A table-read reply has 24 B overhead before optional padding.
                for len in [
                    1, 39, 40, 41, 103, 104, 105, 167, 168, 169, 231, 232, 233, 256,
                ] {
                    let read = bridge.table_read(0, 0, len)?;
                    ensure!(
                        read.data == model[..usize::from(len)],
                        "table reply bytes differ"
                    );
                    record(
                        report,
                        &format!("TABLE-IN-{len}"),
                        json!({"payload_len": len, "unpadded_frame_len": 24 + len, "exact_data_match": true}),
                    );
                }
                Ok(())
            })();
            // Attempt both restorations even when a preceding test failed.
            let restore_table = saved
                .map(|data| bridge.table_write(0, 0, &data, None))
                .transpose();
            let restore_config = bridge.configure_port(0, &original.config, None);
            restore_table.context("restore USB boundary test table")?;
            restore_config.context("restore USB boundary test config")?;
            test?;
            record(
                report,
                "BOUNDARY-RESTORED",
                json!({"table": true, "configuration": true}),
            );
        }
        Mode::Session => {
            let cancelled = device.scan(0, || true)?;
            ensure!(
                cancelled.cancelled
                    && !cancelled.complete
                    && cancelled.addresses.is_empty()
                    && cancelled.error.is_none(),
                "cancel before first probe failed: {cancelled:?}"
            );
            record(
                report,
                "SCAN-CANCEL-BEFORE-FIRST",
                json!({"addresses": [], "complete": false, "cancelled": true}),
            );
            let mut callbacks = 0;
            let partial = device.scan(0, || {
                callbacks += 1;
                callbacks > 53
            })?;
            ensure!(
                partial.cancelled
                    && !partial.complete
                    && partial.addresses == [0x3C]
                    && partial.error.is_none(),
                "partial scan failed: {partial:?}"
            );
            ensure!(callbacks == 54, "unexpected scan boundary");
            device.i2c(&request(100_000, vec![0, 0xE3]))?;
            record(
                report,
                "SCAN-CANCEL-PRESERVES-HIT",
                json!({"addresses": [60], "complete": false, "cancelled": true, "callbacks": callbacks, "subsequent_write": "ACK"}),
            );
            drop(device);

            let mut legacy = Bridge::open_serial(Some(serial))?;
            legacy.i2c(0x3C, &[0, 0xE3], 0)?;
            legacy.i2c(0x3C, &[0x40; 256], 0)?;
            record(
                report,
                "LEGACY-WIRE-WRITE",
                json!({"command": "CMD_I2C 0x10", "lengths": [2, 256], "note": "current library using legacy wire command; not an old executable"}),
            );
            drop(legacy);
            for _ in 0..32 {
                let mut reopened = Device::open_usb(Some(serial))?;
                reopened.i2c(&request(100_000, vec![0, 0xE3]))?;
            }
            record(
                report,
                "SESSION-REOPEN-32",
                json!({"sessions": 32, "writes_acknowledged": 32, "physical_disconnect": false}),
            );
        }
        Mode::Soak => {
            const LENGTHS: &[usize] = &[
                2, 4, 5, 16, 31, 32, 33, 55, 56, 57, 63, 64, 65, 127, 128, 129, 239, 240, 255, 256,
            ];
            let started = Instant::now();
            let duration = Duration::from_secs(args.seconds);
            let mut next_progress = Duration::from_secs(30);
            let mut counts = [0u64; 2];
            let mut payloads = [0u64; 2];
            let mut min_us = [u128::MAX; 2];
            let mut max_us = [0u128; 2];
            let mut ping_count = 0u64;
            let mut total = 0usize;
            while started.elapsed() < duration {
                let phase = usize::from(started.elapsed() >= duration / 2);
                let speed = [100_000, 400_000][phase];
                let len = LENGTHS[total % LENGTHS.len()];
                let mut bytes = vec![0x40; len];
                for (i, value) in bytes.iter_mut().enumerate().skip(1) {
                    *value = (total.wrapping_mul(37).wrapping_add(i * 13) & 255) as u8;
                }
                let before = Instant::now();
                let outcome = device.i2c(&request(speed, bytes));
                if let Err(error) = outcome {
                    report["failure_request"] = json!({"index": total, "speed_hz": speed, "write_len": len,
                        "message": error.message, "session_invalidated": error.session_invalidated, "result_unknown": error.result_unknown});
                    save(args, report)?;
                    return Err(error.into());
                }
                let us = before.elapsed().as_micros();
                counts[phase] += 1;
                payloads[phase] += len as u64;
                min_us[phase] = min_us[phase].min(us);
                max_us[phase] = max_us[phase].max(us);
                total += 1;
                if total.is_multiple_of(1024) {
                    device.ping_line().context("mixed PING during soak")?;
                    ping_count += 1;
                }
                let elapsed = started.elapsed();
                if elapsed >= next_progress || elapsed >= duration {
                    report["soak"] = json!({"elapsed_seconds": elapsed.as_secs_f64(), "acknowledged_writes": counts,
                        "bus_payload_bytes": payloads, "request_speeds_hz": [100000, 400000],
                        "host_roundtrip_min_us": min_us.map(|v| if v == u128::MAX { 0 } else { v }),
                        "host_roundtrip_max_us": max_us, "ping_count": ping_count,
                        "lengths": LENGTHS, "write_failures": 0, "data_readback_verified": false,
                        "actual_scl_frequency_measured": false});
                    save(args, report)?;
                    println!(
                        "soak {:.1}s: writes={counts:?}, payload={payloads:?}, failures=0",
                        elapsed.as_secs_f64()
                    );
                    next_progress += Duration::from_secs(30);
                }
            }
            ensure!(
                counts.iter().all(|n| *n > 0),
                "both requested rates must execute"
            );
            let final_state = device.port_state(0)?;
            ensure!(
                final_state.config == state.config && final_state.activity == PortActivity::Idle,
                "port was not restored to its configured idle state"
            );
            record(
                report,
                "CONTINUOUS-WRITE",
                json!({"requested_seconds": args.seconds,
                "port_configuration_preserved": true, "oracle": "successful firmware replies; no independent readback"}),
            );
        }
    }
    Ok(())
}

fn main() -> Result<()> {
    let args = Args::parse();
    let mut report = json!({"schema": "usb-i2c.ssd1306-session", "schema_version": 1,
        "started_epoch_ms": SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis(),
        "status": "RUNNING", "backend": "usb", "retry_count": 0, "cases": [],
        "mode": match args.mode { Mode::Session => "session", Mode::Soak => "soak", Mode::UsbBoundary => "usb-boundary", Mode::ResetDuringWrite => "reset-during-write" }});
    save(&args, &report)?;
    let result = run(&args, &mut report);
    report["status"] = json!(if result.is_ok() {
        "FUNCTIONAL_SUBSET_PASS"
    } else {
        "FAIL"
    });
    if let Err(ref error) = result {
        report["error"] = json!(format!("{error:#}"));
    }
    save(&args, &report)?;
    println!("{}; report={}", report["status"], args.report.display());
    result
}
