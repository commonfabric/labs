//! Checks the live peer and reads its file in one directory writer turn.

use commonfabric_core_ir::plan::PlanHash;

use super::{
    Peer,
    create::{Shared, Turn},
};

impl Shared {
    pub(crate) fn plan_file(
        &self,
        mut turn: Turn,
        peer: &Peer,
        hash: PlanHash,
        specifier: &str,
    ) -> Option<Vec<u8>> {
        turn.slot.wake(self, turn.id).ok()?;
        let live = turn.slot.live.as_ref()?;
        let saved = live.source_revision(peer, hash).ok()??;
        let record = live
            .core
            .saved_source(saved.plan_hash, saved.bundle_id?)
            .ok()??;
        if let Some(mut files) = record.files {
            return files.modules.remove(specifier);
        }
        crate::source::decode_bundle(&record)
            .ok()?
            .modules
            .remove(specifier)
            .and_then(|text| commonfabric_core_ir::bundle::source_bytes(specifier, &text).ok())
    }
}
