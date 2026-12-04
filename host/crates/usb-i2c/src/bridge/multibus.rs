use super::control::control_status;
use super::*;
use crate::control::ControlStatus;
use crate::multibus::{Request, Response};

impl Bridge {
    pub fn multibus(&mut self, request: &Request) -> anyhow::Result<Response> {
        self.session.multibus(request)
    }
}
impl<T: Transport> Session<T> {
    pub(super) fn multibus(&mut self, request: &Request) -> anyhow::Result<Response> {
        let seq = self.next_seq();
        let (cmd, frame, len) = request.encode(seq).map_err(anyhow::Error::msg)?;
        let reply = self.control_reply(cmd, frame, len, TIMEOUT)?;
        let status = control_status(&reply).map_err(|e| self.fail(cmd, anyhow!(e)))?;
        if status != ControlStatus::Ok
            && !(matches!(request, Request::Capabilities)
                && matches!(
                    status,
                    ControlStatus::BadRequest | ControlStatus::Unsupported
                ))
        {
            return Err(ControlReplyError {
                status,
                hpm_stat: reply.hpm_stat,
            }
            .into());
        }
        request
            .decode(&reply)
            .map_err(|e| self.fail(cmd, anyhow!(e)))
    }
}
