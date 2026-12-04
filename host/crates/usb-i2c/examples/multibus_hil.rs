//! Bounded EVK bench checks. Flash mode destroys ONLY the final two W25Q128
//! sectors, without backing up their original contents; it requires an explicit
//! command-line acknowledgement. Ordinary product Flash jobs still retain their
//! own backups (of test-generated data). No failed mutation is replayed.
use anyhow::{bail, ensure, Context, Result};
use clap::{Parser, ValueEnum};
use nusb::MaybeFuture;
use serde_json::{json, Value};
use std::{
    path::PathBuf,
    sync::atomic::{AtomicBool, Ordering},
    thread::sleep,
    time::{Duration, Instant},
};
use usb_i2c::{
    bridge::{list_devices, Bridge},
    device::Device,
    flash,
    multibus::{CaptureStatus, Request, Response, State, MAX_SPI},
    proto::TransferRequest,
};

const BASE: u32 = flash::CAPACITY - 2 * flash::SECTOR;
const SIZE: usize = 2 * flash::SECTOR as usize;

#[derive(Clone, Copy, ValueEnum)]
enum Mode {
    Flash,
    Lease,
    UsbReset,
}

#[derive(Parser)]
struct Args {
    #[arg(long, value_enum)]
    mode: Mode,
    #[arg(long)]
    report: PathBuf,
    /// Irreversibly discard 0xFFE000..0xFFFFFF; no original-data backup.
    #[arg(long)]
    erase_last_two_sectors_without_backup: bool,
}

fn save(args: &Args, report: &Value) -> Result<()> {
    std::fs::write(&args.report, serde_json::to_vec_pretty(report)?)?;
    Ok(())
}

fn record(args: &Args, report: &mut Value, id: &str, detail: Value) -> Result<()> {
    report["cases"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id": id, "status": "PASS", "detail": detail}));
    save(args, report)?;
    println!("PASS {id}");
    Ok(())
}

fn state(response: Response) -> Result<State> {
    match response {
        Response::State(s) => Ok(s),
        _ => bail!("expected state"),
    }
}

fn spi(device: &mut Device, hz: u32, mode: u8, lsb: bool, data: &[u8]) -> Result<Vec<u8>> {
    let tx = data
        .iter()
        .map(|b| if lsb { b.reverse_bits() } else { *b })
        .collect();
    match device.multibus(&Request::Spi { hz, mode, lsb, tx })? {
        Response::Spi { actual_hz, rx } => {
            let expected_hz = 24_000_000 / (2 * 24_000_000_u32.div_ceil(2 * hz));
            ensure!(
                actual_hz == expected_hz && rx.len() == data.len(),
                "SPI metadata mismatch"
            );
            Ok(rx
                .iter()
                .map(|b| if lsb { b.reverse_bits() } else { *b })
                .collect())
        }
        _ => bail!("expected SPI response"),
    }
}

fn xfer(device: &mut Device, data: &[u8]) -> Result<Vec<u8>> {
    spi(device, 1_000_000, 0, false, data)
}

fn address(cmd: u8, at: u32) -> Vec<u8> {
    vec![cmd, (at >> 16) as u8, (at >> 8) as u8, at as u8]
}

fn ready(device: &mut Device, timeout_ms: u64) -> Result<()> {
    let started = Instant::now();
    loop {
        if xfer(device, &[0x05, 0xff])?[1] & 1 == 0 {
            return Ok(());
        }
        ensure!(
            started.elapsed() < Duration::from_millis(timeout_ms),
            "WIP timeout; no replay"
        );
        sleep(Duration::from_millis(2));
    }
}

fn wren(device: &mut Device) -> Result<()> {
    ready(device, 3000)?;
    ensure!(
        xfer(device, &[0x05, 0xff])?[1] & 0x7c == 0,
        "protected Flash"
    );
    ensure!(
        xfer(device, &[0x35, 0xff])?[1] & 0xc0 == 0,
        "protected or suspended Flash"
    );
    xfer(device, &[0x06])?;
    ensure!(xfer(device, &[0x05, 0xff])?[1] & 3 == 2, "WEL not set");
    Ok(())
}

fn erase(device: &mut Device, at: u32) -> Result<()> {
    ensure!(
        [BASE, BASE + flash::SECTOR].contains(&at),
        "outside test sectors"
    );
    wren(device)?;
    xfer(device, &address(0x20, at))?;
    ready(device, 3000)?;
    ensure!(
        xfer(device, &[0x05, 0xff])?[1] & 3 == 0,
        "WEL/WIP after erase"
    );
    Ok(())
}

fn program(device: &mut Device, at: u32, data: &[u8]) -> Result<()> {
    ensure!(
        at >= BASE && at as u64 + data.len() as u64 <= u64::from(flash::CAPACITY),
        "outside test sectors"
    );
    let mut done = 0;
    while done < data.len() {
        let addr = at + done as u32;
        let n = (256 - addr as usize % 256).min(data.len() - done);
        wren(device)?;
        let mut tx = address(0x02, addr);
        tx.extend_from_slice(&data[done..done + n]);
        xfer(device, &tx)?;
        ready(device, 100)?;
        ensure!(
            xfer(device, &[0x05, 0xff])?[1] & 3 == 0,
            "WEL/WIP after page"
        );
        done += n;
    }
    Ok(())
}

fn read(device: &mut Device, at: u32, size: usize) -> Result<Vec<u8>> {
    let mut result = vec![];
    while result.len() < size {
        let n = (size - result.len()).min(MAX_SPI - 4);
        let mut tx = address(0x03, at + result.len() as u32);
        tx.resize(n + 4, 0xff);
        result.extend_from_slice(&xfer(device, &tx)?[4..]);
    }
    Ok(result)
}

fn job(
    args: &Args,
    device: &mut Device,
    offset: u32,
    operation: flash::Operation,
    cancel_after_sector: bool,
) -> flash::Report {
    let cancel = AtomicBool::new(false);
    flash::execute(
        device,
        flash::Request {
            offset,
            hz: 1_000_000,
            operation,
            output_dir: args.report.parent().unwrap().join("product-flash-jobs"),
        },
        &cancel,
        |p| {
            if cancel_after_sector && p.phase == "已读回校验" {
                cancel.store(true, Ordering::Relaxed);
            }
        },
    )
}

fn flash_checks(args: &Args, report: &mut Value, device: &mut Device) -> Result<()> {
    ensure!(
        args.erase_last_two_sectors_without_backup,
        "requires --erase-last-two-sectors-without-backup"
    );
    let id = xfer(device, &[0x9f, 0xff, 0xff, 0xff])?;
    ensure!(
        id[1..] == [0xef, 0x40, 0x18] || id[1..] == [0xef, 0x70, 0x18],
        "unexpected JEDEC"
    );
    record(args, report, "JEDEC", json!({"jedec": &id[1..]}))?;
    let guard = read(device, BASE - 64, 64)?;
    let i2c_request = |hz| TransferRequest {
        port: 0,
        addr: 0x50,
        speed_hz: hz,
        wdata: vec![0, 0],
        rlen: 32,
    };
    let eeprom = device.i2c(&i2c_request(100_000))?;
    device.multibus(&Request::Pwm {
        enabled: true,
        hz: 1000,
        duty_ppm: 250_000,
    })?;
    device.multibus(&Request::Capture {
        enabled: true,
        timeout_ms: 2000,
    })?;
    // Persist the intended irreversible range before the first erase. Original
    // data is deliberately NOT read or backed up from these two sectors.
    report["mutation"] = json!({"start": BASE, "end_exclusive": flash::CAPACITY,
        "original_data_backed_up": false, "state": "started"});
    save(args, report)?;
    erase(device, BASE)?;
    erase(device, BASE + flash::SECTOR)?;
    ensure!(
        read(device, BASE, SIZE)?.iter().all(|b| *b == 0xff),
        "erase blank check failed"
    );
    record(
        args,
        report,
        "RAW-ERASE-8K-NO-BACKUP",
        json!({"bytes": SIZE}),
    )?;
    let mut expected: Vec<u8> = (0..SIZE)
        .map(|i| ((i * 73 + i / 251 + 19) & 255) as u8)
        .collect();
    program(device, BASE, &expected)?;
    ensure!(
        read(device, BASE, SIZE)? == expected,
        "raw page programming mismatch"
    );
    record(args, report, "RAW-PROGRAM-32-PAGES", json!({"bytes": SIZE}))?;
    let mut combinations = 0;
    for hz in [100_000, 400_000, 1_000_000, 2_000_000, 4_000_000, 8_000_000] {
        for mode in [0, 3] {
            for lsb in [false, true] {
                ensure!(
                    spi(device, hz, mode, lsb, &[0x9f, 0xff, 0xff, 0xff])?[1..] == id[1..],
                    "JEDEC rate/mode/bit-order mismatch"
                );
                spi(device, hz, mode, lsb, &[0x04])?; // WDIS, one-byte transfer
                ensure!(
                    spi(device, hz, mode, lsb, &[0x05, 0xff])?[1] & 3 == 0,
                    "WEL/WIP unexpectedly set"
                );
                for len in [
                    5, 47, 48, 49, 51, 52, 53, 55, 56, 57, 255, 256, 259, 260, 261, 479, 480,
                ] {
                    let mut tx = address(0x03, BASE);
                    tx.resize(len, 0xff);
                    let rx = spi(device, hz, mode, lsb, &tx)?;
                    ensure!(
                        rx[4..] == expected[..len - 4],
                        "SPI mismatch hz={hz} mode={mode} lsb={lsb} len={len}"
                    );
                    combinations += 1;
                }
            }
        }
        println!("SPI requested {hz} Hz passed");
    }
    record(
        args,
        report,
        "SPI-RATE-MODE-BITORDER-LENGTH",
        json!({"read_combinations": combinations,
        "modes": [0,3], "lsb_test": "bit-reversed host bytes preserve on-wire Flash commands",
        "max_bytes": MAX_SPI, "requested_hz": [100000,400000,1000000,2000000,4000000,8000000],
        "actual_hz": [100000,400000,1000000,2000000,4000000,6000000], "mode_1_2": "not tested"}),
    )?;
    let payload: Vec<u8> = (0..4099).map(|i| ((i * 139 + 0xa5) & 255) as u8).collect();
    let p = job(
        args,
        device,
        BASE + 249,
        flash::Operation::Program(payload.clone()),
        false,
    );
    report["product_program"] = p.value();
    save(args, report)?;
    ensure!(p.complete, "product Program failed: {:?}", p.error);
    expected[249..249 + payload.len()].copy_from_slice(&payload);
    ensure!(
        read(device, BASE, SIZE)? == expected,
        "guard bytes not preserved across sectors"
    );
    record(
        args,
        report,
        "PRODUCT-PROGRAM-CROSS-PAGE-SECTOR",
        json!({"offset": BASE + 249,
        "bytes": payload.len(), "entire_8192_bytes_checked": true, "backup_contains_only_generated_test_data": true}),
    )?;
    let verify = job(
        args,
        device,
        BASE + 249,
        flash::Operation::Verify(payload),
        false,
    );
    ensure!(verify.complete, "product Verify failed: {:?}", verify.error);
    let output = job(
        args,
        device,
        BASE,
        flash::Operation::Read(SIZE as u32),
        false,
    );
    ensure!(
        output.complete && output.data == expected,
        "product Read mismatch"
    );
    record(
        args,
        report,
        "PRODUCT-READ-VERIFY",
        json!({"bytes": SIZE, "report": output.value()}),
    )?;
    let cancelled_pattern = vec![0x5a; SIZE];
    let cancelled = job(
        args,
        device,
        BASE,
        flash::Operation::Program(cancelled_pattern),
        true,
    );
    report["product_cancel"] = cancelled.value();
    save(args, report)?;
    ensure!(
        !cancelled.complete
            && cancelled.cancelled
            && !cancelled.result_unknown
            && cancelled.completed_bytes == 4096
            && cancelled.affected_sectors == [BASE],
        "cancel did not stop at verified sector boundary"
    );
    expected[..4096].fill(0x5a);
    ensure!(
        read(device, BASE, SIZE)? == expected,
        "cancel modified unstarted sector or left current sector incomplete"
    );
    record(
        args,
        report,
        "PRODUCT-CANCEL-BETWEEN-SECTORS",
        cancelled.value(),
    )?;
    let s = state(device.multibus(&Request::State)?)?;
    ensure!(
        s.pwm_enabled
            && s.capture_enabled
            && s.capture_status == CaptureStatus::Valid
            && s.age_ms < 100,
        "PWM/capture did not survive Flash operations: {s:?}"
    );
    ensure!(
        device.i2c(&i2c_request(100_000))? == eeprom
            && device.i2c(&i2c_request(400_000))? == eeprom,
        "I2C CH0 100/400 kHz readback changed"
    );
    record(
        args,
        report,
        "PWM-CAPTURE-I2C-COEXISTENCE",
        json!({"capture_hz": s.capture_hz(),
        "capture_duty": s.capture_duty(), "age_ms": s.age_ms, "pwm_enabled": s.pwm_enabled,
        "i2c_eeprom_read_bytes": 32, "i2c_speeds": [100000,400000]}),
    )?;
    let erased = job(
        args,
        device,
        BASE,
        flash::Operation::Erase(SIZE as u32),
        false,
    );
    ensure!(
        erased.complete && read(device, BASE, SIZE)?.iter().all(|b| *b == 0xff),
        "final product erase failed"
    );
    ensure!(
        read(device, BASE - 64, 64)? == guard,
        "adjacent bytes changed"
    );
    record(
        args,
        report,
        "PRODUCT-ERASE-FINAL-BLANK",
        json!({"bytes": SIZE, "adjacent_64_bytes_unchanged": true}),
    )?;
    report["mutation"]["state"] = json!("complete; final test area is all FF");
    Ok(())
}

fn lease_checks(args: &Args, report: &mut Value) -> Result<()> {
    // Raw Bridge intentionally has no automatic heartbeat.
    let mut bridge = Bridge::open()?;
    bridge.multibus(&Request::Pwm {
        enabled: true,
        hz: 1000,
        duty_ppm: 250_000,
    })?;
    sleep(Duration::from_millis(1500));
    let before = state(bridge.multibus(&Request::State)?)?;
    ensure!(
        before.pwm_enabled && before.lease_left_ms > 0,
        "lease expired too early"
    );
    sleep(Duration::from_millis(650));
    let after = state(bridge.multibus(&Request::State)?)?;
    ensure!(
        !after.pwm_enabled && after.lease_left_ms == 0,
        "lease did not expire"
    );
    bridge.multibus(&Request::Keepalive)?;
    ensure!(
        !state(bridge.multibus(&Request::State)?)?.pwm_enabled,
        "heartbeat restarted expired PWM"
    );
    record(
        args,
        report,
        "LEASE-EXPIRY-NO-RESTART",
        json!({"on_at_ms": 1500, "off_at_ms": 2150,
        "remaining_at_first_query": before.lease_left_ms, "physical_pin_timing": "requires analyzer"}),
    )?;
    bridge.multibus(&Request::Pwm {
        enabled: true,
        hz: 1000,
        duty_ppm: 250_000,
    })?;
    drop(bridge);
    sleep(Duration::from_millis(2200));
    let mut bridge = Bridge::open()?;
    ensure!(
        !state(bridge.multibus(&Request::State)?)?.pwm_enabled,
        "output survived abandoned session lease"
    );
    let stopped = state(bridge.multibus(&Request::Stop)?)?;
    ensure!(
        !stopped.pwm_enabled && !stopped.capture_enabled,
        "Stop did not stop outputs"
    );
    record(
        args,
        report,
        "SESSION-CLOSE-RECONNECT-STOP",
        json!({"automatic_replay": false}),
    )
}

fn reset_checks(args: &Args, report: &mut Value) -> Result<()> {
    let mut bridge = Bridge::open()?;
    bridge.multibus(&Request::Pwm {
        enabled: true,
        hz: 1000,
        duty_ppm: 250_000,
    })?;
    bridge.multibus(&Request::Capture {
        enabled: true,
        timeout_ms: 2000,
    })?;
    drop(bridge);
    let info = nusb::list_devices()
        .wait()?
        .find(|d| d.vendor_id() == 0x1209 && d.product_id() == 1)
        .context("bridge disappeared before USB reset")?;
    let usb = info.open().wait()?;
    usb.reset().wait().context("USB port reset")?;
    drop(usb);
    let started = Instant::now();
    let mut device = loop {
        match Device::open_usb(None) {
            Ok(device) => break device,
            Err(e) if started.elapsed() >= Duration::from_secs(5) => return Err(e),
            Err(_) => sleep(Duration::from_millis(100)),
        }
    };
    let s = state(device.multibus(&Request::State)?)?;
    // The PWM lease alone never disables capture. This checks the USB epoch
    // cleanup, independently of how long enumeration takes on this host.
    ensure!(
        !s.pwm_enabled && !s.capture_enabled && s.capture_status == CaptureStatus::Stopped,
        "USB reset did not clear output/capture state: {s:?}"
    );
    ensure!(
        xfer(&mut device, &[0x9f, 0xff, 0xff, 0xff])?[1..] == [0xef, 0x40, 0x18],
        "SPI did not recover after USB reset"
    );
    record(
        args,
        report,
        "USB-RESET-CLEANUP-AND-SPI-RECOVERY",
        json!({
            "pwm_enabled": s.pwm_enabled, "capture_enabled": s.capture_enabled,
            "capture_status": format!("{:?}", s.capture_status),
            "enumeration_and_open_ms": started.elapsed().as_millis(),
            "physical_cable_unplug": false, "no_flash_mutation": true
        }),
    )
}

fn main() -> Result<()> {
    let args = Args::parse();
    ensure!(!args.report.exists(), "report already exists");
    let parent = args
        .report
        .parent()
        .context("report requires a directory")?;
    std::fs::create_dir_all(parent)?;
    let devices = list_devices()?;
    ensure!(devices.len() == 1, "exactly one real bridge required");
    let mut report = json!({"schema": "usb-i2c.multibus-hil", "version": 1,
        "usb_speed": devices[0].speed, "cases": [], "complete": false});
    save(&args, &report)?;
    let result = match args.mode {
        Mode::Lease => lease_checks(&args, &mut report),
        Mode::UsbReset => reset_checks(&args, &mut report),
        Mode::Flash => {
            let mut device = Device::open_usb(Some(&devices[0].serial))?;
            report["firmware"] = json!(device.ping_line()?);
            let result = flash_checks(&args, &mut report, &mut device);
            report["stop"] = json!(format!("{:?}", device.multibus(&Request::Stop)));
            result
        }
    };
    report["complete"] = json!(result.is_ok());
    if let Err(error) = &result {
        report["error"] = json!(format!("{error:#}"));
    }
    save(&args, &report)?;
    result
}
