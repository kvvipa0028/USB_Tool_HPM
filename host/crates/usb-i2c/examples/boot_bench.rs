//! Real HPM6300EVK firmware rejection & interrupted-upload bench test.

use std::env;
use std::fs;

use anyhow::{bail, ensure, Result};
use usb_i2c::boot::{BootDetail, BootReplyError, BootStatus, UBT_FW_HDR_SIZE, UBT_MAX_CHUNK};
use usb_i2c::bridge::Bridge;

fn main() -> Result<()> {
    let args: Vec<String> = env::args().collect();
    ensure!(
        args.len() == 4,
        "usage: boot_bench <v0.7.0.ubtfw> <bad_sig.ubtfw> <tampered.ubtfw>"
    );
    let good = fs::read(&args[1])?;
    let bad_sig = fs::read(&args[2])?;
    let tampered = fs::read(&args[3])?;

    let mut bridge = Bridge::open()?;
    let ping = bridge.ping_line()?;
    println!("1. initial ping = {ping}");
    ensure!(ping.contains("usb_i2c_boot 0.1"), "expected bootloader ping");

    // Firmware-side Ed25519 signature rejection
    let bad_hdr: [u8; UBT_FW_HDR_SIZE] = bad_sig[..UBT_FW_HDR_SIZE].try_into().unwrap();
    match bridge.boot_begin(&bad_hdr) {
        Err(e) => {
            let be = e
                .downcast_ref::<BootReplyError>()
                .expect("expected BootReplyError");
            println!("2. bad_sig rejected by MCU firmware: {be}");
            ensure!(be.status == BootStatus::BadRequest && be.detail == BootDetail::BadSig);
        }
        Ok(()) => bail!("firmware unexpectedly accepted bad_sig!"),
    }

    // Firmware-side SHA-256 payload tamper rejection
    let tam_hdr: [u8; UBT_FW_HDR_SIZE] = tampered[..UBT_FW_HDR_SIZE].try_into().unwrap();
    bridge.boot_begin(&tam_hdr)?;
    for (idx, chunk) in tampered[UBT_FW_HDR_SIZE..].chunks(UBT_MAX_CHUNK).enumerate() {
        bridge.boot_chunk((UBT_FW_HDR_SIZE + idx * UBT_MAX_CHUNK) as u32, chunk)?;
    }
    match bridge.boot_finish() {
        Err(e) => {
            let be = e
                .downcast_ref::<BootReplyError>()
                .expect("expected BootReplyError");
            println!("3. tampered payload rejected by MCU firmware: {be}");
            ensure!(be.status == BootStatus::BadRequest && be.detail == BootDetail::BadHash);
        }
        Ok(_) => bail!("firmware unexpectedly accepted tampered payload!"),
    }

    // Interrupted upload recovery: BEGIN + 1 chunk, drop session, reconnect, check clean recovery
    let good_hdr: [u8; UBT_FW_HDR_SIZE] = good[..UBT_FW_HDR_SIZE].try_into().unwrap();
    bridge.boot_begin(&good_hdr)?;
    bridge.boot_chunk(
        UBT_FW_HDR_SIZE as u32,
        &good[UBT_FW_HDR_SIZE..UBT_FW_HDR_SIZE + 4096],
    )?;
    drop(bridge);

    let mut bridge2 = Bridge::open()?;
    let info = bridge2.boot_info()?;
    println!(
        "4. after interrupted upload: upload_active={} staging_size={}",
        info.upload_active, info.staging_size
    );
    ensure!(info.upload_active && info.staging_size == (UBT_FW_HDR_SIZE + 4096) as u32);
    // Re-BEGIN resets cleanly without needing power cycle
    bridge2.boot_begin(&good_hdr)?;
    let info2 = bridge2.boot_info()?;
    ensure!(info2.upload_active && info2.staging_size == UBT_FW_HDR_SIZE as u32);
    println!("5. clean re-BEGIN after interrupted upload OK");
    Ok(())
}
