use super::*;

/// Independent EEPROM oracle: writes wrap in the physical page (as hardware
/// does); reads address physical memory. It does not use Request's segmentation.
struct MemoryBus {
    memory: Vec<u8>,
    address_bytes: usize,
    bank_mask: u8,
    page: usize,
    limit: usize,
    prepares: usize,
    calls: Vec<TransferRequest>,
    probes: Vec<u8>,
    absent: Option<u8>,
    failure: Option<(usize, bool)>,
    write_protected: bool,
    short_read: bool,
    busy_left: usize,
    busy_after_write: usize,
}

impl MemoryBus {
    fn new(
        capacity: usize,
        address_bytes: usize,
        bank_mask: u8,
        page: usize,
        limit: usize,
    ) -> Self {
        Self {
            memory: (0..capacity)
                .map(|n| (n.wrapping_mul(37) ^ (n >> 8)) as u8)
                .collect(),
            address_bytes,
            bank_mask,
            page,
            limit,
            prepares: 0,
            calls: Vec::new(),
            probes: Vec::new(),
            absent: None,
            failure: None,
            write_protected: false,
            short_read: false,
            busy_left: 0,
            busy_after_write: 0,
        }
    }
    fn c16() -> Self {
        Self::new(2048, 1, 7, 16, 256)
    }
    fn writes(&self) -> usize {
        self.calls.iter().filter(|r| r.rlen == 0).count()
    }
}

impl Bus for MemoryBus {
    fn prepare(&mut self, _: &Request) -> Result<usize, DeviceError> {
        self.prepares += 1;
        Ok(self.limit)
    }
    fn probe(&mut self, address: u8) -> Result<bool, DeviceError> {
        self.probes.push(address);
        if self.absent == Some(address) {
            return Ok(false);
        }
        if self.busy_left > 0 {
            self.busy_left -= 1;
            return Ok(false);
        }
        Ok(true)
    }
    fn transfer(&mut self, r: &TransferRequest) -> Result<Vec<u8>, DeviceError> {
        assert_eq!(r.port, 0);
        assert!(r.wdata.len() <= self.limit && r.rlen <= self.limit);
        self.calls.push(r.clone());
        if let Some((index, unknown)) = self.failure {
            if self.calls.len() == index {
                let mut e = error("injected transfer failure");
                e.result_unknown = unknown;
                e.session_invalidated = unknown;
                return Err(e);
            }
        }
        let offset = if self.address_bytes == 1 {
            usize::from(r.addr & self.bank_mask) * 256 + usize::from(r.wdata[0])
        } else {
            usize::from(u16::from_be_bytes([r.wdata[0], r.wdata[1]]))
        };
        assert!(offset < self.memory.len());
        if r.rlen > 0 {
            assert_eq!(r.wdata.len(), self.address_bytes);
            let n = r.rlen - usize::from(self.short_read);
            return Ok((0..n)
                .map(|i| self.memory[(offset + i) % self.memory.len()])
                .collect());
        }
        if !self.write_protected {
            for (i, byte) in r.wdata[self.address_bytes..].iter().enumerate() {
                let address = offset / self.page * self.page + (offset % self.page + i) % self.page;
                self.memory[address] = *byte;
            }
        }
        self.busy_left = self.busy_after_write;
        Ok(Vec::new())
    }
}

fn request(operation: Operation) -> Request {
    Request {
        chip: Chip::C16,
        base_address: 0x50,
        page_size: 16,
        speed_hz: 100_000,
        offset: 0,
        operation,
        wait: WriteWait::AckPoll(100),
    }
}
fn run_test(bus: &mut impl Bus, r: Request) -> Report {
    execute_on(bus, r, &AtomicBool::new(false), |_| {})
}

#[test]
fn geometry_uses_bank_bits_or_big_endian_word_address() {
    let cases = [
        (Chip::C01, 128, 1, 0, 8),
        (Chip::C02, 256, 1, 0, 8),
        (Chip::C04, 512, 1, 1, 16),
        (Chip::C08, 1024, 1, 3, 16),
        (Chip::C16, 2048, 1, 7, 16),
        (Chip::C32, 4096, 2, 0, 32),
        (Chip::C64, 8192, 2, 0, 32),
        (Chip::C256, 32768, 2, 0, 64),
    ];
    for (chip, capacity, width, mask, page) in cases {
        for limit in [17, 64, 256] {
            let mut bus = MemoryBus::new(capacity, width, mask, page, limit);
            let mut r = request(Operation::Read(capacity as u32));
            r.chip = chip;
            r.page_size = page as u16;
            let out = run_test(&mut bus, r);
            assert_eq!(out.outcome, Outcome::Complete, "{chip:?}/{limit}");
            assert_eq!(out.readback, bus.memory);
            assert_eq!(bus.writes(), 0);
            assert_eq!(
                bus.probes,
                (0..=mask).map(|bank| 0x50 | bank).collect::<Vec<_>>()
            );
        }
    }
}

#[test]
fn cross_page_bank_and_usb_boundary_writes_preserve_neighbors() {
    for (chip, capacity, width, mask, page) in
        [(Chip::C16, 2048, 1, 7, 16), (Chip::C256, 32768, 2, 0, 64)]
    {
        for limit in [17, 32, 256] {
            for offset in [1, 15, 127, 250, 255, 511] {
                let mut bus = MemoryBus::new(capacity, width, mask, page, limit);
                let data = (0..277).map(|n| (n * 73 + 21) as u8).collect::<Vec<_>>();
                let mut expected = bus.memory.clone();
                expected[offset..offset + data.len()].copy_from_slice(&data);
                let mut r = request(Operation::Write(data.clone()));
                r.chip = chip;
                r.page_size = page as u16;
                r.offset = offset as u32;
                let out = run_test(&mut bus, r);
                assert_eq!(out.outcome, Outcome::Complete, "{chip:?}/{limit}/{offset}");
                assert_eq!(out.readback, data);
                assert_eq!(out.acknowledged, 277);
                assert_eq!(out.verified, 277);
                assert_eq!(bus.memory, expected, "neighbor corruption or page wrap");
                assert!(out.uncertain_range.is_none());
            }
        }
    }
}

#[test]
fn invalid_requests_never_touch_the_bus() {
    let base = request(Operation::Read(1));
    let mut cases = Vec::new();
    for address in [0x20, 0x51, 0x57, 0x58] {
        let mut r = base.clone();
        r.base_address = address;
        cases.push(r);
    }
    for hz in [0, 9999, 400001] {
        let mut r = base.clone();
        r.speed_hz = hz;
        cases.push(r);
    }
    for page in [0, 3, 256] {
        let mut r = base.clone();
        r.page_size = page;
        cases.push(r);
    }
    for offset in [2048, u32::MAX] {
        let mut r = base.clone();
        r.offset = offset;
        cases.push(r);
    }
    for op in [
        Operation::Read(0),
        Operation::Read(u32::MAX),
        Operation::Write(vec![]),
    ] {
        let mut r = base.clone();
        r.operation = op;
        cases.push(r);
    }
    for wait in [
        WriteWait::Fixed(0),
        WriteWait::Fixed(101),
        WriteWait::AckPoll(0),
    ] {
        let mut r = base.clone();
        r.wait = wait;
        cases.push(r);
    }
    for r in cases {
        let mut bus = MemoryBus::c16();
        let out = run_test(&mut bus, r);
        assert_eq!(out.outcome, Outcome::Failed);
        assert_eq!(bus.prepares, 0);
        assert!(bus.calls.is_empty() && bus.probes.is_empty());
    }
}

#[test]
fn transfer_limit_is_checked_before_data_and_small_buffers_terminate() {
    for limit in [0, 1] {
        let mut bus = MemoryBus::c16();
        bus.limit = limit;
        let out = run_test(&mut bus, request(Operation::Write(vec![1])));
        assert_eq!(out.outcome, Outcome::Failed);
        assert!(bus.calls.is_empty() && bus.probes.is_empty());
    }
    assert_eq!(
        request(Operation::Write(vec![2; 3])).segments(2).unwrap(),
        vec![(0, 1), (1, 1), (2, 1)]
    );
}

#[test]
fn every_address_bank_is_checked_before_the_first_write() {
    let mut bus = MemoryBus::c16();
    bus.absent = Some(0x51);
    let before = bus.memory.clone();
    let out = run_test(&mut bus, request(Operation::Write(vec![0; 512])));
    assert_eq!(out.outcome, Outcome::Failed);
    assert_eq!(bus.probes, vec![0x50, 0x51]);
    assert!(bus.calls.is_empty());
    assert_eq!(bus.memory, before);
    assert!(out.uncertain_range.is_none());
}

#[test]
fn busy_ack_poll_does_not_repeat_page_writes() {
    let mut bus = MemoryBus::c16();
    bus.busy_after_write = 2;
    let out = run_test(&mut bus, request(Operation::Write(vec![0xA5; 17])));
    assert_eq!(out.outcome, Outcome::Complete);
    assert_eq!(bus.writes(), 2);
    assert_eq!(bus.probes.len(), 7);
    assert_eq!(out.verified, 17);
}

#[test]
fn busy_timeout_stops_and_marks_the_unverified_page() {
    let mut bus = MemoryBus::c16();
    bus.busy_after_write = usize::MAX;
    let mut r = request(Operation::Write(vec![0xA5; 32]));
    r.wait = WriteWait::AckPoll(2);
    let out = run_test(&mut bus, r);
    assert_eq!(out.outcome, Outcome::Failed);
    assert_eq!(bus.writes(), 1);
    assert_eq!(out.acknowledged, 16);
    assert_eq!(out.verified, 0);
    assert!(out.readback.is_empty());
    assert_eq!(out.uncertain_range, Some((0, 16)));
    assert!(out.error.unwrap().result_unknown);
}

#[test]
fn failed_second_page_is_never_replayed_or_counted_as_verified() {
    for unknown in [true, false] {
        let mut bus = MemoryBus::c16();
        bus.failure = Some((3, unknown));
        let out = run_test(&mut bus, request(Operation::Write(vec![0xA5; 48])));
        assert_eq!(out.outcome, Outcome::Failed);
        assert_eq!(bus.calls.len(), 3);
        assert_eq!(out.verified, 16);
        assert_eq!(out.acknowledged, 16);
        assert_eq!(out.readback, vec![0xA5; 16]);
        assert_eq!(
            out.uncertain_range,
            if unknown { Some((16, 16)) } else { None }
        );
    }
}

#[test]
fn verify_transport_failure_keeps_page_uncertain() {
    let mut bus = MemoryBus::c16();
    bus.failure = Some((2, true));
    let out = run_test(&mut bus, request(Operation::Write(vec![0xA5; 32])));
    assert_eq!(out.outcome, Outcome::Failed);
    assert_eq!(bus.calls.len(), 2);
    assert_eq!(out.acknowledged, 16);
    assert_eq!(out.verified, 0);
    assert_eq!(out.uncertain_range, Some((0, 16)));
}

#[test]
fn write_protect_ack_is_not_success_and_stops_after_first_page() {
    let mut bus = MemoryBus::c16();
    bus.write_protected = true;
    let before = bus.memory.clone();
    let out = run_test(&mut bus, request(Operation::Write(vec![0xA5; 32])));
    assert_eq!(out.outcome, Outcome::Failed);
    assert_eq!(bus.writes(), 1);
    assert_eq!(out.verified, 0);
    assert!(out.mismatches > 0);
    assert_eq!(out.first_mismatch, Some((0, 0xA5, 0)));
    assert_eq!(out.readback, &before[..16]);
    assert_eq!(bus.memory, before);
    assert!(out.uncertain_range.is_none());
}

#[test]
fn short_read_never_fabricates_bytes_or_passes_verification() {
    for op in [Operation::Read(16), Operation::Write(vec![0xA5; 16])] {
        let mut bus = MemoryBus::c16();
        bus.short_read = true;
        let out = run_test(&mut bus, request(op));
        assert_eq!(out.outcome, Outcome::Failed);
        assert!(out.readback.is_empty());
        assert_eq!(out.verified, 0);
    }
}

#[test]
fn cancellation_before_start_or_during_page_wait_has_safe_boundaries() {
    let mut bus = MemoryBus::c16();
    let cancel = AtomicBool::new(true);
    let out = execute_on(
        &mut bus,
        request(Operation::Write(vec![0xA5; 48])),
        &cancel,
        |_| {},
    );
    assert_eq!(out.outcome, Outcome::Cancelled);
    assert_eq!(bus.prepares, 0);
    cancel.store(false, Ordering::Relaxed);
    let out = execute_on(
        &mut bus,
        request(Operation::Write(vec![0xA5; 48])),
        &cancel,
        |p| {
            if p.stage == Stage::Waiting {
                cancel.store(true, Ordering::Relaxed);
            }
        },
    );
    assert_eq!(out.outcome, Outcome::Cancelled);
    assert_eq!(bus.writes(), 1);
    assert_eq!(out.verified, 16);
    assert_eq!(out.readback, vec![0xA5; 16]);
    assert!(out.uncertain_range.is_none());
}

#[test]
fn cancelled_read_reports_only_completed_contiguous_bytes() {
    let mut bus = MemoryBus::c16();
    let cancel = AtomicBool::new(false);
    let out = execute_on(&mut bus, request(Operation::Read(2048)), &cancel, |p| {
        if p.completed > 0 {
            cancel.store(true, Ordering::Relaxed);
        }
    });
    assert_eq!(out.outcome, Outcome::Cancelled);
    assert_eq!(out.readback, &bus.memory[..256]);
    assert_eq!(bus.calls.len(), 1);
}

#[test]
fn offline_model_is_explicitly_rejected() {
    let mut device = Device::offline();
    let out = execute(
        &mut device,
        request(Operation::Write(vec![1, 2, 3])),
        &AtomicBool::new(false),
        |_| {},
    );
    assert_eq!(out.outcome, Outcome::Failed);
    assert!(out.error.unwrap().message.contains("真实 USB"));
    assert!(out.readback.is_empty());
    assert_eq!(out.acknowledged, 0);
    assert!(device.is_usable());
}
