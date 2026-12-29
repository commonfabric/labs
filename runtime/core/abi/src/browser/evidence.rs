//! The executable's access policy uses the kernel evidence codec.
use super::{Reader, Result, Writer};
use commonfabric_core_exec::cfc::Access;
use commonfabric_core_kernel::Atom;
pub(super) use commonfabric_core_protocol::payload::evidence::*;

pub(super) struct Policy(pub Access);
impl Binary for Policy {
    fn read(input: &mut Reader) -> Result<Self> {
        Ok(Self(Access {
            facts: Binary::read(input)?,
            display: Binary::read(input)?,
            required: Binary::read(input)?,
            ..Default::default()
        }))
    }
    /// A browser holds only rows that the session may read, so it needs no limit.
    /// It reads them as the session's person and as the one of a grant.
    fn write(&self, out: &mut Writer) -> Result<()> {
        // Space membership is evidence for the server's release check alone.
        let granted = self
            .0
            .granted
            .iter()
            .flat_map(|granted| &granted.facts)
            .filter(|fact| matches!(fact, Atom::User(_) | Atom::DisplayableToUser(_)));
        for facts in [&self.0.facts, &self.0.display] {
            let facts: Vec<_> = facts.iter().chain(granted.clone()).cloned().collect();
            facts.write(out)?;
        }
        self.0.required.write(out)
    }
}
