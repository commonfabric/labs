//! Maintained views subscribe to the mark even on the direct read path.

use commonfabric_core_ir::{
    identity::Id,
    plan::{FieldUse, ViewInput},
};
use commonfabric_core_store::{
    binding::{self, Snapshot, Store},
    instances::{Column, Link, Mark},
};

use crate::{
    Datum,
    availability::Outcome,
    demand::{Cached, Key, Views},
    eval::invalidation::Change,
};

use super::{Columns, Origin};

/// A direct column issues no redirect lookup, including on an empty window.
pub enum Planned {
    Direct(Origin),
    Sparse(Column, Origin),
}

impl Planned {
    /// Resolves the mark once when binding the plan to a snapshot.
    pub fn new(snapshot: &Snapshot<'_>, column: Column, origin: Origin) -> binding::Result<Self> {
        Ok(if snapshot.marked(column)? {
            Self::Sparse(column, origin)
        } else {
            Self::Direct(origin)
        })
    }

    /// Reads redirected and ordinary rows in separate batches. A redirected
    /// value does not require access to the original field's value.
    pub fn read<C: Columns>(
        &self,
        snapshot: &Snapshot<'_>,
        columns: &mut C,
        rows: &[Id],
        redirects: impl FnOnce(&mut C, &[&Link]) -> Outcome<Vec<Datum>>,
    ) -> binding::Result<Outcome<Vec<Datum>>> {
        let (column, origin) = match self {
            Self::Direct(origin) => return Ok(origin.read(columns, rows)),
            Self::Sparse(column, origin) => (*column, *origin),
        };
        let links = snapshot.overrides(column, rows)?;
        let mut plain = Vec::new();
        let mut redirected = Vec::new();
        for row in rows {
            if let Some(link) = links.get(row) {
                redirected.push(link);
            } else {
                plain.push(*row);
            }
        }
        let mut base = if plain.is_empty() {
            vec![]
        } else {
            match origin.read(columns, &plain) {
                Ok(values) => values,
                Err(reason) => return Ok(Err(reason)),
            }
        }
        .into_iter();
        let mut other = if redirected.is_empty() {
            vec![]
        } else {
            match redirects(columns, &redirected) {
                Ok(values) => values,
                Err(reason) => return Ok(Err(reason)),
            }
        }
        .into_iter();
        if base.len() != plain.len() || other.len() != redirected.len() {
            return Err(binding::Error::Format("Invalid projection length"));
        }
        Ok(Ok(rows
            .iter()
            .map(|id| {
                if links.contains_key(id) {
                    other.next().unwrap()
                } else {
                    base.next().unwrap()
                }
            })
            .collect()))
    }
}

/// Commits a redirect before notifying the space's active views. Ordinary
/// edits invalidate row data, while mark transitions also change the plan.
pub fn redirect<T>(
    store: &mut Store,
    column: Column,
    row: Id,
    link: Option<&Link>,
    views: &mut Views<T>,
    mut refresh: impl FnMut(&Key, &Cached<T>, Mark) -> Cached<T>,
) -> binding::Result<usize> {
    let mark = store.write(|writer| writer.redirect(column, row, link))?;
    let relation = column.relation.relation;
    let input = ViewInput::Override {
        field: FieldUse {
            relation,
            field: column.field,
        },
    };
    let data = ViewInput::Relation { relation };
    let mut changes = vec![Change::Input(&data)];
    if mark != Mark::Unchanged {
        changes.push(Change::Input(&input));
    }
    Ok(views.commit(&changes, |key, cached| refresh(key, cached, mark)))
}

impl super::Window<'_, '_> {
    /// Resolves a redirected batch against one provider's current grants.
    pub fn redirected(
        &mut self,
        links: &[&Link],
        instance: Id,
        classes: &std::collections::BTreeMap<u32, commonfabric_core_kernel::TimedLabel>,
    ) -> Outcome<Vec<Datum>> {
        links
            .iter()
            .map(|link| {
                crate::instances::field_reference(link, instance, classes, None, self.access.labels)
                    .and_then(|reference| self.follow(&reference))
                    .map_err(|fault| self.access.unavailable(fault))
            })
            .collect()
    }
}
