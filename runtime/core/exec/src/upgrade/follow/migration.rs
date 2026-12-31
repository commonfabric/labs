//! Applies the LIFE-7 evaluator and label checks to the directory store's
//! private tables. A migration never receives a session or issuer evidence.

use super::super::{
    function::Runner,
    labels::{Classes, project},
    *,
};
use commonfabric_core_store::binding::ReleaseMigration;

/// A release may change the physical column layout even when its types
/// still compare equal. Ask the store for those changes as well.
pub struct Migration<'a> {
    input: &'a UpgradeCheckInput<'a>,
    stage: ReleaseMigration,
    runner: Runner<'a>,
}

impl<'a> Migration<'a> {
    /// Checks a new release against bindings of instances still in the space.
    /// A restored release already passed that check with the bindings in
    /// effect when the space accepted it (FOLLOW-46).
    pub fn begin(
        store: &mut Store,
        removed: &dyn Fn(Id) -> bool,
        input: &'a UpgradeCheckInput<'a>,
        restored: bool,
    ) -> Result<Option<Self>> {
        let report = verify_upgrade(input).map_err(Error::Rejected)?;
        if !restored {
            require_bindings(store, removed, input)?;
        }
        if input.current.hash() == input.candidate.hash() {
            return Ok(None);
        }
        let mut work = BTreeMap::<RelationId, BTreeSet<RelationId>>::new();
        for change in report.changes {
            let r = match change.target {
                Target::Relation(r)
                | Target::Field(r, _)
                | Target::Index(r, _)
                | Target::Existence(r) => r,
            };
            if input.current.relations.contains_key(&r)
                && input.candidate.relations.contains_key(&r)
                && (change.row_work() != RowWork::NoRowRewrite
                    || matches!(
                        change.change,
                        Change::AddedField {
                            default: Some(_),
                            ..
                        } | Change::BuildIndexInBackground
                            | Change::RetiredForMaintenance
                    ))
            {
                work.entry(r).or_default().insert(r);
            }
        }
        for r in store.changed_release_layouts(input.candidate)? {
            work.entry(r).or_default().insert(r);
        }
        for (field, mapping) in &input.migrations {
            work.entry(field.relation)
                .or_default()
                .extend(mapping.inputs.iter().map(|i| i.relation));
        }
        if work.is_empty() {
            return Ok(None);
        }
        let runner = Runner::new(input, store)?;

        let stage = ReleaseMigration::begin(store, input.candidate, work)?;
        Ok(Some(Self {
            input,
            runner,
            stage,
        }))
    }

    /// Returns true only while the writer still holds a clean last page.
    pub fn turn(&mut self, store: &mut Store) -> Result<bool> {
        // Interleaved writes can allocate new class IDs.
        let mut classes = Classes::open(store)?;
        let mut failure = None;
        let result = self.stage.turn_with_labels(
            store,
            MigrationTurnBudget::default().max_rows,
            |dest, sources, indexes, additions| {
                let first = classes.shapes.len();
                let row = transform(
                    self.input,
                    &mut self.runner,
                    &mut classes,
                    dest,
                    sources,
                    indexes,
                )
                .map_err(|error| {
                    failure = Some(error);
                    binding::Error::Format("Release migration refused")
                })?;
                additions.extend(
                    classes
                        .shapes
                        .iter()
                        .enumerate()
                        .skip(first)
                        .map(|(id, shape)| (id as u32, shape.clone())),
                );
                Ok(row)
            },
        );
        if let Some(error) = failure {
            return Err(error);
        }
        Ok(result?)
    }

    pub fn finish(self) -> ReleaseMigration {
        self.stage
    }
}

/// RULING-PENDING(FOLLOW-28). Preserve identity and restrict each output
/// by all inputs. Defaults and transformed values carry no issuer integrity.
fn transform(
    input: &UpgradeCheckInput<'_>,
    runner: &mut Runner<'_>,
    classes: &mut Classes,
    dest: RelationId,
    mut sources: BTreeMap<RelationId, Row>,
    indexes: &[Index],
) -> Result<Row> {
    for (&id, row) in &mut sources {
        project(input.current, id, row)?;
    }
    runner.migrate(input, dest, &sources, classes, indexes)
}
