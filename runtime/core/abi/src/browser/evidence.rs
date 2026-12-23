//! The executable's access policy uses the kernel evidence codec.
use super::{Reader, Result, Writer};
use commonfabric_core_exec::cfc::Access;
pub(super) use commonfabric_core_protocol::payload::evidence::*;

pub(super) struct Policy(pub Access);
impl Binary for Policy {
    fn read(input: &mut Reader) -> Result<Self> {
        Ok(Self(Access {
            facts: Binary::read(input)?,
            display: Binary::read(input)?,
            required: Binary::read(input)?,
            display_caveats: Binary::read(input)?,
        }))
    }
    fn write(&self, out: &mut Writer) -> Result<()> {
        self.0.facts.write(out)?;
        self.0.display.write(out)?;
        self.0.required.write(out)?;
        self.0.display_caveats.write(out)
    }
}
