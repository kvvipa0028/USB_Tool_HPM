use std::time::Duration;

use anyhow::anyhow;

use super::*;
use crate::boot::{
    decode_info, encode_chunk, encode_simple, BootDetail, BootInfo, BootReplyError, BootStatus,
    CMD_BOOT_BEGIN, CMD_BOOT_CHUNK, CMD_BOOT_COMMIT, CMD_BOOT_CONFIRM, CMD_BOOT_FINISH,
    CMD_BOOT_INFO, CMD_BOOT_REBOOT, UBT_FW_HDR_SIZE, UBT_INFO_LEN,
};
use crate::proto::Reply;

const BOOT_FAST_TIMEOUT: Duration = Duration::from_secs(2);
const BOOT_FLASH_TIMEOUT: Duration = Duration::from_secs(15);

impl Bridge {
    pub fn boot_info(&mut self) -> anyhow::Result<BootInfo> {
        self.session.boot_info()
    }

    pub fn boot_begin(&mut self, header: &[u8; UBT_FW_HDR_SIZE]) -> anyhow::Result<()> {
        self.session.boot_begin(header)
    }

    pub fn boot_chunk(&mut self, offset: u32, payload: &[u8]) -> anyhow::Result<()> {
        self.session.boot_chunk(offset, payload)
    }

    pub fn boot_finish(&mut self) -> anyhow::Result<[u8; 32]> {
        self.session.boot_finish()
    }

    pub fn boot_commit(&mut self) -> anyhow::Result<()> {
        self.session.boot_commit()
    }

    pub fn boot_confirm(&mut self) -> anyhow::Result<()> {
        self.session.boot_confirm()
    }

    pub fn boot_reboot(&mut self, to_bootloader: bool) -> anyhow::Result<()> {
        self.session.boot_reboot(to_bootloader)
    }
}

impl<T: Transport> Session<T> {
    fn boot_transact(
        &mut self,
        cmd: u8,
        wdata: &[u8],
        rlen: usize,
        timeout: Duration,
    ) -> anyhow::Result<Reply> {
        let seq = self.next_seq();
        let req = encode_simple(cmd, seq, wdata, rlen);
        self.transact_timeout(cmd, req, HDR + rlen, timeout)
    }

    pub(crate) fn boot_info(&mut self) -> anyhow::Result<BootInfo> {
        let reply = self.boot_transact(CMD_BOOT_INFO, &[], UBT_INFO_LEN, BOOT_FAST_TIMEOUT)?;
        check_boot_reply(CMD_BOOT_INFO, &reply, UBT_INFO_LEN)
            .map_err(|e| self.fail(CMD_BOOT_INFO, anyhow!(e)))?;
        decode_info(&reply.data).map_err(|e| self.fail(CMD_BOOT_INFO, anyhow!(e)))
    }

    pub(crate) fn boot_begin(&mut self, header: &[u8; UBT_FW_HDR_SIZE]) -> anyhow::Result<()> {
        let reply = self.boot_transact(CMD_BOOT_BEGIN, header, 0, BOOT_FLASH_TIMEOUT)?;
        check_boot_reply(CMD_BOOT_BEGIN, &reply, 0)?;
        Ok(())
    }

    pub(crate) fn boot_chunk(&mut self, offset: u32, payload: &[u8]) -> anyhow::Result<()> {
        let seq = self.next_seq();
        let req = encode_chunk(seq, offset, payload).map_err(|e| anyhow!(e))?;
        let reply = self.transact_timeout(CMD_BOOT_CHUNK, req, HDR, BOOT_FLASH_TIMEOUT)?;
        check_boot_reply(CMD_BOOT_CHUNK, &reply, 0)?;
        Ok(())
    }

    pub(crate) fn boot_finish(&mut self) -> anyhow::Result<[u8; 32]> {
        let reply = self.boot_transact(CMD_BOOT_FINISH, &[], 32, BOOT_FLASH_TIMEOUT)?;
        check_boot_reply(CMD_BOOT_FINISH, &reply, 32)?;
        reply
            .data
            .as_slice()
            .try_into()
            .map_err(|_| anyhow!("expected 32-byte digest from BOOT_FINISH"))
    }

    pub(crate) fn boot_commit(&mut self) -> anyhow::Result<()> {
        let reply = self.boot_transact(CMD_BOOT_COMMIT, &[], 0, BOOT_FLASH_TIMEOUT)?;
        check_boot_reply(CMD_BOOT_COMMIT, &reply, 0)?;
        Ok(())
    }

    pub(crate) fn boot_confirm(&mut self) -> anyhow::Result<()> {
        let reply = self.boot_transact(CMD_BOOT_CONFIRM, &[], 0, BOOT_FAST_TIMEOUT)?;
        check_boot_reply(CMD_BOOT_CONFIRM, &reply, 0)?;
        Ok(())
    }

    pub(crate) fn boot_reboot(&mut self, to_bootloader: bool) -> anyhow::Result<()> {
        let flag = [u8::from(to_bootloader)];
        let reply = self.boot_transact(CMD_BOOT_REBOOT, &flag, 0, BOOT_FAST_TIMEOUT)?;
        check_boot_reply(CMD_BOOT_REBOOT, &reply, 0)?;
        Ok(())
    }
}

fn check_boot_reply(cmd: u8, reply: &Reply, expected_len: usize) -> anyhow::Result<()> {
    let raw_status = match reply.status {
        Status::Ok => 0,
        Status::Nack => 1,
        Status::Timeout => 2,
        Status::BadRequest => 3,
        Status::I2cError => 4,
        Status::Unknown(x) => x,
    };
    if raw_status != 0 {
        if !reply.data.is_empty() {
            return Err(anyhow!("non-ok boot reply 0x{cmd:02x} included data bytes"));
        }
        return Err(BootReplyError {
            status: BootStatus::from_wire(raw_status),
            detail: BootDetail::from_u32(reply.hpm_stat),
            raw_detail: reply.hpm_stat,
        }
        .into());
    }
    if reply.data.len() != expected_len {
        return Err(anyhow!(
            "boot cmd 0x{cmd:02x} expected {expected_len} bytes, got {}",
            reply.data.len()
        ));
    }
    Ok(())
}
