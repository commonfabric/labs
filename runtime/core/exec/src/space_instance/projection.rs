//! Private projections of the reserved space interface. The writer publishes
//! the complete replacement in its existing transaction, so a snapshot sees
//! a single version of every projected row.

use commonfabric_core_ir::{identity::Id, plan::RelationId};
use commonfabric_core_store::{
    binding::{Result, Snapshot, Store, Writer},
    kept::{Definition, Element},
    schema::{RelationKey, Value},
};
use std::collections::BTreeMap;

pub(super) const SAVES: u32 = 1;
pub(super) const BRANCHES: u32 = 2;
pub(super) const INVITATIONS: u32 = 3;
pub(super) const BINDINGS: u32 = 4;
pub(super) const REDEMPTIONS: u32 = 5;
pub(super) const INSTALLERS: u32 = 6;
// 7 to 10 are in `following/cutover.rs` and 11 in `recompile.rs`.

/// The lineages whose plans no runtime update may loosen, by an owner's
/// statement (LIFE-91). A server that does not know this projection can still
/// open the space, which it cannot with an unknown administration record.
pub(super) const NEVER_RELAX: u32 = 12;

pub(super) fn definition(number: u32) -> Definition {
    Definition {
        key: RelationKey {
            lineage: super::SPACE_LINEAGE,
            relation: RelationId(number),
        },
        indexes: Default::default(),
    }
}

pub(super) type Rows = BTreeMap<[u8; 32], Element>;

pub(super) fn load(store: &Store, number: u32) -> Result<Rows> {
    store.read(|s| load_in(s, number))
}

pub(super) fn load_in(s: &Snapshot<'_>, number: u32) -> Result<Rows> {
    let def = definition(number);
    let mut rows = Rows::new();
    if s.kept_ready(&def)? {
        for (id, _) in s.kept_contents(&def)? {
            if let Some(row) = s.kept_get(&def, Id::from_bytes(id))? {
                rows.insert(id, row);
            }
        }
    }
    Ok(rows)
}

pub(super) fn row(id: [u8; 32], position: u64, value: Value) -> Element {
    Element {
        id: Id::from_bytes(id),
        position,
        existence: 0,
        fields: [(1, value)].into(),
        field_labels: Default::default(),
        text: Default::default(),
    }
}

pub(super) fn publish(w: &Writer<'_>, number: u32, rows: Rows) -> Result<()> {
    let def = definition(number);
    w.publish_projection(&def, &rows.into_values().collect::<Vec<_>>())
}

pub(super) fn get(store: &Store, number: u32, id: [u8; 32]) -> Result<Option<Element>> {
    store.read(|s| get_in(s, number, id))
}

pub(super) fn get_in(s: &Snapshot<'_>, number: u32, id: [u8; 32]) -> Result<Option<Element>> {
    let def = definition(number);
    if s.kept_ready(&def)? {
        s.kept_get(&def, Id::from_bytes(id))
    } else {
        Ok(None)
    }
}
