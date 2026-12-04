use anyhow::anyhow;

use super::*;
use crate::control::ControlStatus;
use crate::i2c_int;
use crate::proto::{Reply, Status};

impl Bridge {
    pub fn i2c_int_caps(&mut self) -> anyhow::Result<Option<i2c_int::I2cIntCaps>> {
        self.session.i2c_int_caps()
    }

    pub fn i2c_int_config(
        &mut self,
        cfg: &i2c_int::I2cIntConfig,
    ) -> anyhow::Result<i2c_int::I2cIntStatus> {
        self.session.i2c_int_config(cfg)
    }

    pub fn i2c_int_status(&mut self) -> anyhow::Result<i2c_int::I2cIntStatus> {
        self.session.i2c_int_status()
    }

    pub fn i2c_int_read(&mut self, max_bytes: u16) -> anyhow::Result<i2c_int::I2cIntReadResult> {
        self.session.i2c_int_read(max_bytes)
    }

    pub fn i2c_int_clear(&mut self) -> anyhow::Result<()> {
        self.session.i2c_int_clear()
    }
}

fn map_status(status: Status) -> Result<ControlStatus, String> {
    let raw = match status {
        Status::Ok => 0,
        Status::Nack => 1,
        Status::Timeout => 2,
        Status::BadRequest => 3,
        Status::I2cError => 4,
        Status::Unknown(v) => v,
    };
    ControlStatus::try_from(raw)
}

impl<T: Transport> Session<T> {
    fn i2c_int_ok(&mut self, cmd: u8, reply: Reply) -> anyhow::Result<Reply> {
        let status = map_status(reply.status).map_err(|e| self.fail(cmd, anyhow!(e)))?;
        if status == ControlStatus::Ok {
            return Ok(reply);
        }
        if !reply.data.is_empty() || (status.rejected_before_execution() && reply.hpm_stat != 0) {
            return Err(self.fail(cmd, anyhow!("非法的 I2C INT 错误回复数据或 hpm_stat")));
        }
        Err(ControlReplyError {
            status,
            hpm_stat: reply.hpm_stat,
        }
        .into())
    }

    pub(super) fn i2c_int_caps(&mut self) -> anyhow::Result<Option<i2c_int::I2cIntCaps>> {
        let seq = self.next_seq();
        let (frame, max) = i2c_int::encode_caps(seq);
        let reply = self.transact(i2c_int::CMD_I2C_INT_CAPS, frame, max)?;
        let status = map_status(reply.status)
            .map_err(|e| self.fail(i2c_int::CMD_I2C_INT_CAPS, anyhow!(e)))?;
        if matches!(status, ControlStatus::BadRequest | ControlStatus::Unsupported)
            && reply.hpm_stat == 0
            && reply.data.is_empty()
        {
            return Ok(None);
        }
        if status != ControlStatus::Ok {
            return Err(ControlReplyError {
                status,
                hpm_stat: reply.hpm_stat,
            }
            .into());
        }
        i2c_int::decode_caps(&reply)
            .map(Some)
            .map_err(|e| self.fail(i2c_int::CMD_I2C_INT_CAPS, anyhow!(e)))
    }

    pub(super) fn i2c_int_config(
        &mut self,
        cfg: &i2c_int::I2cIntConfig,
    ) -> anyhow::Result<i2c_int::I2cIntStatus> {
        let seq = self.next_seq();
        let (frame, max) = i2c_int::encode_config(seq, cfg).map_err(anyhow::Error::msg)?;
        let reply =
            self.transact_timeout(i2c_int::CMD_I2C_INT_CONFIG, frame, max, Duration::from_secs(3))?;
        let reply = self.i2c_int_ok(i2c_int::CMD_I2C_INT_CONFIG, reply)?;
        i2c_int::decode_status(&reply)
            .map_err(|e| self.fail(i2c_int::CMD_I2C_INT_CONFIG, anyhow!(e)))
    }

    pub(super) fn i2c_int_status(&mut self) -> anyhow::Result<i2c_int::I2cIntStatus> {
        let seq = self.next_seq();
        let (frame, max) = i2c_int::encode_status(seq);
        let reply = self.transact(i2c_int::CMD_I2C_INT_STATUS, frame, max)?;
        let reply = self.i2c_int_ok(i2c_int::CMD_I2C_INT_STATUS, reply)?;
        i2c_int::decode_status(&reply)
            .map_err(|e| self.fail(i2c_int::CMD_I2C_INT_STATUS, anyhow!(e)))
    }

    pub(super) fn i2c_int_read(
        &mut self,
        max_bytes: u16,
    ) -> anyhow::Result<i2c_int::I2cIntReadResult> {
        let seq = self.next_seq();
        let (frame, max) = i2c_int::encode_read(seq, max_bytes).map_err(anyhow::Error::msg)?;
        let reply = self.transact(i2c_int::CMD_I2C_INT_READ, frame, max)?;
        let reply = self.i2c_int_ok(i2c_int::CMD_I2C_INT_READ, reply)?;
        i2c_int::decode_read(&reply, max_bytes)
            .map_err(|e| self.fail(i2c_int::CMD_I2C_INT_READ, anyhow!(e)))
    }

    pub(super) fn i2c_int_clear(&mut self) -> anyhow::Result<()> {
        let seq = self.next_seq();
        let (frame, max) = i2c_int::encode_clear(seq);
        let reply = self.transact(i2c_int::CMD_I2C_INT_CLEAR, frame, max)?;
        let reply = self.i2c_int_ok(i2c_int::CMD_I2C_INT_CLEAR, reply)?;
        if !reply.data.is_empty() || reply.hpm_stat != 0 {
            return Err(self.fail(
                i2c_int::CMD_I2C_INT_CLEAR,
                anyhow!("I2C_INT_CLEAR 回复非空"),
            ));
        }
        Ok(())
    }
}
