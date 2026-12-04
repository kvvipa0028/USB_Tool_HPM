//! PC09 -> PC06 loopback. Checks register configuration and capture agreement;
//! a common clock cannot establish absolute frequency or external pulse shape.
use anyhow::{bail, ensure, Result};
use clap::{Parser, ValueEnum};
use serde_json::{json, Value};
use std::{
    collections::BTreeSet,
    path::PathBuf,
    thread::sleep,
    time::{Duration, Instant},
};
use usb_i2c::{
    device::Device,
    multibus::{Capabilities, CaptureStatus, Request, Response, State},
};

#[derive(Clone, Copy, ValueEnum)]
enum Mode {
    Quick,
    Matrix,
    Boundary,
    Soak,
    Cadence,
}
#[derive(Parser)]
struct Args {
    #[arg(long, value_enum, default_value = "quick")]
    mode: Mode,
    #[arg(long)]
    report: PathBuf,
    #[arg(long, default_value_t = 50)]
    seconds: u64,
}
fn state(d: &mut Device) -> Result<State> {
    match d.multibus(&Request::State)? {
        Response::State(s) => Ok(s),
        _ => bail!("expected state"),
    }
}
fn details(s: &State) -> Value {
    json!({"requested_hz":s.requested_hz(),"period":s.period,"high":s.high,"clock_hz":s.clock_hz,
        "capture_hz":s.capture_hz(),"capture_duty_percent":s.capture_duty(),
        "capture_period":s.capture_period,"capture_high":s.capture_high,
        "sequence":s.sequence,"age_ms":s.age_ms,"status":format!("{:?}",s.capture_status)})
}
fn check(s: &State, hz: f64, duty: f64) -> Result<(f64, f64)> {
    ensure!(
        s.pwm_enabled && s.capture_enabled,
        "output/capture stopped: {s:?}"
    );
    let configured = s.output_hz().ok_or_else(|| anyhow::anyhow!("no output"))?;
    let configured_duty = 100.0 * f64::from(s.high) / f64::from(s.period);
    ensure!(
        (configured / hz - 1.0).abs() <= 0.01,
        "output frequency error: {s:?}"
    );
    ensure!(
        (configured_duty - duty).abs() <= 1.0,
        "output duty error: {s:?}"
    );
    let measured = s
        .capture_hz()
        .ok_or_else(|| anyhow::anyhow!("invalid capture: {s:?}"))?;
    let measured_duty = s.capture_duty().unwrap();
    let ferr = (measured / hz - 1.0).abs() * 100.0;
    let derr = (measured_duty - duty).abs();
    ensure!(
        ferr <= 1.0 && derr <= 1.0,
        "loopback error f={ferr}% duty={derr}pp at {hz}Hz/{duty}%: {s:?}"
    );
    Ok((ferr, derr))
}
fn start(d: &mut Device, caps: &Capabilities, hz: f64, duty: f64) -> Result<()> {
    d.multibus(&Request::Capture {
        enabled: false,
        timeout_ms: 0,
    })?;
    d.multibus(&Request::pwm(caps, hz, duty).map_err(anyhow::Error::msg)?)?;
    d.multibus(&Request::Capture {
        enabled: true,
        timeout_ms: 3000,
    })?;
    Ok(())
}
fn measure(d: &mut Device, caps: &Capabilities, hz: f64, duty: f64) -> Result<Value> {
    start(d, caps, hz, duty)?;
    let begun = Instant::now();
    let timeout = Duration::from_secs_f64((4.0 / hz).max(2.0));
    let required = if hz < 100.0 { 1 } else { 3 };
    let mut seen = BTreeSet::new();
    let (mut max_f, mut max_d) = (0.0f64, 0.0f64);
    let mut last = state(d)?;
    while begun.elapsed() < timeout {
        last = state(d)?;
        if last.capture_status == CaptureStatus::Valid && seen.insert(last.sequence) {
            let (f, e) = check(&last, hz, duty)?;
            max_f = max_f.max(f);
            max_d = max_d.max(e);
            if seen.len() >= required {
                return Ok(
                    json!({"hz":hz,"duty_percent":duty,"valid_sequences":seen.len(),
                    "max_frequency_error_percent":max_f,"max_duty_error_pp":max_d,"last":details(&last)}),
                );
            }
        }
        sleep(Duration::from_millis(if hz < 100.0 { 10 } else { 3 }));
    }
    bail!("no fresh valid capture at {hz}Hz/{duty}%: {last:?}")
}
fn record(args: &Args, report: &mut Value, id: &str, detail: Value) -> Result<()> {
    report["cases"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id":id,"status":"PASS","detail":detail}));
    std::fs::write(&args.report, serde_json::to_vec_pretty(report)?)?;
    println!("PASS {id}");
    Ok(())
}
fn run(args: &Args, d: &mut Device, caps: &Capabilities, report: &mut Value) -> Result<()> {
    match args.mode {
        Mode::Boundary => {
            let mut rates = vec![450123.456, 498753.117, 499123.45];
            rates.extend((0..=128).map(|i| 1000.0 + f64::from(i) * 499000.0 / 128.0));
            for hz in rates {
                for duty in [1.0, 33.3, 50.0, 99.0] {
                    let value = measure(d, caps, hz, duty)?;
                    record(
                        args,
                        report,
                        &format!("quantization-{hz}Hz-{duty}pct"),
                        value,
                    )?;
                }
            }
        }
        Mode::Quick => {
            for duty in [1.0, 50.0, 99.0] {
                let value = measure(d, caps, 500000.0, duty)?;
                record(args, report, &format!("500kHz-{duty}pct"), value)?;
            }
        }
        Mode::Matrix => {
            for hz in [
                1.0, 1.001, 1.5, 10.123, 100.0, 1000.0, 10000.0, 123456.789, 200000.0, 333333.333,
                499999.999, 500000.0,
            ] {
                for duty in [1.0, 2.0, 10.0, 25.0, 33.3, 50.0, 65.0, 90.0, 98.0, 99.0] {
                    let value = measure(d, caps, hz, duty)?;
                    record(args, report, &format!("{hz}Hz-{duty}pct"), value)?;
                }
            }
            for duty in 1..=99 {
                let value = measure(d, caps, 500000.0, f64::from(duty))?;
                record(args, report, &format!("500kHz-duty-sweep-{duty}"), value)?;
            }
            for duty in [0.0, 100.0] {
                start(d, caps, 1000.0, duty)?;
                let begun = Instant::now();
                let mut last = state(d)?;
                while begun.elapsed() < Duration::from_millis(3200) {
                    last = state(d)?;
                    sleep(Duration::from_millis(20));
                }
                ensure!(
                    last.pwm_enabled
                        && last.capture_status == CaptureStatus::NoSignal
                        && last.capture_hz().is_none(),
                    "constant input reused old measurement: {last:?}"
                );
                ensure!(
                    last.input_high == (duty == 100.0),
                    "constant input level mismatch: {last:?}"
                );
                record(args, report, &format!("constant-{duty}pct"), details(&last))?;
            }
        }
        Mode::Soak => {
            measure(d, caps, 500000.0, 1.0)?;
            let begun = Instant::now();
            let mut last_valid = Instant::now();
            let (mut valid, mut invalid, mut probes) = (0u64, 0u64, 0u64);
            let (mut max_f, mut max_d) = (0.0f64, 0.0f64);
            let mut next_io = Duration::ZERO;
            while begun.elapsed() < Duration::from_secs(args.seconds) {
                let s = state(d)?;
                if s.capture_status == CaptureStatus::Valid {
                    let (f, e) = check(&s, 500000.0, 1.0)?;
                    max_f = max_f.max(f);
                    max_d = max_d.max(e);
                    valid += 1;
                    last_valid = Instant::now();
                } else {
                    invalid += 1;
                    ensure!(
                        s.capture_hz().is_none()
                            && last_valid.elapsed() < Duration::from_millis(100),
                        "capture failed to recover: {s:?}"
                    );
                }
                if begun.elapsed() >= next_io {
                    // Read-only coexistence: address-only I2C probe and SPI JEDEC command.
                    let _ = d.probe(0, 0x50)?;
                    d.multibus(&Request::Spi {
                        hz: 1000000,
                        mode: 0,
                        lsb: false,
                        tx: vec![0x9f, 0xff, 0xff, 0xff],
                    })?;
                    probes += 1;
                    next_io = begun.elapsed() + Duration::from_secs(1);
                }
                sleep(Duration::from_millis(5));
            }
            record(
                args,
                report,
                "soak-wrap-and-read-only-coexistence",
                json!({"seconds":begun.elapsed().as_secs_f64(),
                "valid_snapshots":valid,"invalid_snapshots":invalid,"coexistence_iterations":probes,
                "max_frequency_error_percent":max_f,"max_duty_error_pp":max_d}),
            )?;
        }
        Mode::Cadence => {
            start(d, caps, 1.0, 50.0)?;
            let begun = Instant::now();
            let mut previous = 0;
            let mut times = vec![];
            while begun.elapsed() < Duration::from_secs(30) && times.len() < 10 {
                let s = state(d)?;
                if s.capture_status == CaptureStatus::Valid && s.sequence != previous {
                    check(&s, 1.0, 50.0)?;
                    previous = s.sequence;
                    times.push(begun.elapsed().as_secs_f64());
                }
                sleep(Duration::from_millis(5));
            }
            ensure!(
                times.len() == 10,
                "not enough 1Hz capture events: {times:?}"
            );
            // Each bounded capture burst primes on one rise, then publishes on
            // the next rise. At 1 Hz/50%, successive bursts span two periods.
            let estimate = 2.0 * (times.len() - 1) as f64 / (times.last().unwrap() - times[0]);
            ensure!(
                (estimate - 1.0).abs() <= 0.01,
                "host cadence cross-check failed: {estimate}, {times:?}"
            );
            record(
                args,
                report,
                "independent-host-clock-cadence-cross-check",
                json!({"estimated_hz":estimate,
                "host_event_times_seconds":times,"cycles_per_capture_burst":2,
                "limitation":"Host monotonic-clock cross-check; not a calibrated counter or pulse-width measurement"}),
            )?;
        }
    }
    Ok(())
}
fn main() -> Result<()> {
    let args = Args::parse();
    ensure!(!args.report.exists(), "report already exists");
    if let Some(parent) = args.report.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)?;
    }
    let mut d = Device::open_usb(None)?;
    let Response::Capabilities(Some(caps)) = d.multibus(&Request::Capabilities)? else {
        bail!("no multibus");
    };
    ensure!(
        caps.version >= 2 && caps.pwm_max_hz == 500000 && caps.capture_max_hz == 500000,
        "requires 500kHz v2 firmware"
    );
    d.multibus(&Request::Stop)?;
    let mut report = json!({"status":"RUNNING","kind":"same-board-loopback","cases":[],
        "absolute_frequency_accuracy_verified":false,"external_pulse_shape_verified":false});
    let result = run(&args, &mut d, &caps, &mut report);
    let stopped = d
        .multibus(&Request::Stop)
        .map_err(anyhow::Error::from)
        .and_then(|response| match response {
            Response::State(s) if !s.pwm_enabled && !s.capture_enabled => Ok(s),
            other => bail!("Stop did not stop output/capture: {other:?}"),
        });
    report["status"] = json!(if result.is_ok() && stopped.is_ok() {
        "PASS"
    } else {
        "FAIL"
    });
    if let Err(e) = &result {
        report["error"] = json!(format!("{e:#}"));
    }
    if let Err(e) = &stopped {
        report["stop_error"] = json!(format!("{e:#}"));
    }
    if let Ok(s) = &stopped {
        report["final_state"] = details(s);
        report["outputs_stopped"] = json!(!s.pwm_enabled && !s.capture_enabled);
    }
    std::fs::write(&args.report, serde_json::to_vec_pretty(&report)?)?;
    result?;
    stopped?;
    Ok(())
}
