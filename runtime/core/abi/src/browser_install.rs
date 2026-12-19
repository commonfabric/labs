//! Verifies standalone browser install requests and assigns instance-local handles.

use commonfabric_core_ir::plan::PlanHash;
use commonfabric_core_verify::{InstalledPlan, PlanRejection};

use crate::{
    Core, Error, MAX_INSTALLED_BYTES, MAX_PLANS, Result, reply,
    wire::{Reader, Writer},
};

impl Core {
    /// Verifies a standalone executable and assigns an instance-local handle.
    pub fn install(&mut self, bytes: &[u8]) -> Vec<u8> {
        reply(self.install_browser_plan(bytes))
    }

    fn install_browser_plan(&mut self, bytes: &[u8]) -> Result<Writer> {
        let mut input = Reader::new(bytes)?;
        let digest = PlanHash(input.fixed()?);
        let executable = input.rest();
        let previous = self.handles.get(&digest).copied();
        let total = self.installed_bytes + executable.len();
        if previous.is_none() && (self.handles.len() >= MAX_PLANS || total > MAX_INSTALLED_BYTES) {
            return Err(Error::Limit);
        }
        // A delivery verifies its own plan graph with the session's imports.
        // A standalone install verifies one executable without imports.
        let plan = InstalledPlan::install(executable, digest).map_err(|error| match error {
            PlanRejection::SizeLimit => Error::Limit,
            PlanRejection::HashMismatch => Error::Digest,
            _ => Error::Plan,
        })?;
        if plan.verified().executable().header.language_version != 1 {
            return Err(Error::Plan);
        }

        let handle = if let Some(handle) = previous {
            handle
        } else {
            let handle = self.last_handle.checked_add(1).ok_or(Error::Limit)?;
            self.handles.insert(digest, handle);
            self.installed_bytes = total;
            self.last_handle = handle;
            handle
        };
        Ok(Writer::installed(handle, digest.0))
    }
}
