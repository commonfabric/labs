//! Read-your-writes rows and kernel-checked staging.

use commonfabric_core_ir::{
    identity::{Cause, Id, mint},
    plan::*,
};
use commonfabric_core_kernel::{FactoredLabel, Label, TimedLabel};

use super::{Datum, Frame, Machine, RunFault, Staged, Step, Value};
use crate::plan_exec::{Change, Destination, Read, Reference, Row, RowKey, World};

impl Machine<'_, '_, '_> {
    pub(super) fn reference(value: &Datum) -> Step<&Reference> {
        match &*value.value {
            Value::Reference(reference) => Ok(reference),
            _ => Err(RunFault::InvalidValue.into()),
        }
    }

    pub(super) fn row_key(value: &Datum) -> Step<&RowKey> {
        match Self::reference(value)? {
            Reference::Row(row) => Ok(row),
            _ => Err(RunFault::InvalidValue.into()),
        }
    }

    pub(super) fn handle(value: &Datum) -> Step<Id> {
        match Self::reference(value)? {
            Reference::Handle(id) => Ok(*id),
            _ => Err(RunFault::InvalidValue.into()),
        }
    }

    pub(super) fn row(&self, key: &RowKey) -> Option<&Row> {
        match self.rows.get(key) {
            Some(row) => row.as_ref(),
            None => self.environment.world.rows.get(key),
        }
    }

    pub(super) fn use_read_label(&mut self, label: &TimedLabel) -> Step<()> {
        self.operand(label)?;
        self.branch_on()?;
        if !self
            .labels
            .can_access_id(self.environment.clearance, label)?
        {
            return Err(RunFault::ReadRefused.into());
        }
        Ok(())
    }

    /// Resolves the existence label shared by present and absent observations.
    pub(super) fn relation_existence(&mut self, relation: RelationId) -> Step<TimedLabel> {
        let world = self.environment.world;
        let declared = world
            .existence
            .get(&relation)
            .ok_or(RunFault::PolicyUnavailable)?;
        // RULING-NEEDED: LABEL-80
        let ceiling = world.existence_ceilings.get(&relation).or_else(|| {
            world
                .destinations
                .get(&Destination::Membership(relation))
                .map(|policy| &policy.ceiling)
        });
        Ok(match ceiling {
            Some(ceiling) => self.labels.join_ids(declared, ceiling)?,
            None => declared.clone(),
        })
    }

    pub(super) fn existence(&mut self, key: &RowKey, link: &Datum) -> Step<Option<Row>> {
        let relation = self.relation_existence(key.relation)?;
        let label = self.labels.join_ids(&relation, &link.label)?;
        self.use_read_label(&label)?;
        let row = self.row(key).cloned();
        let last_existence = row
            .as_ref()
            .map(|row| &row.existence)
            .or_else(|| {
                self.changes
                    .iter()
                    .rev()
                    .find_map(|entry| match &entry.change {
                        Change::Remove(row) if row == key => Some(&entry.label),
                        _ => None,
                    })
            })
            .or_else(|| self.environment.world.tombstones.get(key));
        if let Some(actual) = last_existence {
            let label = self.labels.join_ids(&label, actual)?;
            self.use_read_label(&label)?;
        }
        Ok(row)
    }

    pub(super) fn exists(&mut self, link: &Datum) -> Step<bool> {
        let key = Self::row_key(link)?;
        let relation = self.relation_existence(key.relation)?;
        let label = self.labels.join_ids(&relation, &link.label)?;
        // RULING-NEEDED: LABEL-80
        // A membership floor checks evidence at admission. The snapshot has
        // no common witness guaranteed for every present and absent answer.
        let label = self.labels.join_ids(&label, &self.labels.public())?;
        self.use_read_label(&label)?;
        Ok(self.row(key).is_some())
    }

    pub(super) fn read_field(&mut self, key: &RowKey, field: FieldId, link: &Datum) -> Step<Datum> {
        let declared = self
            .environment
            .world
            .field_labels
            .get(&(key.relation, field))
            .ok_or(RunFault::PolicyUnavailable)?
            .clone();
        self.use_read_label(&declared)?;
        let row = self.existence(key, link)?.ok_or(RunFault::MissingRow)?;
        let definition = self
            .plan
            .relations
            .get(&key.relation)
            .and_then(|relation| relation.fields.get(&field))
            .ok_or(RunFault::InvalidPlan)?;
        let mut value = row
            .fields
            .get(&field)
            .cloned()
            .unwrap_or_else(|| Datum::new(Value::Undefined, declared.clone()));
        self.use_read_label(&value.label)?;
        self.check_field_integrity(&definition.ty, &value.label)?;
        value.label = self.operation_label()?;
        Ok(value)
    }

    /// Applies the field's integrity requirement to its stored evidence.
    pub(super) fn check_field_integrity(
        &mut self,
        field: &FieldType,
        label: &TimedLabel,
    ) -> Step<()> {
        self.check_integrity(field.requires_integrity, label)
    }

    /// Withholds a required-integrity argument or field at the read boundary.
    pub(super) fn check_integrity(
        &mut self,
        requirement: Option<PolicyId>,
        label: &TimedLabel,
    ) -> Step<()> {
        if let Some(requirement) = requirement {
            self.operand(label)?;
            self.branch_on()?;
            let floor = self
                .environment
                .world
                .integrity
                .get(&requirement)
                .ok_or(RunFault::PolicyUnavailable)?;
            if !self.labels.can_access_id(floor, label)? {
                return Err(RunFault::ReadRefused.into());
            }
        }
        Ok(())
    }

    /// Turns a withheld guard operand into the corresponding reason.
    pub(super) fn guarded_integrity(
        &mut self,
        requirement: Option<PolicyId>,
        value: Datum,
    ) -> Step<Datum> {
        match self.check_integrity(requirement, &value.label) {
            Ok(()) => Ok(value),
            Err(super::Failure::Run(RunFault::ReadRefused)) => Ok(Datum::new(
                Value::Reason(UnavailableReason::Refused),
                self.operation_label()?,
            )),
            Err(error) => Err(error),
        }
    }

    pub(super) fn read(&mut self, request: Read) -> Step<Datum> {
        self.branch_on()?;
        let reader = self.environment.reader.ok_or(RunFault::PolicyUnavailable)?;
        let read = match reader.read(
            request,
            self.environment.world,
            &self.changes,
            &mut self.fuel,
        ) {
            Ok(value) => value,
            Err(failed) => {
                self.operand(&failed.label)?;
                self.branch_on()?;
                return Err(failed.fault.into());
            }
        };
        self.operand(&read.work_label)?;
        self.branch_on()?;
        self.use_read_label(&read.value.label)?;
        let mut value = read.value;
        value.label = self.operation_label()?;
        Ok(value)
    }

    pub(super) fn stage(
        &mut self,
        frame: &Frame<'_>,
        destination: Destination,
        change: Change,
    ) -> Step<()> {
        if self.plan.functions[frame.function.0 as usize].kind != FunctionKind::Handler {
            return Err(RunFault::InvalidPlan.into());
        }
        let label = self.operation_label()?;
        self.changes.push(Staged {
            change,
            destination,
            label,
            site: InstructionSite {
                function: frame.function,
                block_path: frame.path.clone(),
                instruction: (frame.next - 1) as u32,
            },
        });
        Ok(())
    }

    /// Checks writer fit and returns whether the destination declares a floor.
    fn admit(
        &mut self,
        destination: &Destination,
        label: &TimedLabel,
        site: &InstructionSite,
    ) -> Step<bool> {
        let policy = self
            .environment
            .world
            .destinations
            .get(destination)
            .ok_or(RunFault::PolicyUnavailable)?;
        let existence_ceiling = match destination {
            Destination::Membership(relation) => {
                self.environment.world.existence_ceilings.get(relation)
            }
            _ => None,
        };
        let allowed = (match existence_ceiling {
            Some(ceiling) => self.labels.can_write_ids(label, ceiling)?,
            None => true,
        }) && self.labels.can_write_ids(label, &policy.ceiling)?
            && match &policy.integrity {
                Some(floor) => self.labels.satisfies_integrity_id(floor, label)?,
                None => true,
            };
        if !allowed {
            return Err(RunFault::WriteRefused(site.clone()).into());
        }
        Ok(policy.integrity.is_some())
    }

    /// Checks the whole batch under the dependencies of atomic admission.
    pub(super) fn commit(&mut self) -> Step<()> {
        self.operands = None;
        let mut changes = std::mem::take(&mut self.changes);
        let world = self.environment.world;
        for entry in &changes {
            self.operand(&entry.label)?;
            if let Change::Create(_, row) = &entry.change {
                for value in row.fields.values() {
                    self.operand(&value.label)?;
                }
            }
        }
        let attempted = self.operation_label()?;
        // Prior field labels bound the observation of atomic admission.
        for entry in &changes {
            if let Change::Set(key, field, _) = &entry.change
                && let Some(previous) = previous_field_label(world, key, *field)
            {
                self.operand(previous)?;
            }
        }
        self.branch_on()?;
        let admission = self.branch.clone();
        let overwrite = admission
            .as_ref()
            .map(|label| self.overwrite_label(label, &attempted))
            .transpose()?;
        for entry in &mut changes {
            entry.label = self.joined(admission.as_ref(), &entry.label)?;
            self.charge(1)?;
            if let Change::Set(key, field, value) = &mut entry.change {
                let label = self.joined(overwrite.as_ref(), &value.label)?;
                let has_integrity_floor = self.admit(&entry.destination, &label, &entry.site)?;
                // A replacement can reveal admission to readers of the old
                // field, even if the write ceiling accepts the new label.
                let declared = world
                    .field_labels
                    .get(&(key.relation, *field))
                    .ok_or(RunFault::PolicyUnavailable)?;
                let existence = self.relation_existence(key.relation)?;
                let readable_at = self.labels.join_ids(declared, &existence)?;
                if !self.labels.can_write_ids(&entry.label, &readable_at)? {
                    return Err(RunFault::WriteRefused(entry.site.clone()).into());
                }
                // RULING-NEEDED: LABEL-92
                if !has_integrity_floor && !self.preserves_field_integrity(key, *field, &label)? {
                    return Err(RunFault::WriteRefused(entry.site.clone()).into());
                }
                value.label = label;
            } else {
                self.admit(&entry.destination, &entry.label, &entry.site)?;
            }
            if let Change::Create(key, row) = &entry.change {
                for (field, value) in &row.fields {
                    let label = self.joined(admission.as_ref(), &value.label)?;
                    self.charge(1)?;
                    self.admit(
                        &Destination::Field(key.relation, *field),
                        &label,
                        &entry.site,
                    )?;
                }
            }
        }
        for entry in &mut changes {
            match &mut entry.change {
                Change::Create(_, row) => {
                    row.existence = self.joined(admission.as_ref(), &row.existence)?;
                    for value in row.fields.values_mut() {
                        *value = self.with_branch(value.clone())?;
                    }
                }
                Change::Set(..) => {}
                change => {
                    for value in change.payloads() {
                        *value = self.with_branch(value.clone())?;
                    }
                }
            }
        }
        self.changes = changes;
        Ok(())
    }

    /// Combines admission confidentiality with attempted integrity (§8.12.4.1).
    fn overwrite_label(
        &mut self,
        admission: &TimedLabel,
        attempted: &TimedLabel,
    ) -> Step<TimedLabel> {
        let observed = self.labels.resolve(admission)?;
        let integrity = self.labels.resolve(attempted)?.integrity();
        if observed.integrity() == integrity {
            return Ok(admission.clone());
        }
        let label = FactoredLabel::new(
            Label {
                confidentiality: observed.confidentiality().to_vec(),
                integrity: integrity.to_vec(),
            },
            observed.exchange_units().to_vec(),
        )?;
        Ok(self.labels.intern(label)?)
    }

    /// Checks the evidence that readers of the pre-commit snapshot can require.
    fn preserves_field_integrity(
        &self,
        key: &RowKey,
        field: FieldId,
        replacement: &TimedLabel,
    ) -> Step<bool> {
        let Some(previous) = previous_field_label(self.environment.world, key, field) else {
            return Ok(true);
        };
        let previous = self.labels.resolve(previous)?.integrity();
        let replacement = self.labels.resolve(replacement)?.integrity();
        Ok(previous
            .iter()
            .all(|atom| replacement.binary_search(atom).is_ok()))
    }

    pub(super) fn storable(value: &Datum) -> Step<()> {
        let mut stack = vec![value];
        while let Some(value) = stack.pop() {
            match &*value.value {
                Value::Null => return Err(RunFault::NullInStoredValue.into()),
                Value::Map(_) | Value::Set(_) | Value::Reason(_) => {
                    return Err(RunFault::InvalidValue.into());
                }
                _ => stack.extend(value.children()),
            }
        }
        Ok(())
    }

    pub(super) fn write_field(
        &mut self,
        frame: &Frame<'_>,
        key: &RowKey,
        field: FieldId,
        link: &Datum,
        value: Datum,
    ) -> Step<()> {
        let mut value = self.freeze(value, 0)?;
        self.inspect(&value, true)?;
        self.branch_on()?;
        Self::storable(&value)?;
        let mut row = self.existence(key, link)?.ok_or(RunFault::MissingRow)?;
        let field_info = self
            .plan
            .relations
            .get(&key.relation)
            .and_then(|r| r.fields.get(&field))
            .ok_or(RunFault::InvalidPlan)?;
        if *value.value == Value::Undefined && !field_info.ty.optional {
            return Err(RunFault::InvalidValue.into());
        }
        value.label = self.operation_label()?;
        row.fields.insert(field, value.clone());
        self.stage(
            frame,
            Destination::Field(key.relation, field),
            Change::Set(key.clone(), field, value),
        )?;
        self.rows.insert(key.clone(), Some(row));
        Ok(())
    }

    pub(super) fn create_row(
        &mut self,
        frame: &Frame<'_>,
        relation: RelationId,
        site: SiteId,
        record: &Datum,
    ) -> Step<Value> {
        let record = self.freeze(record.clone(), 0)?;
        self.inspect(&record, true)?;
        self.branch_on()?;
        Self::storable(&record)?;
        let Value::Record(fields) = &*record.value else {
            return Err(RunFault::InvalidValue.into());
        };
        let definition = self
            .plan
            .relations
            .get(&relation)
            .ok_or(RunFault::InvalidPlan)?;
        if !matches!(definition.source, RelationSource::Stored)
            || fields
                .keys()
                .any(|field| !definition.fields.contains_key(&FieldId(*field)))
        {
            return Err(RunFault::InvalidPlan.into());
        }
        let mut values = std::collections::BTreeMap::new();
        let existence = self.operation_label()?;
        for (field, definition) in &definition.fields {
            self.charge(1)?;
            let mut value = match (fields.get(&field.0), definition.default) {
                (Some(value), _) => value.clone(),
                (None, Some(constant)) => self.constant(constant)?,
                (None, None) => Datum::new(Value::Undefined, existence.clone()),
            };
            if *value.value == Value::Undefined && !definition.ty.optional {
                return Err(RunFault::InvalidValue.into());
            }
            Self::storable(&value)?;
            value.label = self.labels.join_ids(&existence, &value.label)?;
            values.insert(*field, value);
        }
        let key = RowKey {
            relation,
            id: self.created_id(site)?,
        };
        if self.row(&key).is_some() {
            return Err(RunFault::InvalidValue.into());
        }
        let row = Row {
            existence,
            fields: values,
        };
        self.stage(
            frame,
            Destination::Membership(relation),
            Change::Create(key.clone(), row.clone()),
        )?;
        self.rows.insert(key.clone(), Some(row));
        Ok(Value::Reference(Reference::Row(key)))
    }

    pub(super) fn remove_row(&mut self, frame: &Frame<'_>, link: &Datum) -> Step<()> {
        let row = Self::row_key(link)?;
        self.existence(row, link)?.ok_or(RunFault::MissingRow)?;
        self.stage(
            frame,
            Destination::Membership(row.relation),
            Change::Remove(row.clone()),
        )?;
        self.rows.insert(row.clone(), None);
        Ok(())
    }

    pub(super) fn created_id(&mut self, site: SiteId) -> Step<Id> {
        let ordinal = self.ordinals.entry(site).or_default();
        let id = mint(
            self.environment.identity,
            &Cause::Created {
                ingress: self.environment.ingress,
                site,
                ordinal: *ordinal,
            },
        );
        *ordinal = ordinal.checked_add(1).ok_or(RunFault::ResourceLimit)?;
        Ok(id)
    }

    pub(super) fn occurrence(&mut self, collection: Id) -> Step<Datum> {
        let ordinal = self.occurrence_ordinal;
        self.occurrence_ordinal = ordinal.checked_add(1).ok_or(RunFault::ResourceLimit)?;
        let id = mint(
            self.environment.identity,
            &Cause::Occurrence {
                collection,
                ingress: self.environment.ingress,
                ordinal,
            },
        );
        Ok(Datum::new(
            Value::Reference(Reference::Handle(id)),
            self.operation_label()?,
        ))
    }
}

/// Returns the label of a field in the snapshot before any staged changes.
fn previous_field_label<'a>(
    world: &'a World,
    key: &RowKey,
    field: FieldId,
) -> Option<&'a TimedLabel> {
    let row = world.rows.get(key)?;
    row.fields
        .get(&field)
        .map(|value| &value.label)
        .or_else(|| world.field_labels.get(&(key.relation, field)))
}
