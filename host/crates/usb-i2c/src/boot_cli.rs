use std::fs;
use std::path::PathBuf;
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Context, Result};
use clap::{Subcommand, ValueEnum};
use serde_json::{json, Value};
use usb_i2c::boot::{
    pack_image_for_target, target_name, verify_image, BootInfo, BootMode, FwHeader,
    OfflineBootModel, DEV_SIGN_PUBKEY, DEV_SIGN_SEED, UBT_FW_HDR_SIZE, UBT_MAX_CHUNK,
    UBT_TARGET_HPM6260, UBT_TARGET_HPM6360,
};
use usb_i2c::bridge::Bridge;

fn header_json(h: &FwHeader) -> Value {
    json!({
        "magic": format!("0x{:08x}", h.magic),
        "header_version": h.header_version,
        "header_size": h.header_size,
        "target_id": h.target_id,
        "target_name": target_name(h.target_id),
        "flags": h.flags,
        "load_addr": format!("0x{:08x}", h.load_addr),
        "payload_size": h.payload_size,
        "version": h.version,
        "build_seq": h.build_seq,
        "payload_sha256_hex": h.payload_sha256_hex,
    })
}

fn info_json(i: &BootInfo) -> Value {
    json!({
        "mode": i.mode.as_str(),
        "state": i.state.as_str(),
        "boot_attempts": i.boot_attempts,
        "max_attempts": i.max_attempts,
        "last_error": i.last_error.as_str(),
        "last_error_raw": i.last_error_raw,
        "upload_active": i.upload_active,
        "slot_c_valid": i.slot_c_valid,
        "meta0_valid": i.meta0_valid,
        "meta1_valid": i.meta1_valid,
        "staging_verified": i.staging_verified,
        "slot_a_size": i.slot_a_size,
        "active_version": i.active_version,
        "active_build_seq": i.active_build_seq,
        "staging_size": i.staging_size,
        "slot_c_version": i.slot_c_version,
        "meta_seq": i.meta_seq,
        "running_version": i.running_version,
        "uid_hex": i.uid_hex,
        "flash_enc_mode": i.flash_enc_mode.as_str(),
        "flash_enc_flags": i.flash_enc_flags,
        "otp_security_flags": i.otp_security_flags,
        "binding_fingerprint_hex": i.binding_fingerprint_hex,
    })
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum RebootTarget {
    Bootloader,
    App,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum BootTarget {
    Hpm6360,
    Hpm6260,
}

impl BootTarget {
    fn id(self) -> u32 {
        match self {
            Self::Hpm6360 => UBT_TARGET_HPM6360,
            Self::Hpm6260 => UBT_TARGET_HPM6260,
        }
    }
}

#[derive(Subcommand, Debug)]
pub enum Command {
    /// Sign a flash_dfu .bin payload into a .ubtfw firmware package.
    Pack {
        #[arg(long)]
        input: PathBuf,
        #[arg(long)]
        output: PathBuf,
        #[arg(long)]
        version: String,
        #[arg(long, default_value_t = 1)]
        seq: u32,
        /// Target MCU embedded into the signed .ubtfw header.
        #[arg(long, value_enum, default_value_t = BootTarget::Hpm6360)]
        target: BootTarget,
        /// Use the fixed non-production bench development keypair.
        #[arg(long, conflicts_with = "key_file")]
        dev_key: bool,
        /// 32-byte raw Ed25519 private seed file or 64-hex string file.
        #[arg(long)]
        key_file: Option<PathBuf>,
    },
    /// Verify a .ubtfw image locally (header CRC32, Ed25519 signature, SHA-256).
    Verify {
        image: PathBuf,
        /// 32-byte hex public key (defaults to the non-production dev key).
        #[arg(long)]
        pubkey: Option<String>,
    },
    /// Query bootloader/app state, version, attempts, slot C backup, and chip UID.
    Info,
    /// Reboot target between bootloader and application.
    Reboot {
        #[arg(long, value_enum)]
        to: RebootTarget,
        #[arg(long)]
        no_wait: bool,
    },
    /// Confirm the active trial firmware so future reboots stay on it.
    Confirm,
    /// Upload signed .ubtfw via Bootloader, commit to Slot A, and optionally confirm.
    Flash {
        image: PathBuf,
        /// Confirm active image after rebooting into Slot A.
        #[arg(long)]
        confirm: bool,
        /// Stay in Bootloader after COMMIT (leave trial pending for manual reset).
        #[arg(long)]
        no_reboot: bool,
    },
}

fn parse_version(s: &str) -> Result<(u32, u32, u32)> {
    let parts: Vec<&str> = s.trim().split('.').collect();
    if parts.len() != 3 {
        bail!("version must be M.m.p (got '{s}')");
    }
    let major: u32 = parts[0].parse().context("bad major version")?;
    let minor: u32 = parts[1].parse().context("bad minor version")?;
    let patch: u32 = parts[2].parse().context("bad patch version")?;
    if major > 255 || minor > 255 || patch > 255 {
        bail!("version components must be 0..=255");
    }
    Ok((major, minor, patch))
}

fn parse_hex_32(s: &str) -> Result<[u8; 32]> {
    let trimmed = s.trim().trim_start_matches("0x").trim_start_matches("0X");
    if trimmed.len() != 64 {
        bail!("expected 64 hex chars for 32-byte key, got {}", trimmed.len());
    }
    let mut out = [0u8; 32];
    for i in 0..32 {
        out[i] = u8::from_str_radix(&trimmed[i * 2..i * 2 + 2], 16)
            .with_context(|| format!("invalid hex at byte {i}"))?;
    }
    Ok(out)
}

fn load_seed(dev_key: bool, key_file: Option<&PathBuf>) -> Result<[u8; 32]> {
    if dev_key {
        return Ok(DEV_SIGN_SEED);
    }
    let Some(path) = key_file else {
        bail!("specify either --dev-key (bench test only) or --key-file <path>");
    };
    let raw = fs::read(path).with_context(|| format!("reading key file {}", path.display()))?;
    if raw.len() == 32 {
        return Ok(raw.try_into().unwrap());
    }
    let text = String::from_utf8(raw).context("key file must be 32 raw bytes or 64 hex chars")?;
    parse_hex_32(&text)
}

fn reconnect_wait(expected_mode: Option<BootMode>, timeout: Duration) -> Result<(Bridge, BootInfo)> {
    let deadline = Instant::now() + timeout;
    thread::sleep(Duration::from_millis(250));
    let mut last_err = anyhow!("timed out waiting for USB re-enumeration");
    while Instant::now() < deadline {
        match Bridge::open() {
            Ok(mut bridge) => match bridge.boot_info() {
                Ok(info) => {
                    if expected_mode.is_none_or(|m| info.mode == m) {
                        return Ok((bridge, info));
                    }
                    last_err = anyhow!(
                        "reconnected in mode {:?}, expected {:?}",
                        info.mode,
                        expected_mode
                    );
                }
                Err(e) => last_err = e,
            },
            Err(e) => last_err = e,
        }
        thread::sleep(Duration::from_millis(120));
    }
    Err(last_err)
}

pub fn run(offline: bool, cmd: &Command) -> Result<Value> {
    match cmd {
        Command::Pack {
            input,
            output,
            version,
            seq,
            target,
            dev_key,
            key_file,
        } => {
            let (major, minor, patch) = parse_version(version)?;
            let seed = load_seed(*dev_key, key_file.as_ref())?;
            let payload =
                fs::read(input).with_context(|| format!("reading {}", input.display()))?;
            let packed = pack_image_for_target(
                &payload,
                target.id(),
                major,
                minor,
                patch,
                *seq,
                &seed,
            )
            .map_err(|e| anyhow!(e))?;
            let pubkey = usb_i2c::ed25519::public_key(&seed);
            let hdr = verify_image(&packed, &pubkey).map_err(|e| anyhow!(e))?;
            fs::write(output, &packed)
                .with_context(|| format!("writing {}", output.display()))?;
            Ok(json!({
                "output": output,
                "total_bytes": packed.len(),
                "header": header_json(&hdr),
            }))
        }

        Command::Verify { image, pubkey } => {
            let key = match pubkey {
                Some(h) => parse_hex_32(h)?,
                None => DEV_SIGN_PUBKEY,
            };
            let bytes =
                fs::read(image).with_context(|| format!("reading {}", image.display()))?;
            let hdr = verify_image(&bytes, &key).map_err(|e| anyhow!(e))?;
            Ok(json!({
                "verified": true,
                "image": image,
                "header": header_json(&hdr),
            }))
        }

        Command::Info => {
            if offline {
                let model = OfflineBootModel::new();
                return Ok(info_json(&model.info()));
            }
            let mut bridge = Bridge::open()?;
            Ok(info_json(&bridge.boot_info()?))
        }

        Command::Confirm => {
            if offline {
                let mut model = OfflineBootModel::new();
                model.confirm()?;
                return Ok(info_json(&model.info()));
            }
            let mut bridge = Bridge::open()?;
            bridge.boot_confirm()?;
            Ok(info_json(&bridge.boot_info()?))
        }

        Command::Reboot { to, no_wait } => {
            let to_bl = matches!(to, RebootTarget::Bootloader);
            if offline {
                let mut model = OfflineBootModel::new();
                model.reboot(to_bl)?;
                return Ok(info_json(&model.info()));
            }
            let mut bridge = Bridge::open()?;
            bridge.boot_reboot(to_bl)?;
            drop(bridge);
            if *no_wait {
                return Ok(json!({"reboot_requested": true, "to_bootloader": to_bl}));
            }
            let expected = to_bl.then_some(BootMode::Bootloader);
            let (_b, info) = reconnect_wait(expected, Duration::from_secs(6))?;
            Ok(info_json(&info))
        }

        Command::Flash {
            image,
            confirm,
            no_reboot,
        } => {
            let bytes =
                fs::read(image).with_context(|| format!("reading {}", image.display()))?;
            let hdr = verify_image(&bytes, &DEV_SIGN_PUBKEY).map_err(|e| anyhow!(e))?;
            let header_arr: [u8; UBT_FW_HDR_SIZE] = bytes[..UBT_FW_HDR_SIZE].try_into().unwrap();
            let payload = &bytes[UBT_FW_HDR_SIZE..];

            if offline {
                let mut model = OfflineBootModel::new();
                model.begin(&header_arr)?;
                for (idx, chunk) in payload.chunks(UBT_MAX_CHUNK).enumerate() {
                    let off = (UBT_FW_HDR_SIZE + idx * UBT_MAX_CHUNK) as u32;
                    model.chunk(off, chunk)?;
                }
                let sha = model.finish()?;
                model.commit()?;
                if !*no_reboot {
                    model.reboot(false)?;
                    if *confirm {
                        model.confirm()?;
                    }
                }
                return Ok(json!({
                    "verified_header": header_json(&hdr),
                    "device_sha256_hex": sha.iter().map(|b| format!("{b:02x}")).collect::<String>(),
                    "info": info_json(&model.info()),
                }));
            }

            let mut bridge = Bridge::open()?;
            let initial = bridge.boot_info()?;
            if initial.mode != BootMode::Bootloader {
                bridge.boot_reboot(true)?;
                drop(bridge);
                let (b, _) = reconnect_wait(Some(BootMode::Bootloader), Duration::from_secs(6))?;
                bridge = b;
            }

            bridge.boot_begin(&header_arr)?;
            for (idx, chunk) in payload.chunks(UBT_MAX_CHUNK).enumerate() {
                let off = (UBT_FW_HDR_SIZE + idx * UBT_MAX_CHUNK) as u32;
                bridge.boot_chunk(off, chunk)?;
            }
            let dev_sha = bridge.boot_finish()?;
            let dev_sha_hex: String = dev_sha.iter().map(|b| format!("{b:02x}")).collect();
            if dev_sha_hex != hdr.payload_sha256_hex {
                bail!("device sha256 mismatch: {dev_sha_hex} != {}", hdr.payload_sha256_hex);
            }
            bridge.boot_commit()?;

            let final_info = if *no_reboot {
                bridge.boot_info()?
            } else {
                bridge.boot_reboot(false)?;
                drop(bridge);
                let (mut b, mut info) = reconnect_wait(None, Duration::from_secs(8))?;
                if *confirm && info.mode == BootMode::SlotApp {
                    b.boot_confirm()?;
                    info = b.boot_info()?;
                }
                info
            };

            Ok(json!({
                "verified_header": header_json(&hdr),
                "device_sha256_hex": dev_sha_hex,
                "info": info_json(&final_info),
            }))
        }
    }
}
