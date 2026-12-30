//! Loads text metadata at the ordinary image's durable position and applies
//! accepted event predecessors before a handler reads that image.

use super::*;
use commonfabric_core_exec::{
    RowKey,
    runtime::{
        Staged,
        collaborative::{Address, durable},
    },
};
use commonfabric_core_kernel::{LabelDictionary, TimedLabel};
use commonfabric_core_store::{
    binding::{Error, Snapshot},
    labels::LabelPosition,
    sequencer::text::Field,
};
use std::{cell::RefCell, rc::Rc};

pub(crate) fn enabled(plan: &ExecutablePlan) -> bool {
    plan.relations.values().any(|r| {
        r.fields
            .values()
            .any(|f| f.storage == StorageClass::CollaborativeText)
    })
}

pub(crate) fn field(plan: &ExecutablePlan, address: &Address) -> Field {
    Field {
        relation: key(plan, address.0.relation),
        row: *address.0.id.as_bytes(),
        field: address.1.0,
    }
}

/// Whether the store of this space keeps the edits of a text. It keeps none for a
/// text of a tab or of a field with an owner of its own, nor for a text that
/// another instance supplies.
pub(crate) fn has_history(
    plan: &ExecutablePlan,
    world: &commonfabric_core_exec::World,
    source: &Address,
) -> bool {
    let column = FieldUse {
        relation: source.0.relation,
        field: source.1,
    };
    plan.relations[&column.relation].scope != Scope::PerSession
        && !plan.interface.field_scopes.contains_key(&column)
        && !world.borrowed_text.contains_key(source)
}

/// A single writer shares the accepted prefix between its principal-specific
/// projections. The sequencer owns the durable edits and their attribution.
#[derive(Clone, Default)]
pub(super) struct History(Rc<RefCell<Vec<(LineageId, Staged)>>>);

impl History {
    pub(super) fn stage(&self, plan: &ExecutablePlan, entry: Staged) {
        self.0.borrow_mut().push((plan.header.lineage, entry));
    }
}

#[derive(Default)]
pub(super) struct Batch {
    active: bool,
    history: History,
    accepted: usize,
}

impl Batch {
    pub(super) fn begin(&mut self) {
        self.active = true;
    }

    pub(super) fn decide(&mut self, applied: bool) {
        if applied {
            self.accepted = self.history.0.borrow().len();
        } else {
            self.history.0.borrow_mut().truncate(self.accepted);
        }
    }

    pub(super) fn finish(&mut self) {
        self.active = false;
        self.history.0.borrow_mut().clear();
        self.accepted = 0;
    }

    pub(super) fn project(
        &mut self,
        projection: &mut world::Projection,
        plan: &ExecutablePlan,
        labels: &LabelStore,
        snapshot: &Snapshot<'_>,
    ) -> HostResult<()> {
        if !self.active {
            return Ok(());
        }
        projection.history = self.history.clone();
        projection.restore_text(plan, labels, snapshot, true)?;
        for (lineage, entry) in self.history.0.borrow().iter().take(self.accepted) {
            if *lineage == plan.header.lineage {
                durable::replay(&mut projection.world, entry);
            }
        }
        Ok(())
    }
}

// RULING-PENDING(LABEL-95) Resolve each timed class against the row that
// supplied it. An expired or missing binding must never become public.
pub(super) fn resolve_class(
    labels: &LabelStore,
    snapshot: &Snapshot<'_>,
    timed: &mut Option<LabelStore>,
    field: Field,
    class: u32,
    dictionary: &mut LabelDictionary,
) -> binding::Result<TimedLabel> {
    let invalid = || Error::Format("Missing text label binding");
    if class == 0 {
        return Ok(dictionary.public());
    }
    if let Some(id) = labels.label(class) {
        let label = labels.dictionary().resolve(id).map_err(|_| invalid())?;
        return dictionary.intern(label.clone()).map_err(|_| invalid());
    }
    if timed.is_none() {
        *timed = Some(LabelStore::load(snapshot).map_err(|_| invalid())?);
    }
    let source = timed.as_mut().ok_or_else(invalid)?;
    let row = snapshot
        .get(field.relation, &field.row)?
        .ok_or_else(invalid)?;
    let position = match row.field_labels.get(&field.field) {
        Some(id) if *id == class => LabelPosition::Field(field.field),
        None if row.labels.declared == class => LabelPosition::RowDeclared,
        _ => return Err(invalid()),
    };
    let id = source
        .row_label(snapshot, field.relation, &row, position)
        .map_err(|_| invalid())?;
    let label = source.dictionary().resolve(&id).map_err(|_| invalid())?;
    dictionary.intern(label.clone()).map_err(|_| invalid())
}

impl world::Projection {
    /// Restores the current positions even when no holding row was rewritten. A
    /// field of one person or one session holds none: a stored one is from a
    /// time when the field was shared.
    ///
    /// Without `edits`, each text has only the number of its edits. That is
    /// enough for a view: only a handler can map an earlier position.
    pub(super) fn restore_text(
        &mut self,
        plan: &ExecutablePlan,
        labels: &LabelStore,
        snapshot: &Snapshot<'_>,
        edits: bool,
    ) -> binding::Result<()> {
        let head = snapshot.image_positions()?;
        if self.head != (head.generation, head.batch) {
            return Err(Error::Format("Text and row snapshots differ"));
        }
        let world = &mut self.world;
        world.text.clear();
        world.positions.clear();
        let mut timed = None;
        for (&id, relation) in &plan.relations {
            let fields = relation
                .fields
                .iter()
                .filter_map(|(&f, def)| {
                    (def.storage == StorageClass::CollaborativeText).then_some(f)
                })
                .collect::<Vec<_>>();
            if fields.is_empty() || relation.scope == Scope::PerSession {
                continue;
            }
            let rows = world
                .rows
                .keys()
                .filter(|key| key.relation == id)
                .cloned()
                .collect::<Vec<_>>();
            for row in rows {
                for &column in &fields {
                    if !world.rows[&row]
                        .fields
                        .get(&column)
                        .is_some_and(|v| matches!(*v.value, Value::Text(_)))
                    {
                        continue;
                    }
                    let target = field(plan, &(row.clone(), column));
                    restore_field(
                        world,
                        plan,
                        labels,
                        snapshot,
                        target,
                        &mut self.dictionary,
                        &mut timed,
                        edits,
                    )?;
                }
            }
        }
        Ok(())
    }
}

/// Restores a text with the same holder scopes and expiry bindings for a page
/// and for a handler that reads the position later.
#[allow(clippy::too_many_arguments)]
pub(crate) fn restore_field(
    world: &mut commonfabric_core_exec::World,
    plan: &ExecutablePlan,
    labels: &LabelStore,
    snapshot: &Snapshot<'_>,
    target: Field,
    dictionary: &mut LabelDictionary,
    timed: &mut Option<LabelStore>,
    edits: bool,
) -> binding::Result<()> {
    durable::restore_bound(
        world,
        snapshot,
        target,
        dictionary,
        |address| {
            if address.relation.lineage != plan.header.lineage {
                return Err(Error::Format("Unbound position holder"));
            }
            Ok((
                RowKey {
                    relation: address.relation.relation,
                    id: Id::from_bytes(address.row),
                },
                FieldId(address.field),
            ))
        },
        |(row, field)| {
            let column = FieldUse {
                relation: row.relation,
                field: *field,
            };
            !plan.interface.field_scopes.contains_key(&column)
        },
        |field, class, dict| resolve_class(labels, snapshot, timed, field, class, dict),
        edits,
    )
}
