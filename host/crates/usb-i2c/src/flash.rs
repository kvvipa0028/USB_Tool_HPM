//! W25Q128 standard-SPI jobs. One USB owner, durable pre-erase backups,
//! page-boundary splits, WEL/WIP checks, readback, and no mutation retries.
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::device::{Device, DeviceError};
use crate::multibus::{Request as MbRequest, Response, MAX_SPI};
use anyhow::{bail, ensure, Context, Result};
use serde_json::{json, Value};

pub const CAPACITY: u32 = 16 * 1024 * 1024;
pub const SECTOR: u32 = 4096;
pub const PAGE: usize = 256;

#[derive(Debug, Clone)]
pub enum Operation {
    Identify,
    Read(u32),
    Program(Vec<u8>),
    Erase(u32),
    Verify(Vec<u8>),
}
impl Operation {
    pub fn name(&self) -> &'static str {
        match self {
            Self::Identify => "identify",
            Self::Read(_) => "read",
            Self::Program(_) => "program",
            Self::Erase(_) => "erase",
            Self::Verify(_) => "verify",
        }
    }
    fn len(&self) -> usize {
        match self {
            Self::Identify => 0,
            Self::Read(n) | Self::Erase(n) => *n as usize,
            Self::Program(b) | Self::Verify(b) => b.len(),
        }
    }
    fn mutating(&self) -> bool {
        matches!(self, Self::Program(_) | Self::Erase(_))
    }
}
#[derive(Debug, Clone)]
pub struct Request {
    pub offset: u32,
    pub hz: u32,
    pub operation: Operation,
    /// Parent of a newly-created job directory; existing files are never replaced.
    pub output_dir: PathBuf,
}
impl Request {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            (crate::multibus::SPI_MIN_HZ..=crate::multibus::SPI_MAX_HZ).contains(&self.hz),
            "SPI rate outside supported range"
        );
        if matches!(self.operation, Operation::Identify) {
            return Ok(());
        }
        let n = self.operation.len();
        ensure!(
            n > 0 && u64::from(self.offset) + n as u64 <= u64::from(CAPACITY),
            "Flash range exceeds 16 MiB or is empty"
        );
        if matches!(self.operation, Operation::Erase(_)) {
            ensure!(
                self.offset.is_multiple_of(SECTOR) && n.is_multiple_of(SECTOR as usize),
                "Erase range must be 4 KiB aligned"
            );
        }
        Ok(())
    }
    pub fn affected_range(&self) -> (u32, u32) {
        let start = self.offset / SECTOR * SECTOR;
        let end = (u64::from(self.offset) + self.operation.len() as u64)
            .div_ceil(u64::from(SECTOR))
            * u64::from(SECTOR);
        (start, end as u32)
    }
}
#[derive(Debug, Clone)]
pub struct Report {
    pub operation: String,
    pub offset: u32,
    pub requested_bytes: usize,
    pub jedec: Option<[u8; 3]>,
    pub actual_hz: u32,
    pub completed_bytes: usize,
    pub affected_sectors: Vec<u32>,
    pub directory: Option<PathBuf>,
    pub backup: Option<PathBuf>,
    pub data: Vec<u8>,
    pub complete: bool,
    pub cancelled: bool,
    pub error: Option<String>,
    pub result_unknown: bool,
}
impl Report {
    pub fn rejected(request: &Request, message: &str) -> Self {
        Self {
            operation: request.operation.name().into(),
            offset: request.offset,
            requested_bytes: request.operation.len(),
            jedec: None,
            actual_hz: 0,
            completed_bytes: 0,
            affected_sectors: vec![],
            directory: None,
            backup: None,
            data: vec![],
            complete: false,
            cancelled: false,
            error: Some(message.into()),
            result_unknown: false,
        }
    }
    pub fn value(&self) -> Value {
        json!({"schema":"usb-i2c.flash-job", "version":1, "operation":self.operation,
            "offset":self.offset, "requested_bytes":self.requested_bytes, "jedec":self.jedec,
            "actual_spi_hz":self.actual_hz, "completed_bytes":self.completed_bytes,
            "affected_sectors":self.affected_sectors, "sector_size":SECTOR,
            "directory":self.directory, "backup":self.backup, "complete":self.complete,
            "cancelled":self.cancelled, "error":self.error, "result_unknown":self.result_unknown})
    }
}
#[derive(Debug, Clone, Copy)]
pub struct Progress {
    pub done: usize,
    pub total: usize,
    pub phase: &'static str,
}

pub trait Bus {
    fn transfer(&mut self, hz: u32, tx: &[u8]) -> Result<(u32, Vec<u8>)>;
}
impl Bus for Device {
    fn transfer(&mut self, hz: u32, tx: &[u8]) -> Result<(u32, Vec<u8>)> {
        match self.multibus(&MbRequest::Spi {
            hz,
            mode: 0,
            lsb: false,
            tx: tx.to_vec(),
        })? {
            Response::Spi { actual_hz, rx } => Ok((actual_hz, rx)),
            _ => bail!("unexpected SPI response"),
        }
    }
}
struct Job<'a, B> {
    bus: &'a mut B,
    hz: u32,
    actual_hz: u32,
}
impl<B: Bus> Job<'_, B> {
    fn xfer(&mut self, tx: &[u8]) -> Result<Vec<u8>> {
        let (hz, rx) = self.bus.transfer(self.hz, tx)?;
        ensure!(
            rx.len() == tx.len() && hz > 0 && hz <= self.hz,
            "invalid SPI result"
        );
        self.actual_hz = hz;
        Ok(rx)
    }
    fn status(&mut self, cmd: u8) -> Result<u8> {
        Ok(self.xfer(&[cmd, 0xff])?[1])
    }
    fn ready(&mut self, timeout: Duration) -> Result<()> {
        let start = Instant::now();
        loop {
            if self.status(0x05)? & 1 == 0 {
                return Ok(());
            }
            ensure!(
                start.elapsed() < timeout,
                "Flash WIP timeout; device state unknown; do not replay"
            );
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    fn writable(&mut self) -> Result<()> {
        self.ready(Duration::from_secs(3))?;
        ensure!(
            self.status(0x05)? & 0x7c == 0 && self.status(0x35)? & 0xc0 == 0,
            "Flash is protected or suspended; protection/suspend state was not changed"
        );
        Ok(())
    }
    fn wren(&mut self) -> Result<()> {
        self.xfer(&[0x06])?;
        ensure!(
            self.status(0x05)? & 3 == 2,
            "Flash WEL not set or device still busy"
        );
        Ok(())
    }
    fn read(
        &mut self,
        start: u32,
        len: usize,
        mut tick: impl FnMut(usize) -> Result<()>,
    ) -> Result<Vec<u8>> {
        let mut data = Vec::with_capacity(len);
        while data.len() < len {
            tick(data.len())?;
            let n = (len - data.len()).min(MAX_SPI - 4);
            let mut tx = address(0x03, start + data.len() as u32);
            tx.resize(n + 4, 0xff);
            data.extend_from_slice(&self.xfer(&tx)?[4..]);
        }
        Ok(data)
    }
    fn erase(&mut self, offset: u32) -> Result<()> {
        self.wren()?;
        self.xfer(&address(0x20, offset))?;
        self.ready(Duration::from_secs(3))?;
        ensure!(self.status(0x05)? & 2 == 0, "WEL remains set after erase");
        Ok(())
    }
    fn program(&mut self, offset: u32, bytes: &[u8]) -> Result<()> {
        let mut done = 0;
        while done < bytes.len() {
            let addr = offset + done as u32;
            let n = (PAGE - addr as usize % PAGE).min(bytes.len() - done);
            let part = &bytes[done..done + n];
            if part.iter().any(|b| *b != 0xff) {
                self.wren()?;
                let mut tx = address(0x02, addr);
                tx.extend_from_slice(part);
                self.xfer(&tx)?;
                self.ready(Duration::from_millis(100))?;
                ensure!(
                    self.status(0x05)? & 2 == 0,
                    "WEL remains set after programming"
                );
            }
            done += n;
        }
        Ok(())
    }
}
fn address(cmd: u8, offset: u32) -> Vec<u8> {
    vec![cmd, (offset >> 16) as u8, (offset >> 8) as u8, offset as u8]
}
fn save_new(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut f = OpenOptions::new().write(true).create_new(true).open(path)?;
    f.write_all(bytes)?;
    f.sync_all()?;
    Ok(())
}
fn sync_directory(path: &Path) -> Result<()> {
    #[cfg(unix)]
    std::fs::File::open(path)?.sync_all()?;
    #[cfg(not(unix))]
    let _ = path; // File contents use sync_all on every platform.
    Ok(())
}
fn persist_report(report: &Report) -> Result<()> {
    if let Some(dir) = &report.directory {
        let tmp = dir.join("report.tmp");
        let mut f = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(&tmp)?;
        f.write_all(&serde_json::to_vec_pretty(&report.value())?)?;
        f.sync_all()?;
        fs::rename(tmp, dir.join("report.json"))?;
        sync_directory(dir)?;
    }
    Ok(())
}
fn cancelled(cancel: &AtomicBool) -> Result<()> {
    ensure!(
        !cancel.load(Ordering::Relaxed),
        "cancelled before next sector / read chunk"
    );
    Ok(())
}

pub fn execute(
    bus: &mut impl Bus,
    request: Request,
    cancel: &AtomicBool,
    mut progress: impl FnMut(Progress),
) -> Report {
    let mut report = Report {
        operation: request.operation.name().into(),
        offset: request.offset,
        requested_bytes: request.operation.len(),
        jedec: None,
        actual_hz: 0,
        completed_bytes: 0,
        affected_sectors: vec![],
        directory: None,
        backup: None,
        data: vec![],
        complete: false,
        cancelled: false,
        error: None,
        result_unknown: false,
    };
    let result = (|| -> Result<()> {
        request.validate()?;
        cancelled(cancel)?;
        fs::create_dir_all(&request.output_dir)?;
        // The clock can be coarser than 1 µs (macOS), so jobs started together
        // in one process need the sequence number to get distinct directories.
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = request
            .output_dir
            .join(format!("flash-{stamp}-{}-{seq}", std::process::id()));
        fs::create_dir(&dir)?;
        for parent in request
            .output_dir
            .ancestors()
            .filter(|p| !p.as_os_str().is_empty())
        {
            sync_directory(parent)?;
        }
        report.directory = Some(dir.clone());
        persist_report(&report)?;
        let mut job = Job {
            bus,
            hz: request.hz,
            actual_hz: 0,
        };
        job.ready(Duration::from_secs(3))?;
        let id = job.xfer(&[0x9f, 0xff, 0xff, 0xff])?;
        report.jedec = Some([id[1], id[2], id[3]]);
        report.actual_hz = job.actual_hz;
        ensure!(
            id[1] == 0xef && matches!(id[2], 0x40 | 0x70) && id[3] == 0x18,
            "Unsupported JEDEC ID {:02X?}; only 3.3 V W25Q128 EF4018 / EF7018 is enabled",
            &id[1..]
        );
        ensure!(
            job.status(0x35)? & 0x80 == 0,
            "Flash is suspended; resume state was not changed"
        );
        if matches!(request.operation, Operation::Identify) {
            return Ok(());
        }
        let n = request.operation.len();
        if !request.operation.mutating() {
            let data = job.read(request.offset, n, |done| {
                cancelled(cancel)?;
                progress(Progress {
                    done,
                    total: n,
                    phase: "读取",
                });
                Ok(())
            })?;
            save_new(&dir.join("read.bin"), &data)?;
            report.data = data;
            if let Operation::Verify(expected) = &request.operation {
                ensure!(
                    report.data == *expected,
                    "readback mismatch at offset {:#x}",
                    request.offset
                        + report
                            .data
                            .iter()
                            .zip(expected)
                            .position(|(a, b)| a != b)
                            .unwrap_or(0) as u32
                );
            }
            report.completed_bytes = n;
            return Ok(());
        }
        job.writable()?;
        let (start, end) = request.affected_range();
        let backup = job.read(start, (end - start) as usize, |done| {
            cancelled(cancel)?;
            progress(Progress {
                done,
                total: (end - start) as usize,
                phase: "备份",
            });
            Ok(())
        })?;
        let backup_path = dir.join(format!("backup-{start:08x}-{end:08x}.bin"));
        save_new(&backup_path, &backup)?;
        report.backup = Some(backup_path);
        save_new(
            &dir.join("intent.json"),
            &serde_json::to_vec_pretty(&json!({
            "jedec":report.jedec,"offset":request.offset,"length":n,"operation":request.operation.name(),
            "backup_start":start,"backup_end_exclusive":end,"sector_size":SECTOR}))?,
        )?;
        if let Operation::Program(data) = &request.operation {
            save_new(&dir.join("input.bin"), data)?;
        }
        persist_report(&report)?;
        for sector in (start..end).step_by(SECTOR as usize) {
            cancelled(cancel)?;
            let base = (sector - start) as usize;
            let mut desired = backup[base..base + SECTOR as usize].to_vec();
            match &request.operation {
                Operation::Program(data) => {
                    let from = sector.max(request.offset);
                    let to = (sector + SECTOR).min(request.offset + n as u32);
                    desired[(from - sector) as usize..(to - sector) as usize].copy_from_slice(
                        &data[(from - request.offset) as usize..(to - request.offset) as usize],
                    );
                }
                Operation::Erase(_) => desired.fill(0xff),
                _ => unreachable!(),
            }
            // Persist intent before sending an irreversible command. If USB or
            // power disappears, this sector remains explicitly possibly affected.
            report.affected_sectors.push(sector);
            report.result_unknown = true;
            persist_report(&report)?;
            job.writable()?;
            job.erase(sector)?;
            // Cancellation waits for restoration + verification of this sector.
            // An in-flight command cannot be undone by cancelling USB.
            job.program(sector, &desired)?;
            let readback = job.read(sector, SECTOR as usize, |_| Ok(()))?;
            ensure!(
                readback == desired,
                "sector verification mismatch at {sector:#x}; backup retained"
            );
            report.result_unknown = false;
            report.completed_bytes += ((sector + SECTOR).min(request.offset + n as u32)
                - sector.max(request.offset)) as usize;
            persist_report(&report)?;
            progress(Progress {
                done: report.completed_bytes,
                total: n,
                phase: "已读回校验",
            });
        }
        Ok(())
    })();
    match result {
        Ok(()) => {
            report.complete = true;
            progress(Progress {
                done: report.requested_bytes,
                total: report.requested_bytes,
                phase: "完成",
            });
        }
        Err(e) => {
            report.cancelled = cancel.load(Ordering::Relaxed);
            if let Some(device) = e.downcast_ref::<DeviceError>() {
                report.result_unknown |= device.result_unknown;
            }
            report.error = Some(format!("{e:#}"));
        }
    }
    if let Err(e) = persist_report(&report).context("persist final Flash report") {
        report.complete = false;
        report.error = Some(format!(
            "{}; {e:#}",
            report
                .error
                .as_deref()
                .unwrap_or("Flash operation finished")
        ));
    }
    report
}

#[cfg(test)]
mod tests;
