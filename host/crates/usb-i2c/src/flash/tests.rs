use super::*;
struct Fake {
    bytes: Vec<u8>,
    wel: bool,
    protected: bool,
    id: [u8; 3],
    writes: usize,
    fail_page: bool,
    pages: Vec<(u32, usize)>,
    stuck_after_page: bool,
    busy: bool,
    sr2: u8,
}
impl Fake {
    fn new() -> Self {
        Self {
            bytes: (0..8192).map(|i| (i % 251) as u8).collect(),
            wel: false,
            protected: false,
            id: [0xef, 0x40, 0x18],
            writes: 0,
            fail_page: false,
            pages: vec![],
            stuck_after_page: false,
            busy: false,
            sr2: 0,
        }
    }
}
impl Bus for Fake {
    fn transfer(&mut self, hz: u32, tx: &[u8]) -> Result<(u32, Vec<u8>)> {
        let mut rx = vec![0; tx.len()];
        let addr = || (u32::from(tx[1]) << 16 | u32::from(tx[2]) << 8 | u32::from(tx[3])) as usize;
        match tx[0] {
            0x9f => rx[1..].copy_from_slice(&self.id),
            0x05 => {
                rx[1] = (u8::from(self.wel) * 2)
                    | if self.protected { 4 } else { 0 }
                    | u8::from(self.busy)
            }
            0x35 => rx[1] = self.sr2,
            0x06 => self.wel = true,
            0x03 => {
                let a = addr();
                rx[4..].copy_from_slice(&self.bytes[a..a + tx.len() - 4]);
            }
            0x20 => {
                assert!(self.wel);
                let a = addr();
                assert_eq!(a % 4096, 0);
                self.bytes[a..a + 4096].fill(0xff);
                self.wel = false;
                self.writes += 1;
            }
            0x02 => {
                assert!(self.wel);
                let a = addr();
                let n = tx.len() - 4;
                assert!(a % 256 + n <= 256);
                self.pages.push((a as u32, n));
                self.writes += 1;
                if self.fail_page {
                    bail!("injected transport failure after erase");
                }
                for (dst, src) in self.bytes[a..a + n].iter_mut().zip(&tx[4..]) {
                    *dst &= src;
                }
                self.wel = false;
                self.busy = self.stuck_after_page;
            }
            _ => panic!("unexpected command"),
        }
        Ok((hz, rx))
    }
}
fn req(operation: Operation, offset: u32) -> Request {
    Request {
        offset,
        hz: 1_000_000,
        operation,
        output_dir: std::env::temp_dir().join("usb-i2c-flash-tests"),
    }
}
fn cleanup(r: &Report) {
    if let Some(dir) = &r.directory {
        fs::remove_dir_all(dir).unwrap();
    }
}
#[test]
fn program_crosses_pages_and_sectors_and_preserves_every_other_byte() {
    let mut b = Fake::new();
    let old = b.bytes.clone();
    let data = vec![0xa6; 300];
    let r = execute(
        &mut b,
        req(Operation::Program(data.clone()), 4000),
        &AtomicBool::new(false),
        |_| {},
    );
    assert!(r.complete, "{:?}", r.error);
    assert_eq!(r.completed_bytes, 300);
    assert_eq!(r.affected_sectors, vec![0, 4096]);
    assert_eq!(&b.bytes[..4000], &old[..4000]);
    assert_eq!(&b.bytes[4000..4300], &data);
    assert_eq!(&b.bytes[4300..], &old[4300..]);
    assert_eq!(fs::read(r.backup.as_ref().unwrap()).unwrap(), old);
    assert!(!r.result_unknown);
    cleanup(&r);
}
#[test]
fn cancellation_finishes_restoring_the_current_sector() {
    let mut b = Fake::new();
    let old = b.bytes.clone();
    let cancel = AtomicBool::new(false);
    let r = execute(
        &mut b,
        req(Operation::Program(vec![0x55; 8000]), 0),
        &cancel,
        |p| {
            if p.phase == "已读回校验" {
                cancel.store(true, Ordering::Relaxed);
            }
        },
    );
    assert!(!r.complete && r.cancelled && !r.result_unknown);
    assert_eq!(r.completed_bytes, 4096);
    assert_eq!(&b.bytes[4096..], &old[4096..]);
    assert_eq!(r.affected_sectors, vec![0]);
    cleanup(&r);
}
#[test]
fn failure_keeps_backup_and_never_replays_a_program() {
    let mut b = Fake::new();
    b.fail_page = true;
    let old = b.bytes.clone();
    let r = execute(
        &mut b,
        req(Operation::Program(vec![0x55; 32]), 128),
        &AtomicBool::new(false),
        |_| {},
    );
    assert!(!r.complete && r.result_unknown);
    assert_eq!(b.writes, 2);
    assert_eq!(r.completed_bytes, 0);
    assert_eq!(fs::read(r.backup.as_ref().unwrap()).unwrap(), old[..4096]);
    cleanup(&r);
}
#[test]
fn protected_or_unknown_parts_never_mutate() {
    for protected in [true, false] {
        let mut b = Fake::new();
        b.protected = protected;
        if !protected {
            b.id = [0, 0, 0];
        }
        let r = execute(
            &mut b,
            req(Operation::Erase(4096), 0),
            &AtomicBool::new(false),
            |_| {},
        );
        assert!(!r.complete);
        assert_eq!(b.writes, 0);
        cleanup(&r);
    }
}
#[test]
fn read_and_verify_compare_real_data() {
    let mut b = Fake::new();
    let expected = b.bytes[100..600].to_vec();
    let r = execute(
        &mut b,
        req(Operation::Verify(expected), 100),
        &AtomicBool::new(false),
        |_| {},
    );
    assert!(r.complete);
    assert_eq!(r.data.len(), 500);
    cleanup(&r);
    let r = execute(
        &mut b,
        req(Operation::Verify(vec![0; 500]), 100),
        &AtomicBool::new(false),
        |_| {},
    );
    assert!(!r.complete && r.error.as_ref().unwrap().contains("mismatch"));
    assert_eq!(b.writes, 0);
    cleanup(&r);
}
#[test]
fn bounds_alignment_and_pre_cancel_do_not_touch_bus() {
    for r in [
        req(Operation::Read(0), 0),
        req(Operation::Read(1), CAPACITY),
        req(Operation::Erase(4096), 1),
        req(Operation::Program(vec![0; 2]), CAPACITY - 1),
    ] {
        assert!(r.validate().is_err());
    }
    let mut b = Fake::new();
    let r = execute(
        &mut b,
        req(Operation::Erase(4096), 0),
        &AtomicBool::new(true),
        |_| {},
    );
    assert!(r.cancelled && r.directory.is_none());
    assert_eq!(b.writes, 0);
}
#[test]
fn erase_is_backed_up_and_verified_ff() {
    let mut b = Fake::new();
    let old = b.bytes.clone();
    let r = execute(
        &mut b,
        req(Operation::Erase(4096), 4096),
        &AtomicBool::new(false),
        |_| {},
    );
    assert!(r.complete);
    assert_eq!(&b.bytes[..4096], &old[..4096]);
    assert!(b.bytes[4096..].iter().all(|v| *v == 0xff));
    assert_eq!(fs::read(r.backup.as_ref().unwrap()).unwrap(), old[4096..]);
    cleanup(&r);
}

#[test]
fn low_voltage_id_and_suspended_chip_are_rejected() {
    for (id, sr2) in [
        ([0xef, 0x60, 0x18], 0),
        ([0xef, 0x40, 0x18], 0x80),
        ([0xef, 0x40, 0x18], 0x40),
    ] {
        let mut b = Fake::new();
        b.id = id;
        b.sr2 = sr2;
        let r = execute(
            &mut b,
            req(Operation::Erase(4096), 0),
            &AtomicBool::new(false),
            |_| {},
        );
        assert!(!r.complete && b.writes == 0);
        cleanup(&r);
    }
    let mut b = Fake::new();
    b.id = [0xef, 0x70, 0x18];
    let r = execute(
        &mut b,
        req(Operation::Identify, 0),
        &AtomicBool::new(false),
        |_| {},
    );
    assert!(r.complete);
    cleanup(&r);
}
#[test]
fn wip_timeout_does_not_reissue_the_page_command() {
    let mut b = Fake::new();
    b.stuck_after_page = true;
    let r = execute(
        &mut b,
        req(Operation::Program(vec![0x55; 32]), 0),
        &AtomicBool::new(false),
        |_| {},
    );
    assert!(!r.complete && r.result_unknown);
    assert!(r.error.as_ref().unwrap().contains("WIP timeout"));
    assert_eq!(b.pages.len(), 1);
    assert_eq!(b.writes, 2);
    cleanup(&r);
}
