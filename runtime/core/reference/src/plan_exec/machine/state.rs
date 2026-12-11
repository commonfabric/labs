//! Read-your-writes rows and kernel-checked staging.

use commonfabric_core_ir::{
    identity::{Cause, Id, mint},
    plan::*,
};

use super::{Datum, Frame, Machine, RunFault, Staged, Step, Value};
use crate::plan_exec::{Change, Destination, Read, Reference, Row, RowKey};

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

    fn row(&self, key: &RowKey) -> Option<&Row> {
        match self.rows.get(key) {
            Some(row) => row.as_ref(),
            None => self.environment.world.rows.get(key),
        }
    }

    pub(super) fn use_read_label(
        &mut self,
        label: &commonfabric_core_kernel::TimedLabel,
    ) -> Step<()> {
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

    fn existence(&mut self, key: &RowKey, link: &Datum) -> Step<Option<Row>> {
        let relation = self
            .environment
            .world
            .existence
            .get(&key.relation)
            .ok_or(RunFault::PolicyUnavailable)?;
        let row = self.row(key).cloned();
        let mut label = self.labels.join_ids(relation, &link.label)?;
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
            label = self.labels.join_ids(&label, actual)?;
        }
        self.use_read_label(&label)?;
        Ok(row)
    }

    pub(super) fn exists(&mut self, link: &Datum) -> Step<bool> {
        Ok(self.existence(Self::row_key(link)?, link)?.is_some())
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
        if let Some(requirement) = definition.ty.requires_integrity {
            let floor = self
                .environment
                .world
                .integrity
                .get(&requirement)
                .ok_or(RunFault::PolicyUnavailable)?;
            if !self.labels.can_access_id(floor, &value.label)? {
                return Err(RunFault::ReadRefused.into());
            }
        }
        value.label = self.operation_label()?;
        Ok(value)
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

    fn admit(&mut self, destination: &Destination, entry: &Staged) -> Step<()> {
        let policy = self
            .environment
            .world
            .destinations
            .get(destination)
            .ok_or(RunFault::PolicyUnavailable)?;
        let allowed = self.labels.can_write_ids(&entry.label, &policy.ceiling)?
            && match &policy.integrity {
                Some(floor) => self.labels.can_access_id(floor, &entry.label)?,
                None => true,
            };
        if !allowed {
            return Err(RunFault::WriteRefused(entry.site.clone()).into());
        }
        Ok(())
    }

    /// Checks admitted changes with the final branch label before publishing
    /// the batch. A later control-dependent fault can discard earlier writes.
    pub(super) fn commit(&mut self) -> Step<()> {
        self.operands = None;
        for mut entry in std::mem::take(&mut self.changes) {
            self.operand(&entry.label)?;
            let branch = self.branch.clone();
            entry.label = self.joined(branch.as_ref(), &entry.label)?;
            self.charge(1)?;
            self.admit(&entry.destination, &entry)?;
            match &mut entry.change {
                Change::Set(_, _, value)
                | Change::Send(_, value)
                | Change::Enqueue(_, value)
                | Change::SendMember(_, _, _, value)
                | Change::SendVerb(_, value) => {
                    *value = self.with_branch(value.clone())?;
                }
                Change::Create(key, row) => {
                    row.existence = self.joined(branch.as_ref(), &row.existence)?;
                    for (field, value) in &mut row.fields {
                        *value = self.with_branch(value.clone())?;
                        self.charge(1)?;
                        let field_entry = Staged {
                            label: value.label.clone(),
                            change: Change::Set(key.clone(), *field, value.clone()),
                            destination: Destination::Field(key.relation, *field),
                            site: entry.site.clone(),
                        };
                        self.admit(&field_entry.destination, &field_entry)?;
                    }
                }
                Change::Remove(_) | Change::Collection(_) | Change::CreateInstance { .. } => {}
            }
            self.changes.push(entry);
        }
        Ok(())
    }

    fn storable(&mut self, value: &Datum) -> Step<()> {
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
        self.storable(&value)?;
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
        self.storable(&record)?;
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
            self.storable(&value)?;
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
