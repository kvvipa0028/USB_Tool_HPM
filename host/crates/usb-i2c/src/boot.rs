//! Signed firmware packaging (`.ubtfw`), verification, wire protocol (`0x60..=0x66`),
//! and explicit in-process offline bootloader state model.

use std::fmt;

use crate::ed25519;

pub const CMD_BOOT_INFO: u8 = 0x60;
pub const CMD_BOOT_BEGIN: u8 = 0x61;
pub const CMD_BOOT_CHUNK: u8 = 0x62;
pub const CMD_BOOT_FINISH: u8 = 0x63;
pub const CMD_BOOT_COMMIT: u8 = 0x64;
pub const CMD_BOOT_CONFIRM: u8 = 0x65;
pub const CMD_BOOT_REBOOT: u8 = 0x66;

pub const UBT_FW_MAGIC: u32 = 0x3146_4255; // 'UBF1' LE
pub const UBT_FW_HDR_VERSION: u16 = 1;
pub const UBT_FW_HDR_SIZE: usize = 256;
pub const UBT_FW_SIGN_INPUT_LEN: usize = 72;
pub const UBT_TARGET_HPM6360: u32 = 1;
pub const UBT_TARGET_HPM6260: u32 = 2;

pub fn target_name(target_id: u32) -> &'static str {
    match target_id {
        UBT_TARGET_HPM6360 => "hpm6360",
        UBT_TARGET_HPM6260 => "hpm6260",
        _ => "unknown",
    }
}

pub fn is_supported_target(target_id: u32) -> bool {
    matches!(target_id, UBT_TARGET_HPM6360 | UBT_TARGET_HPM6260)
}
pub const UBT_APP_LOAD_ADDR: u32 = 0x8004_0000;
pub const UBT_HPM_DFU_SIG: u32 = 0x4850_4D21;
pub const UBT_SLOT_SIZE: usize = 0x0010_0000;
pub const UBT_PAYLOAD_MAX: usize = UBT_SLOT_SIZE - UBT_FW_HDR_SIZE;
pub const UBT_MAX_CHUNK: usize = 4096;
pub const UBT_INFO_LEN: usize = 64;

/// Non-production bench development Ed25519 keypair (never use in production).
pub const DEV_SIGN_SEED: [u8; 32] = *b"USB_I2C_DEV_TEST_SIGNING_KEY_V1\0";
pub const DEV_SIGN_PUBKEY: [u8; 32] = [
    0xf1, 0x3b, 0x04, 0x5b, 0x87, 0xfb, 0xf9, 0x6c,
    0xfc, 0x3b, 0x9c, 0xb2, 0x88, 0x08, 0x9b, 0x98,
    0xa8, 0x50, 0xed, 0x8f, 0x78, 0xe4, 0xfb, 0x81,
    0xeb, 0xe6, 0xad, 0x06, 0xcd, 0xb9, 0xe2, 0xad,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BootMode {
    Standalone,
    Bootloader,
    SlotApp,
    Unknown(u8),
}

impl BootMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Standalone => "standalone",
            Self::Bootloader => "bootloader",
            Self::SlotApp => "slot_app",
            Self::Unknown(_) => "unknown",
        }
    }
}

impl From<u8> for BootMode {
    fn from(v: u8) -> Self {
        match v {
            0 => Self::Standalone,
            1 => Self::Bootloader,
            2 => Self::SlotApp,
            x => Self::Unknown(x),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BootState {
    Empty,
    Confirmed,
    CopyBToA,
    Trial,
    RollbackCToA,
    Unknown(u8),
}

impl BootState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Empty => "empty",
            Self::Confirmed => "confirmed",
            Self::CopyBToA => "copy_b_to_a",
            Self::Trial => "trial",
            Self::RollbackCToA => "rollback_c_to_a",
            Self::Unknown(_) => "unknown",
        }
    }
}

impl From<u8> for BootState {
    fn from(v: u8) -> Self {
        match v {
            0 => Self::Empty,
            1 => Self::Confirmed,
            2 => Self::CopyBToA,
            3 => Self::Trial,
            4 => Self::RollbackCToA,
            x => Self::Unknown(x),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlashEncMode {
    None,
    PerDeviceExipV1,
    Unknown(u8),
}

impl FlashEncMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::PerDeviceExipV1 => "per_device_exip_v1",
            Self::Unknown(_) => "unknown",
        }
    }
}

impl From<u8> for FlashEncMode {
    fn from(v: u8) -> Self {
        match v {
            0 => Self::None,
            1 => Self::PerDeviceExipV1,
            x => Self::Unknown(x),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BootDetail {
    None,
    RollbackMaxAttempts,
    ActiveCorrupt,
    NoBackup,
    BackupCorrupt,
    BadMagic,
    BadHdrVer,
    BadTarget,
    BadLoadAddr,
    BadSize,
    BadHdrCrc,
    BadSig,
    BadHash,
    BadDfuSig,
    FlashIo,
    NotBootloader,
    BadOffset,
    NoUpload,
    NotVerified,
    EmptySlot,
    BindingMismatch,
    CryptoHw,
    Unknown(u32),
}

impl BootDetail {
    pub fn from_u32(v: u32) -> Self {
        match v {
            0 => Self::None,
            1 => Self::RollbackMaxAttempts,
            2 => Self::ActiveCorrupt,
            3 => Self::NoBackup,
            4 => Self::BackupCorrupt,
            10 => Self::BadMagic,
            11 => Self::BadHdrVer,
            12 => Self::BadTarget,
            13 => Self::BadLoadAddr,
            14 => Self::BadSize,
            15 => Self::BadHdrCrc,
            16 => Self::BadSig,
            17 => Self::BadHash,
            18 => Self::BadDfuSig,
            19 => Self::FlashIo,
            20 => Self::NotBootloader,
            21 => Self::BadOffset,
            22 => Self::NoUpload,
            23 => Self::NotVerified,
            24 => Self::EmptySlot,
            25 => Self::BindingMismatch,
            26 => Self::CryptoHw,
            x => Self::Unknown(x),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::RollbackMaxAttempts => "rollback_max_attempts",
            Self::ActiveCorrupt => "active_corrupt",
            Self::NoBackup => "no_backup",
            Self::BackupCorrupt => "backup_corrupt",
            Self::BadMagic => "bad_magic",
            Self::BadHdrVer => "bad_hdr_ver",
            Self::BadTarget => "bad_target",
            Self::BadLoadAddr => "bad_load_addr",
            Self::BadSize => "bad_size",
            Self::BadHdrCrc => "bad_hdr_crc",
            Self::BadSig => "bad_sig",
            Self::BadHash => "bad_hash",
            Self::BadDfuSig => "bad_dfu_sig",
            Self::FlashIo => "flash_io",
            Self::NotBootloader => "not_bootloader",
            Self::BadOffset => "bad_offset",
            Self::NoUpload => "no_upload",
            Self::NotVerified => "not_verified",
            Self::EmptySlot => "empty_slot",
            Self::BindingMismatch => "binding_mismatch",
            Self::CryptoHw => "crypto_hw",
            Self::Unknown(_) => "unknown",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BootStatus {
    Ok,
    BadRequest,
    IoError,
    Busy,
    Unsupported,
    Conflict,
    WrongRole,
    Unknown(u8),
}

impl BootStatus {
    pub fn from_wire(v: u8) -> Self {
        match v {
            0 => Self::Ok,
            3 => Self::BadRequest,
            4 => Self::IoError,
            5 => Self::Busy,
            6 => Self::Unsupported,
            7 => Self::Conflict,
            8 => Self::WrongRole,
            x => Self::Unknown(x),
        }
    }
}

#[derive(Debug, Clone)]
pub struct BootReplyError {
    pub status: BootStatus,
    pub detail: BootDetail,
    pub raw_detail: u32,
}

impl fmt::Display for BootReplyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "boot status {:?}, detail {:?} ({})",
            self.status, self.detail, self.raw_detail
        )
    }
}

impl std::error::Error for BootReplyError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BootInfo {
    pub mode: BootMode,
    pub state: BootState,
    pub boot_attempts: u8,
    pub max_attempts: u8,
    pub last_error: BootDetail,
    pub last_error_raw: u8,
    pub upload_active: bool,
    pub slot_c_valid: bool,
    pub meta0_valid: bool,
    pub meta1_valid: bool,
    pub staging_verified: bool,
    pub slot_a_size: u32,
    pub active_version: String,
    pub active_ver_packed: u32,
    pub active_build_seq: u32,
    pub staging_size: u32,
    pub slot_c_version: Option<String>,
    pub slot_c_ver_packed: u32,
    pub meta_seq: u32,
    pub running_version: String,
    pub running_ver_packed: u32,
    pub uid_hex: String,
    pub flash_enc_mode: FlashEncMode,
    pub flash_enc_flags: u8,
    pub otp_security_flags: u8,
    pub binding_fingerprint_hex: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FwHeader {
    pub magic: u32,
    pub header_version: u16,
    pub header_size: u16,
    pub target_id: u32,
    pub flags: u32,
    pub load_addr: u32,
    pub payload_size: u32,
    pub fw_major: u32,
    pub fw_minor: u32,
    pub fw_patch: u32,
    pub version: String,
    pub build_seq: u32,
    pub payload_sha256_hex: String,
}

pub fn format_ver(packed: u32) -> String {
    format!(
        "{}.{}.{}",
        (packed >> 16) & 0xff,
        (packed >> 8) & 0xff,
        packed & 0xff
    )
}

pub fn pack_ver(major: u32, minor: u32, patch: u32) -> u32 {
    ((major & 0xff) << 16) | ((minor & 0xff) << 8) | (patch & 0xff)
}

pub fn crc32_ieee(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc ^= u32::from(b);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

/// Package a raw `flash_dfu` application binary into a signed `.ubtfw` image
/// for an explicit target MCU (`UBT_TARGET_HPM6360` or `UBT_TARGET_HPM6260`).
pub fn pack_image_for_target(
    payload: &[u8],
    target_id: u32,
    major: u32,
    minor: u32,
    patch: u32,
    build_seq: u32,
    seed: &[u8; 32],
) -> Result<Vec<u8>, String> {
    if !is_supported_target(target_id) {
        return Err(format!("unsupported target_id {target_id}"));
    }
    if payload.len() < 16 || payload.len() > UBT_PAYLOAD_MAX {
        return Err(format!(
            "payload size {} bytes must be within 16..={} bytes",
            payload.len(),
            UBT_PAYLOAD_MAX
        ));
    }
    let sig_word = u32::from_le_bytes(payload[..4].try_into().unwrap());
    if sig_word != UBT_HPM_DFU_SIG {
        return Err(format!(
            "payload does not begin with flash_dfu HPM! magic (0x{UBT_HPM_DFU_SIG:08x}), got 0x{sig_word:08x}"
        ));
    }

    let payload_sha = ed25519::sha256(payload);
    let mut hdr = [0u8; UBT_FW_HDR_SIZE];
    hdr[0x00..0x04].copy_from_slice(&UBT_FW_MAGIC.to_le_bytes());
    hdr[0x04..0x06].copy_from_slice(&UBT_FW_HDR_VERSION.to_le_bytes());
    hdr[0x06..0x08].copy_from_slice(&(UBT_FW_HDR_SIZE as u16).to_le_bytes());
    hdr[0x08..0x0C].copy_from_slice(&target_id.to_le_bytes());
    hdr[0x0C..0x10].copy_from_slice(&0u32.to_le_bytes());
    hdr[0x10..0x14].copy_from_slice(&UBT_APP_LOAD_ADDR.to_le_bytes());
    hdr[0x14..0x18].copy_from_slice(&(payload.len() as u32).to_le_bytes());
    hdr[0x18..0x1C].copy_from_slice(&major.to_le_bytes());
    hdr[0x1C..0x20].copy_from_slice(&minor.to_le_bytes());
    hdr[0x20..0x24].copy_from_slice(&patch.to_le_bytes());
    hdr[0x24..0x28].copy_from_slice(&build_seq.to_le_bytes());
    hdr[0x28..0x48].copy_from_slice(&payload_sha);

    let ed_sig = ed25519::sign(&hdr[..UBT_FW_SIGN_INPUT_LEN], seed);
    hdr[0x48..0x88].copy_from_slice(&ed_sig);
    let crc = crc32_ieee(&hdr[..UBT_FW_HDR_SIZE - 4]);
    hdr[0xFC..0x100].copy_from_slice(&crc.to_le_bytes());

    let mut out = Vec::with_capacity(UBT_FW_HDR_SIZE + payload.len());
    out.extend_from_slice(&hdr);
    out.extend_from_slice(payload);
    Ok(out)
}

/// Package a raw `flash_dfu` application binary into a signed `.ubtfw` image
/// for the default `UBT_TARGET_HPM6360` target.
pub fn pack_image(
    payload: &[u8],
    major: u32,
    minor: u32,
    patch: u32,
    build_seq: u32,
    seed: &[u8; 32],
) -> Result<Vec<u8>, String> {
    pack_image_for_target(
        payload,
        UBT_TARGET_HPM6360,
        major,
        minor,
        patch,
        build_seq,
        seed,
    )
}

/// Verify an entire `.ubtfw` byte buffer against `pubkey` and decode its header.
pub fn verify_image(image: &[u8], pubkey: &[u8; 32]) -> Result<FwHeader, String> {
    if image.len() < UBT_FW_HDR_SIZE + 16 {
        return Err(format!("image too short ({} bytes)", image.len()));
    }
    let hdr_bytes = &image[..UBT_FW_HDR_SIZE];
    let magic = u32::from_le_bytes(hdr_bytes[0x00..0x04].try_into().unwrap());
    if magic != UBT_FW_MAGIC {
        return Err(format!("bad .ubtfw magic 0x{magic:08x}"));
    }
    let header_version = u16::from_le_bytes(hdr_bytes[0x04..0x06].try_into().unwrap());
    let header_size = u16::from_le_bytes(hdr_bytes[0x06..0x08].try_into().unwrap());
    if header_version != UBT_FW_HDR_VERSION || usize::from(header_size) != UBT_FW_HDR_SIZE {
        return Err(format!(
            "unsupported header v{header_version} size {header_size}"
        ));
    }
    let target_id = u32::from_le_bytes(hdr_bytes[0x08..0x0C].try_into().unwrap());
    if !is_supported_target(target_id) {
        return Err(format!("unexpected target_id {target_id}"));
    }
    let flags = u32::from_le_bytes(hdr_bytes[0x0C..0x10].try_into().unwrap());
    let load_addr = u32::from_le_bytes(hdr_bytes[0x10..0x14].try_into().unwrap());
    if load_addr != UBT_APP_LOAD_ADDR {
        return Err(format!("unexpected load_addr 0x{load_addr:08x}"));
    }
    let payload_size = u32::from_le_bytes(hdr_bytes[0x14..0x18].try_into().unwrap());
    if (payload_size as usize) < 16 || (payload_size as usize) > UBT_PAYLOAD_MAX {
        return Err(format!("invalid payload_size {payload_size}"));
    }
    let expected_crc = u32::from_le_bytes(hdr_bytes[0xFC..0x100].try_into().unwrap());
    if crc32_ieee(&hdr_bytes[..UBT_FW_HDR_SIZE - 4]) != expected_crc {
        return Err("header CRC32 mismatch".into());
    }
    let sig: [u8; 64] = hdr_bytes[0x48..0x88].try_into().unwrap();
    if !ed25519::verify(&sig, &hdr_bytes[..UBT_FW_SIGN_INPUT_LEN], pubkey) {
        return Err("Ed25519 signature verification failed".into());
    }

    let payload = &image[UBT_FW_HDR_SIZE..];
    if payload.len() != payload_size as usize {
        return Err(format!(
            "payload length {} does not match header payload_size {payload_size}",
            payload.len()
        ));
    }
    let dfu_sig = u32::from_le_bytes(payload[..4].try_into().unwrap());
    if dfu_sig != UBT_HPM_DFU_SIG {
        return Err(format!("payload missing HPM! magic (0x{dfu_sig:08x})"));
    }
    let actual_sha = ed25519::sha256(payload);
    if actual_sha != hdr_bytes[0x28..0x48] {
        return Err("payload SHA-256 mismatch".into());
    }

    let fw_major = u32::from_le_bytes(hdr_bytes[0x18..0x1C].try_into().unwrap());
    let fw_minor = u32::from_le_bytes(hdr_bytes[0x1C..0x20].try_into().unwrap());
    let fw_patch = u32::from_le_bytes(hdr_bytes[0x20..0x24].try_into().unwrap());
    let build_seq = u32::from_le_bytes(hdr_bytes[0x24..0x28].try_into().unwrap());
    Ok(FwHeader {
        magic,
        header_version,
        header_size,
        target_id,
        flags,
        load_addr,
        payload_size,
        fw_major,
        fw_minor,
        fw_patch,
        version: format!("{fw_major}.{fw_minor}.{fw_patch}"),
        build_seq,
        payload_sha256_hex: to_hex(&actual_sha),
    })
}

pub fn decode_info(d: &[u8]) -> Result<BootInfo, String> {
    if d.len() != UBT_INFO_LEN {
        return Err(format!("expected {UBT_INFO_LEN} bytes for BOOT_INFO, got {}", d.len()));
    }
    let meta_flags = d[0x07];
    let slot_c_valid = d[0x06] != 0;
    let slot_c_ver_packed = u32::from_le_bytes(d[0x18..0x1C].try_into().unwrap());
    let active_ver_packed = u32::from_le_bytes(d[0x0C..0x10].try_into().unwrap());
    let running_ver_packed = u32::from_le_bytes(d[0x30..0x34].try_into().unwrap());
    Ok(BootInfo {
        mode: BootMode::from(d[0x00]),
        state: BootState::from(d[0x01]),
        boot_attempts: d[0x02],
        max_attempts: d[0x03],
        last_error: BootDetail::from_u32(u32::from(d[0x04])),
        last_error_raw: d[0x04],
        upload_active: d[0x05] != 0,
        slot_c_valid,
        meta0_valid: (meta_flags & 1) != 0,
        meta1_valid: (meta_flags & 2) != 0,
        staging_verified: (meta_flags & 4) != 0,
        slot_a_size: u32::from_le_bytes(d[0x08..0x0C].try_into().unwrap()),
        active_version: format_ver(active_ver_packed),
        active_ver_packed,
        active_build_seq: u32::from_le_bytes(d[0x10..0x14].try_into().unwrap()),
        staging_size: u32::from_le_bytes(d[0x14..0x18].try_into().unwrap()),
        slot_c_version: slot_c_valid.then(|| format_ver(slot_c_ver_packed)),
        slot_c_ver_packed,
        meta_seq: u32::from_le_bytes(d[0x1C..0x20].try_into().unwrap()),
        running_version: format_ver(running_ver_packed),
        running_ver_packed,
        uid_hex: to_hex(&d[0x20..0x30]),
        flash_enc_mode: FlashEncMode::from(d[0x34]),
        flash_enc_flags: d[0x35],
        otp_security_flags: d[0x36],
        binding_fingerprint_hex: to_hex(&d[0x38..0x40]),
    })
}

pub fn encode_simple(cmd: u8, seq: u8, wdata: &[u8], rlen: usize) -> Vec<u8> {
    let mut v = vec![cmd, seq, 0, 0];
    v.extend_from_slice(&(wdata.len() as u16).to_le_bytes());
    v.extend_from_slice(&(rlen as u16).to_le_bytes());
    v.extend_from_slice(wdata);
    v
}

pub fn encode_chunk(seq: u8, offset: u32, payload: &[u8]) -> Result<Vec<u8>, String> {
    if payload.is_empty() || payload.len() > UBT_MAX_CHUNK {
        return Err(format!("chunk size {} must be 1..={UBT_MAX_CHUNK}", payload.len()));
    }
    let mut w = Vec::with_capacity(4 + payload.len());
    w.extend_from_slice(&offset.to_le_bytes());
    w.extend_from_slice(payload);
    Ok(encode_simple(CMD_BOOT_CHUNK, seq, &w, 0))
}

fn to_hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write;
        let _ = write!(&mut s, "{b:02x}");
    }
    s
}

/// In-process functional bootloader model used only when `--offline` is selected.
pub struct OfflineBootModel {
    pub target_id: u32,
    pub mode: BootMode,
    pub state: BootState,
    pub boot_attempts: u8,
    pub max_attempts: u8,
    pub last_error: BootDetail,
    pub slot_a_size: u32,
    pub active_ver: u32,
    pub active_build_seq: u32,
    pub running_ver: u32,
    pub meta_seq: u32,
    pub slot_b: Option<Vec<u8>>,
    pub slot_c: Option<Vec<u8>>,
    upload: Option<(usize, Vec<u8>)>,
    staging_verified: Option<FwHeader>,
}

impl Default for OfflineBootModel {
    fn default() -> Self {
        Self::new()
    }
}

impl OfflineBootModel {
    pub fn new() -> Self {
        Self::with_target(UBT_TARGET_HPM6360)
    }

    pub fn with_target(target_id: u32) -> Self {
        Self {
            target_id,
            mode: BootMode::Bootloader,
            state: BootState::Empty,
            boot_attempts: 0,
            max_attempts: 3,
            last_error: BootDetail::None,
            slot_a_size: 0,
            active_ver: 0,
            active_build_seq: 0,
            running_ver: pack_ver(0, 1, 0),
            meta_seq: 1,
            slot_b: None,
            slot_c: None,
            upload: None,
            staging_verified: None,
        }
    }

    pub fn info(&self) -> BootInfo {
        let slot_c_hdr = self
            .slot_c
            .as_deref()
            .and_then(|b| verify_image(b, &DEV_SIGN_PUBKEY).ok());
        let slot_c_ver_packed = slot_c_hdr
            .as_ref()
            .map(|h| pack_ver(h.fw_major, h.fw_minor, h.fw_patch))
            .unwrap_or(0);
        BootInfo {
            mode: self.mode,
            state: self.state,
            boot_attempts: self.boot_attempts,
            max_attempts: self.max_attempts,
            last_error: self.last_error,
            last_error_raw: 0,
            upload_active: self.upload.is_some(),
            slot_c_valid: slot_c_hdr.is_some(),
            meta0_valid: true,
            meta1_valid: true,
            staging_verified: self.staging_verified.is_some(),
            slot_a_size: self.slot_a_size,
            active_version: format_ver(self.active_ver),
            active_ver_packed: self.active_ver,
            active_build_seq: self.active_build_seq,
            staging_size: self
                .upload
                .as_ref()
                .map(|(_, b)| b.len() as u32)
                .unwrap_or(0),
            slot_c_version: slot_c_hdr.map(|h| h.version),
            slot_c_ver_packed,
            meta_seq: self.meta_seq,
            running_version: format_ver(self.running_ver),
            running_ver_packed: self.running_ver,
            uid_hex: "a0a1a2a3a4a5a6a7a8a9aaabacadaeaf".into(),
            flash_enc_mode: if self.mode == BootMode::Standalone {
                FlashEncMode::None
            } else {
                FlashEncMode::PerDeviceExipV1
            },
            flash_enc_flags: if self.mode == BootMode::Standalone {
                0
            } else if self.mode == BootMode::SlotApp {
                0x17
            } else {
                0x07
            },
            otp_security_flags: 0,
            binding_fingerprint_hex: "b1e2c3d4e5f60708".into(),
        }
    }

    pub fn begin(&mut self, header: &[u8; UBT_FW_HDR_SIZE]) -> Result<(), BootReplyError> {
        if self.mode != BootMode::Bootloader {
            return Err(BootReplyError {
                status: BootStatus::WrongRole,
                detail: BootDetail::NotBootloader,
                raw_detail: 20,
            });
        }
        let target_id = u32::from_le_bytes(header[0x08..0x0C].try_into().unwrap());
        if target_id != self.target_id {
            return Err(BootReplyError {
                status: BootStatus::BadRequest,
                detail: BootDetail::BadTarget,
                raw_detail: 12,
            });
        }
        let payload_size = u32::from_le_bytes(header[0x14..0x18].try_into().unwrap()) as usize;
        let expected_crc = u32::from_le_bytes(header[0xFC..0x100].try_into().unwrap());
        let sig: [u8; 64] = header[0x48..0x88].try_into().unwrap();
        if crc32_ieee(&header[..UBT_FW_HDR_SIZE - 4]) != expected_crc
            || !ed25519::verify(&sig, &header[..UBT_FW_SIGN_INPUT_LEN], &DEV_SIGN_PUBKEY)
        {
            return Err(BootReplyError {
                status: BootStatus::BadRequest,
                detail: BootDetail::BadSig,
                raw_detail: 16,
            });
        }
        if self.state == BootState::Confirmed {
            if let Some(prev_b) = &self.slot_b {
                self.slot_c = Some(prev_b.clone());
            }
        }
        self.staging_verified = None;
        self.upload = Some((UBT_FW_HDR_SIZE + payload_size, header.to_vec()));
        Ok(())
    }

    pub fn chunk(&mut self, offset: u32, data: &[u8]) -> Result<(), BootReplyError> {
        let Some((expected, buf)) = &mut self.upload else {
            return Err(BootReplyError {
                status: BootStatus::Conflict,
                detail: BootDetail::NoUpload,
                raw_detail: 22,
            });
        };
        if offset as usize != buf.len() || buf.len() + data.len() > *expected {
            return Err(BootReplyError {
                status: BootStatus::BadRequest,
                detail: BootDetail::BadOffset,
                raw_detail: 21,
            });
        }
        buf.extend_from_slice(data);
        Ok(())
    }

    pub fn finish(&mut self) -> Result<[u8; 32], BootReplyError> {
        let Some((expected, buf)) = self.upload.take() else {
            return Err(BootReplyError {
                status: BootStatus::Conflict,
                detail: BootDetail::NoUpload,
                raw_detail: 22,
            });
        };
        if buf.len() != expected {
            return Err(BootReplyError {
                status: BootStatus::BadRequest,
                detail: BootDetail::BadSize,
                raw_detail: 14,
            });
        }
        let hdr = verify_image(&buf, &DEV_SIGN_PUBKEY).map_err(|_| BootReplyError {
            status: BootStatus::BadRequest,
            detail: BootDetail::BadHash,
            raw_detail: 17,
        })?;
        let sha = ed25519::sha256(&buf[UBT_FW_HDR_SIZE..]);
        self.slot_b = Some(buf);
        self.staging_verified = Some(hdr);
        Ok(sha)
    }

    pub fn commit(&mut self) -> Result<(), BootReplyError> {
        let Some(hdr) = self.staging_verified.take() else {
            return Err(BootReplyError {
                status: BootStatus::Conflict,
                detail: BootDetail::NotVerified,
                raw_detail: 23,
            });
        };
        self.state = BootState::Trial;
        self.boot_attempts = 0;
        self.slot_a_size = hdr.payload_size;
        self.active_ver = pack_ver(hdr.fw_major, hdr.fw_minor, hdr.fw_patch);
        self.active_build_seq = hdr.build_seq;
        self.meta_seq += 2;
        Ok(())
    }

    pub fn confirm(&mut self) -> Result<(), BootReplyError> {
        if self.state == BootState::Empty {
            return Err(BootReplyError {
                status: BootStatus::Conflict,
                detail: BootDetail::EmptySlot,
                raw_detail: 24,
            });
        }
        self.state = BootState::Confirmed;
        self.boot_attempts = 0;
        self.last_error = BootDetail::None;
        self.meta_seq += 1;
        Ok(())
    }

    pub fn reboot(&mut self, to_bootloader: bool) -> Result<(), BootReplyError> {
        if to_bootloader {
            self.mode = BootMode::Bootloader;
            self.running_ver = pack_ver(0, 1, 0);
            return Ok(());
        }
        match self.state {
            BootState::Empty => {
                self.mode = BootMode::Bootloader;
                self.running_ver = pack_ver(0, 1, 0);
            }
            BootState::Trial => {
                if self.boot_attempts < self.max_attempts {
                    self.boot_attempts += 1;
                    self.meta_seq += 1;
                    self.mode = BootMode::SlotApp;
                    self.running_ver = self.active_ver;
                } else if let Some(c) = &self.slot_c {
                    let hdr = verify_image(c, &DEV_SIGN_PUBKEY).unwrap();
                    self.slot_a_size = hdr.payload_size;
                    self.active_ver = pack_ver(hdr.fw_major, hdr.fw_minor, hdr.fw_patch);
                    self.active_build_seq = hdr.build_seq;
                    self.state = BootState::Confirmed;
                    self.boot_attempts = 0;
                    self.last_error = BootDetail::RollbackMaxAttempts;
                    self.meta_seq += 2;
                    self.mode = BootMode::SlotApp;
                    self.running_ver = self.active_ver;
                } else {
                    self.state = BootState::Empty;
                    self.mode = BootMode::Bootloader;
                }
            }
            BootState::Confirmed => {
                self.mode = BootMode::SlotApp;
                self.running_ver = self.active_ver;
            }
            _ => {}
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dummy_payload(tag: u8) -> Vec<u8> {
        let mut v = vec![tag; 4096];
        v[..4].copy_from_slice(&UBT_HPM_DFU_SIG.to_le_bytes());
        v
    }

    #[test]
    fn pack_verify_and_offline_rollback() {
        let p0 = dummy_payload(0x11);
        let p1 = dummy_payload(0x22);
        let img0 = pack_image(&p0, 0, 7, 0, 1, &DEV_SIGN_SEED).unwrap();
        let img1 = pack_image(&p1, 0, 7, 1, 2, &DEV_SIGN_SEED).unwrap();
        let hdr0 = verify_image(&img0, &DEV_SIGN_PUBKEY).unwrap();
        assert_eq!(hdr0.version, "0.7.0");

        let mut bad = img0.clone();
        bad[UBT_FW_HDR_SIZE + 5] ^= 0x55;
        assert!(verify_image(&bad, &DEV_SIGN_PUBKEY).is_err());

        let mut model = OfflineBootModel::new();
        model.begin(img0[..256].try_into().unwrap()).unwrap();
        model.chunk(256, &img0[256..]).unwrap();
        model.finish().unwrap();
        model.commit().unwrap();
        model.reboot(false).unwrap();
        assert_eq!(model.info().state, BootState::Trial);
        assert_eq!(model.info().running_version, "0.7.0");
        model.confirm().unwrap();
        assert_eq!(model.info().state, BootState::Confirmed);

        model.reboot(true).unwrap();
        model.begin(img1[..256].try_into().unwrap()).unwrap();
        model.chunk(256, &img1[256..]).unwrap();
        model.finish().unwrap();
        model.commit().unwrap();
        for att in 1..=3 {
            model.reboot(false).unwrap();
            assert_eq!(model.info().boot_attempts, att);
            assert_eq!(model.info().running_version, "0.7.1");
        }
        // 4th boot rolls back to 0.7.0
        model.reboot(false).unwrap();
        let info = model.info();
        assert_eq!(info.running_version, "0.7.0");
        assert_eq!(info.state, BootState::Confirmed);
        assert_eq!(info.last_error, BootDetail::RollbackMaxAttempts);
    }

    #[test]
    fn hpm6260_target_pack_verify_and_mismatch_rejection() {
        let p = dummy_payload(0x33);
        let img6260 = pack_image_for_target(&p, UBT_TARGET_HPM6260, 0, 7, 2, 5, &DEV_SIGN_SEED)
            .expect("pack HPM6260");
        let hdr = verify_image(&img6260, &DEV_SIGN_PUBKEY).expect("verify HPM6260");
        assert_eq!(hdr.target_id, UBT_TARGET_HPM6260);
        assert_eq!(target_name(hdr.target_id), "hpm6260");

        assert!(pack_image_for_target(&p, 99, 0, 7, 2, 5, &DEV_SIGN_SEED).is_err());

        let img6360 = pack_image(&p, 0, 7, 2, 5, &DEV_SIGN_SEED).unwrap();
        let mut model = OfflineBootModel::with_target(UBT_TARGET_HPM6260);
        let err = model
            .begin(img6360[..256].try_into().unwrap())
            .expect_err("HPM6260 model must reject HPM6360 image");
        assert_eq!(err.detail, BootDetail::BadTarget);

        model.begin(img6260[..256].try_into().unwrap()).unwrap();
        model.chunk(256, &img6260[256..]).unwrap();
        model.finish().unwrap();
        model.commit().unwrap();
        assert_eq!(model.info().flash_enc_mode, FlashEncMode::PerDeviceExipV1);
        assert_eq!(model.info().flash_enc_flags, 0x07);
        model.reboot(false).unwrap();
        assert_eq!(model.info().flash_enc_flags, 0x17);
    }

    #[test]
    fn decode_info_handles_legacy_and_encrypted_telemetry() {
        let mut raw = [0u8; UBT_INFO_LEN];
        raw[0x00] = 1; // Bootloader
        raw[0x01] = 1; // Confirmed
        let legacy = decode_info(&raw).unwrap();
        assert_eq!(legacy.flash_enc_mode, FlashEncMode::None);
        assert_eq!(legacy.flash_enc_flags, 0);
        assert_eq!(legacy.binding_fingerprint_hex, "0000000000000000");

        raw[0x04] = 25; // BindingMismatch
        raw[0x34] = 1; // PerDeviceExipV1
        raw[0x35] = 0x17;
        raw[0x36] = 0x03;
        raw[0x38..0x40].copy_from_slice(&[0xde, 0xad, 0xbe, 0xef, 0x11, 0x22, 0x33, 0x44]);
        let enc = decode_info(&raw).unwrap();
        assert_eq!(enc.last_error, BootDetail::BindingMismatch);
        assert_eq!(enc.flash_enc_mode, FlashEncMode::PerDeviceExipV1);
        assert_eq!(enc.flash_enc_flags, 0x17);
        assert_eq!(enc.otp_security_flags, 0x03);
        assert_eq!(enc.binding_fingerprint_hex, "deadbeef11223344");
        assert_eq!(BootDetail::from_u32(26), BootDetail::CryptoHw);
    }
}
