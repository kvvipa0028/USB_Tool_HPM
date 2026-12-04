use std::time::Duration;

use anyhow::anyhow;

use super::*;
use crate::io::{self, IoReplyError, IoStatus};
use crate::proto::Reply;

impl Bridge {
    pub fn gpio_caps(&mut self) -> anyhow::Result<Option<io::GpioCaps>> {
        self.session.gpio_caps()
    }

    pub fn gpio_state(&mut self) -> anyhow::Result<io::GpioState> {
        self.session.gpio_state()
    }

    pub fn gpio_config(&mut self, cfg: &io::GpioConfig) -> anyhow::Result<io::GpioState> {
        self.session.gpio_config(cfg)
    }

    pub fn gpio_reset(&mut self) -> anyhow::Result<io::GpioState> {
        self.session.gpio_reset()
    }

    pub fn uart_caps(&mut self) -> anyhow::Result<Option<io::UartCaps>> {
        self.session.uart_caps()
    }

    pub fn uart_open(&mut self, req: &io::UartOpenRequest) -> anyhow::Result<io::UartOpened> {
        self.session.uart_open(req)
    }

    pub fn uart_close(&mut self, channel: u8) -> anyhow::Result<()> {
        self.session.uart_close(channel)
    }

    pub fn uart_status(&mut self, channel: u8) -> anyhow::Result<io::UartStatus> {
        self.session.uart_status(channel)
    }

    pub fn uart_write(
        &mut self,
        channel: u8,
        data: &[u8],
        baud: u32,
    ) -> anyhow::Result<io::UartWriteResult> {
        self.session.uart_write(channel, data, baud)
    }

    pub fn uart_read(&mut self, channel: u8, max_len: u16) -> anyhow::Result<io::UartReadResult> {
        self.session.uart_read(channel, max_len)
    }

    pub fn uart_clear(&mut self, channel: u8) -> anyhow::Result<()> {
        self.session.uart_clear(channel)
    }
}

impl<T: Transport> Session<T> {
    fn io_ok(&mut self, cmd: u8, reply: Reply) -> anyhow::Result<Reply> {
        match IoReplyError::from_reply(&reply).map_err(|e| self.fail(cmd, anyhow!(e)))? {
            Some(error) => {
                if !reply.data.is_empty()
                    || (error.status.rejected_before_execution() && reply.hpm_stat != 0)
                {
                    return Err(self.fail(cmd, anyhow!("非法的 IO 错误回复数据或 hpm_stat")));
                }
                Err(error.into())
            }
            None => Ok(reply),
        }
    }

    pub(super) fn gpio_caps(&mut self) -> anyhow::Result<Option<io::GpioCaps>> {
        let seq = self.next_seq();
        let (frame, max) = io::encode_gpio_caps(seq);
        let reply = self.transact(io::CMD_GPIO_CAPS, frame, max)?;
        if let Some(err) = IoReplyError::from_reply(&reply)
            .map_err(|e| self.fail(io::CMD_GPIO_CAPS, anyhow!(e)))?
        {
            if matches!(err.status, IoStatus::BadRequest | IoStatus::Unsupported)
                && err.hpm_stat == 0
                && reply.data.is_empty()
            {
                return Ok(None);
            }
            return Err(err.into());
        }
        io::decode_gpio_caps(&reply)
            .map(Some)
            .map_err(|e| self.fail(io::CMD_GPIO_CAPS, anyhow!(e)))
    }

    pub(super) fn gpio_state(&mut self) -> anyhow::Result<io::GpioState> {
        let seq = self.next_seq();
        let (frame, max) = io::encode_gpio_state(seq);
        let reply = self.transact(io::CMD_GPIO_STATE, frame, max)?;
        let reply = self.io_ok(io::CMD_GPIO_STATE, reply)?;
        io::decode_gpio_state(&reply).map_err(|e| self.fail(io::CMD_GPIO_STATE, anyhow!(e)))
    }

    pub(super) fn gpio_config(&mut self, cfg: &io::GpioConfig) -> anyhow::Result<io::GpioState> {
        let seq = self.next_seq();
        let (frame, max) =
            io::encode_gpio_config(seq, 0xFF, cfg).map_err(anyhow::Error::msg)?;
        let reply = self.transact(io::CMD_GPIO_CONFIG, frame, max)?;
        let reply = self.io_ok(io::CMD_GPIO_CONFIG, reply)?;
        io::decode_gpio_state(&reply).map_err(|e| self.fail(io::CMD_GPIO_CONFIG, anyhow!(e)))
    }

    pub(super) fn gpio_reset(&mut self) -> anyhow::Result<io::GpioState> {
        let seq = self.next_seq();
        let (frame, max) = io::encode_gpio_reset(seq);
        let reply = self.transact(io::CMD_GPIO_RESET, frame, max)?;
        let reply = self.io_ok(io::CMD_GPIO_RESET, reply)?;
        io::decode_gpio_state(&reply).map_err(|e| self.fail(io::CMD_GPIO_RESET, anyhow!(e)))
    }

    pub(super) fn uart_caps(&mut self) -> anyhow::Result<Option<io::UartCaps>> {
        let seq = self.next_seq();
        let (frame, max) = io::encode_uart_caps(seq);
        let reply = self.transact(io::CMD_UART_CAPS, frame, max)?;
        if let Some(err) = IoReplyError::from_reply(&reply)
            .map_err(|e| self.fail(io::CMD_UART_CAPS, anyhow!(e)))?
        {
            if matches!(err.status, IoStatus::BadRequest | IoStatus::Unsupported)
                && err.hpm_stat == 0
                && reply.data.is_empty()
            {
                return Ok(None);
            }
            return Err(err.into());
        }
        io::decode_uart_caps(&reply)
            .map(Some)
            .map_err(|e| self.fail(io::CMD_UART_CAPS, anyhow!(e)))
    }

    pub(super) fn uart_open(&mut self, req: &io::UartOpenRequest) -> anyhow::Result<io::UartOpened> {
        let seq = self.next_seq();
        let (frame, max) = io::encode_uart_open(seq, req).map_err(anyhow::Error::msg)?;
        let reply = self.transact(io::CMD_UART_OPEN, frame, max)?;
        let reply = self.io_ok(io::CMD_UART_OPEN, reply)?;
        io::decode_uart_opened(&reply).map_err(|e| self.fail(io::CMD_UART_OPEN, anyhow!(e)))
    }

    pub(super) fn uart_close(&mut self, channel: u8) -> anyhow::Result<()> {
        let seq = self.next_seq();
        let (frame, max) = io::encode_uart_close(seq, channel).map_err(anyhow::Error::msg)?;
        let reply = self.transact(io::CMD_UART_CLOSE, frame, max)?;
        let reply = self.io_ok(io::CMD_UART_CLOSE, reply)?;
        if !reply.data.is_empty() || reply.hpm_stat != 0 {
            return Err(self.fail(io::CMD_UART_CLOSE, anyhow!("UART_CLOSE 回复非空")));
        }
        Ok(())
    }

    pub(super) fn uart_status(&mut self, channel: u8) -> anyhow::Result<io::UartStatus> {
        let seq = self.next_seq();
        let (frame, max) = io::encode_uart_status(seq, channel).map_err(anyhow::Error::msg)?;
        let reply = self.transact(io::CMD_UART_STATUS, frame, max)?;
        let reply = self.io_ok(io::CMD_UART_STATUS, reply)?;
        io::decode_uart_status(&reply).map_err(|e| self.fail(io::CMD_UART_STATUS, anyhow!(e)))
    }

    pub(super) fn uart_write(
        &mut self,
        channel: u8,
        data: &[u8],
        baud: u32,
    ) -> anyhow::Result<io::UartWriteResult> {
        let seq = self.next_seq();
        let (frame, max) =
            io::encode_uart_write(seq, channel, data).map_err(anyhow::Error::msg)?;
        let baud = baud.max(io::UART_MIN_BAUD);
        let timeout_ms = ((data.len() as u64) * 15_000 / u64::from(baud) + 1500).max(1500);
        let reply = self.transact_timeout(
            io::CMD_UART_WRITE,
            frame,
            max,
            Duration::from_millis(timeout_ms),
        )?;
        let reply = self.io_ok(io::CMD_UART_WRITE, reply)?;
        io::decode_uart_write(&reply).map_err(|e| self.fail(io::CMD_UART_WRITE, anyhow!(e)))
    }

    pub(super) fn uart_read(
        &mut self,
        channel: u8,
        max_len: u16,
    ) -> anyhow::Result<io::UartReadResult> {
        let seq = self.next_seq();
        let (frame, max) =
            io::encode_uart_read(seq, channel, max_len).map_err(anyhow::Error::msg)?;
        let reply = self.transact(io::CMD_UART_READ, frame, max)?;
        let reply = self.io_ok(io::CMD_UART_READ, reply)?;
        io::decode_uart_read(&reply, max_len)
            .map_err(|e| self.fail(io::CMD_UART_READ, anyhow!(e)))
    }

    pub(super) fn uart_clear(&mut self, channel: u8) -> anyhow::Result<()> {
        let seq = self.next_seq();
        let (frame, max) = io::encode_uart_clear(seq, channel).map_err(anyhow::Error::msg)?;
        let reply = self.transact(io::CMD_UART_CLEAR, frame, max)?;
        let reply = self.io_ok(io::CMD_UART_CLEAR, reply)?;
        if !reply.data.is_empty() || reply.hpm_stat != 0 {
            return Err(self.fail(io::CMD_UART_CLEAR, anyhow!("UART_CLEAR 回复非空")));
        }
        Ok(())
    }
}
