//! The executable's access policy uses the kernel evidence codec.
use super::{Reader, Result, Writer};
use commonfabric_core_exec::cfc::Stored;
pub(super) use commonfabric_core_protocol::payload::evidence::*;

pub(super) struct Policy(pub Stored);
impl Binary for Policy {
    fn read(input: &mut Reader) -> Result<Self> {
        Ok(Self(Stored {
            facts: Binary::read(input)?,
            display: Binary::read(input)?,
            required: Binary::read(input)?,
        }))
    }
    fn write(&self, out: &mut Writer) -> Result<()> {
        self.0.facts.write(out)?;
        self.0.display.write(out)?;
        self.0.required.write(out)
    }
}
