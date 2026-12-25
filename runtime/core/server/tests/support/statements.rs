//! Reads what sessions stated with their events from the log of a space whose
//! server has stopped.

use commonfabric_core_store::{
    binding::Store,
    labels::LabelStore,
    log::{LoggedProvenance, read_batch},
};
use std::path::Path;

/// The space at `path`, its label classes, and the statements in its log.
pub fn logged(path: &Path) -> (Store, LabelStore, Vec<LoggedProvenance>) {
    let store = Store::open(path).unwrap();
    let labels = LabelStore::open(&store).unwrap();
    let stated = store.read(|snapshot| {
        let head = snapshot.image_positions()?;
        let mut stated = Vec::new();
        for number in 1..=head.batch {
            let batch = read_batch(snapshot, head.generation, number)?.unwrap();
            let events = batch.events.into_iter();
            stated.extend(events.filter_map(|event| event.provenance).map(|p| *p));
        }
        Ok(stated)
    });
    let stated = stated.unwrap();
    (store, labels, stated)
}
