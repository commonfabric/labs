//! Evaluates LANG-94 operations against an authenticated field binding.

use super::*;
use crate::runtime::{
    PositionBinding, Reference, TextBinding,
    collaborative::{Address, TextWrite, map_position},
    numeric,
};
use commonfabric_core_ir::collaborative::{Change, Edit};

fn integer(arg: &Datum) -> Step<u64> {
    let n = numeric::as_number(&arg.value)?;
    if !n.is_finite() || n.fract() != 0. || !(0.0..=9007199254740991.).contains(&n) {
        return Err(Failure::invalid_value());
    }
    Ok(n as u64)
}

fn offset(arg: &Datum) -> Step<u32> {
    integer(arg)?
        .try_into()
        .map_err(|_| Failure::invalid_value())
}

impl Machine<'_, '_, '_> {
    /// Retains the latest binding for this allocation until the run ends or the edit is consumed.
    pub(super) fn bind_text(&mut self, value: &Rc<Value>, source: Address, write: TextWrite) {
        self.overlay.text_values.insert(
            Rc::as_ptr(value),
            TextBinding {
                _value: value.clone(),
                source,
                write,
            },
        );
    }

    /// Whether each person or session has its own value of a field in a shared
    /// row.
    fn scoped(&self, relation: RelationId, field: FieldId) -> bool {
        let column = FieldUse { relation, field };
        self.plan.interface.field_scopes.contains_key(&column)
    }

    /// Keeps a position on an exact copy rebuilt to strip nested evidence.
    pub(super) fn copy_position(&mut self, original: &Rc<Value>, copy: &Rc<Value>) {
        if let Some(TextBinding {
            source,
            write: write @ TextWrite::Position { .. },
            ..
        }) = self.overlay.text_values.get(&Rc::as_ptr(original))
        {
            self.bind_text(copy, source.clone(), write.clone());
        }
    }

    pub(super) fn text_operation(&mut self, op: LibraryOpId, args: &[Datum]) -> Step<Option<Slot>> {
        let (link, rest) = args.split_first().ok_or_else(Failure::invalid_plan)?;
        let Reference::Field { row, field, .. } = Self::reference(link)? else {
            return Err(Failure::invalid_value());
        };
        let address = (row.clone(), *field);
        #[cfg(not(target_arch = "wasm32"))]
        let borrowed = self.environment.world.borrowed_text.get(&address);
        #[cfg(not(target_arch = "wasm32"))]
        let current = if let Some((value, _)) = borrowed {
            if !matches!(op, LibraryOpId::TEXT_VERSION | LibraryOpId::TEXT_RANGE)
                || !matches!(
                    &*link.value,
                    Value::Reference(Reference::Field {
                        writable: false,
                        ..
                    })
                )
            {
                return Err(Failure::read_refused());
            }
            self.use_read_label(&value.label)?;
            value.clone()
        } else {
            self.read_field(row, *field, link)?
        };
        #[cfg(target_arch = "wasm32")]
        let current = self.read_field(row, *field, link)?;
        if current.withheld() {
            self.operand(&current.label)?;
            return Err(Failure::unavailable(UnavailableReason::Refused));
        }
        let Value::Text(text) = &*current.value else {
            return Err(Failure::invalid_value());
        };
        let state = self.environment.world.text.get(&address);
        #[cfg(not(target_arch = "wasm32"))]
        let state = borrowed.map(|(_, s)| s).or(state);
        let committed = state.map_or(0, |s| s.version());
        self.charge(self.overlay.staged.len() as u64)?;
        let pending = self
            .overlay
            .staged
            .iter()
            .filter_map(|entry| match (&entry.change, &entry.text) {
                (super::super::Change::Set(r, f, _), Some(TextWrite::Edit(edit)))
                    if r == row && f == field =>
                {
                    Some(edit.clone())
                }
                _ => None,
            })
            .collect::<Vec<_>>();
        let version = committed + pending.len() as u64;
        if op == LibraryOpId::TEXT_VERSION {
            return self.immutable_result(numeric::number(version as f64));
        }
        if op == LibraryOpId::TEXT_ANCHORS {
            let mut values = Vec::new();
            if let Some(state) = state {
                for ((offset, (holder, column), slot), writer) in &state.anchors {
                    self.charge(1)?;
                    self.use_read_label(writer)?;
                    let label = super::super::collaborative::offset_label(
                        self.labels,
                        writer,
                        &current.label,
                    )?;
                    let name = Text::from(
                        format!("{}:{}:{}:{}", holder.relation.0, holder.id, column.0, slot)
                            .as_str(),
                    );
                    let pos = pending
                        .iter()
                        .try_fold(*offset, |n, e| e.position(n, false))
                        .map_err(|_| Failure::invalid_value())?;
                    let pos = Datum::new(numeric::number(pos as f64), label.clone());
                    values.push((Datum::new(Value::Text(name), label), pos));
                }
            }
            return self.immutable_result(Value::Map(values));
        }
        text.charge(&mut self.fuel).map_err(numeric::fault)?;
        let len = text.units() as u32;
        let (value, write) = if op == LibraryOpId::TEXT_APPLY {
            let Value::Array(items) = &*rest[0].value else {
                return Err(Failure::invalid_value());
            };
            let mut changes = Vec::new();
            for item in items {
                let Value::Record(fields) = &*item.value else {
                    return Err(Failure::invalid_value());
                };
                let Value::Text(insert) =
                    &*fields.get(&1).ok_or_else(Failure::invalid_value)?.value
                else {
                    return Err(Failure::invalid_value());
                };
                self.charge(1 + insert.index_key().len() as u64)?;
                changes.push(Change {
                    from: offset(fields.get(&0).ok_or_else(Failure::invalid_value)?)?,
                    to: offset(fields.get(&2).ok_or_else(Failure::invalid_value)?)?,
                    insert: insert.to_utf16(),
                });
            }
            let edit = Edit::new(len, changes).map_err(|_| Failure::invalid_value())?;
            self.allocate(
                (len as usize)
                    .saturating_add(edit.output_len() as usize)
                    .saturating_mul(2),
            )?;
            let result = edit
                .apply(&text.to_utf16())
                .map_err(|_| Failure::invalid_value())?;
            (
                Value::Text(Text::from_utf16(&result)),
                TextWrite::Edit(edit),
            )
        } else {
            let count = if op == LibraryOpId::TEXT_RANGE { 2 } else { 1 };
            let base = rest.get(count).map(integer).transpose()?.unwrap_or(version);
            let mut fields = PlanTable::new();
            let mut prior = 0;
            let mut read = None;
            for (i, arg) in rest[..count].iter().enumerate() {
                let mut n = offset(arg)?;
                if base > version {
                    return Err(Failure::invalid_value());
                }
                if base < committed {
                    let state = state.ok_or_else(Failure::invalid_value)?;
                    // Charge the same history in a full and a selective load.
                    self.charge(committed - state.floor)?;
                    let edits = if state.omits(base) {
                        let from = self
                            .environment
                            .text_edits
                            .ok_or_else(Failure::invalid_value)?;
                        if read.is_none() {
                            let edits = from(&address, base).ok_or_else(Failure::invalid_value)?;
                            if edits.len() as u64 != committed - base {
                                return Err(Failure::invalid_value());
                            }
                            read = Some(edits);
                        }
                        read.as_deref().ok_or_else(Failure::invalid_value)?
                    } else {
                        state.since(base).map_err(|_| Failure::invalid_value())?
                    };
                    n = map_position(edits, n).map_err(|_| Failure::invalid_value())?;
                }
                for edit in &pending[base.saturating_sub(committed) as usize..] {
                    self.charge(1 + edit.changes().len() as u64)?;
                    n = edit
                        .position(n, false)
                        .map_err(|_| Failure::invalid_value())?;
                }
                if n > len || n < prior {
                    return Err(Failure::invalid_value());
                }
                prior = n;
                let label = super::super::collaborative::offset_label(
                    self.labels,
                    &arg.label,
                    &current.label,
                )?;
                fields.insert(i as u32, Datum::new(numeric::number(n as f64), label));
            }
            (
                Value::Record(fields),
                TextWrite::Position {
                    source: address.clone(),
                    version,
                },
            )
        };
        let result = self.result(value, false)?;
        self.bind_text(&result.datum.value, address, write);
        Ok(Some(result))
    }

    pub(super) fn position_binding(&self, holder: &Address) -> Option<(&Address, Option<u64>)> {
        let key = (holder.0.relation, holder.0.id, holder.1);
        if let Some(staged) = self.overlay.staged_positions.get(&key) {
            let binding = staged.as_ref()?;
            return Some((&binding.source, Some(binding.version)));
        }
        let world = self.environment.world;
        let source = world.positions.get(holder)?;
        Some((source, world.text.get(source).map(|state| state.version())))
    }

    pub(super) fn text_write(
        &mut self,
        address: Address,
        value: &Datum,
        stored: bool,
        previous: Option<&Datum>,
    ) -> Step<Option<TextWrite>> {
        // Edits and positions belong to the row that everyone reads. The value
        // of a scoped field is stored apart, for one person or one session.
        if self.scoped(address.0.relation, address.1) {
            return Ok(None);
        }
        let value = if let Value::Some(inner) = &*value.value {
            inner
        } else {
            value
        };
        // An edit is consumed by its write. Reassigning the same string
        // later still replaces the whole field, even with shared storage.
        if let std::collections::hash_map::Entry::Occupied(entry) =
            self.overlay.text_values.entry(Rc::as_ptr(&value.value))
        {
            let binding = entry.get();
            match &binding.write {
                TextWrite::Edit(_) if stored && binding.source == address => {
                    return Ok(Some(entry.remove().write));
                }
                TextWrite::Position { source, version } if !stored => {
                    self.overlay.staged_positions.insert(
                        (address.0.relation, address.0.id, address.1),
                        Some(PositionBinding {
                            source: source.clone(),
                            version: *version,
                        }),
                    );
                    return Ok(Some(binding.write.clone()));
                }
                _ => {}
            }
        }
        if !stored {
            if self.position_binding(&address).is_none() {
                return Ok(None);
            }
            self.overlay
                .staged_positions
                .insert((address.0.relation, address.0.id, address.1), None);
            return Ok(Some(TextWrite::Clear));
        }
        let Some(Value::Text(old)) = previous.map(|d| &*d.value) else {
            return Err(Failure::invalid_value());
        };
        let Value::Text(next) = &*value.value else {
            return Err(Failure::invalid_value());
        };
        old.charge(&mut self.fuel).map_err(numeric::fault)?;
        let len = old.units() as u32;
        self.charge(next.index_key().len() as u64)?;
        let edit = Edit::new(
            len,
            vec![Change {
                from: 0,
                to: len,
                insert: next.to_utf16(),
            }],
        )
        .map_err(|_| Failure::invalid_value())?;
        Ok(Some(TextWrite::Edit(edit)))
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Evaluator<'_> {
    /// Applies the field write checker to the mapped string of a browser edit.
    /// The editor supplies no handler identity or evidence of its own.
    pub fn admit_text(
        &self,
        input: InputId,
        mapped: Text,
        labels: &mut LabelDictionary,
    ) -> Result<crate::runtime::Staged, crate::Refusal> {
        self.text_run(input, mapped, labels)?
            .changes
            .pop()
            .ok_or(crate::Refusal::Refused)
    }

    /// Returns the checked write with its observations for a directory commit.
    pub fn text_run(
        &self,
        input: InputId,
        mapped: Text,
        labels: &mut LabelDictionary,
    ) -> Result<crate::runtime::Run, crate::Refusal> {
        let value = Datum::new(Value::Text(mapped), labels.public());
        self.admit_direct(input, value, ExecutionOrigin::Editor(input), labels)
    }

    /// Checks an authenticated setter send using the provider's own write
    /// admission. Only a bound, writable boolean column can receive this call.
    pub fn admit_flag(
        &self,
        input: InputId,
        value: Datum,
        labels: &mut LabelDictionary,
    ) -> Result<crate::runtime::Staged, crate::Refusal> {
        if !matches!(*value.value, Value::Bool(_)) {
            return Err(crate::Refusal::InvalidInput);
        }
        self.admit_direct(input, value, ExecutionOrigin::Setter(input), labels)?
            .changes
            .pop()
            .ok_or(crate::Refusal::Refused)
    }

    fn admit_direct(
        &self,
        input: InputId,
        value: Datum,
        origin: ExecutionOrigin,
        labels: &mut LabelDictionary,
    ) -> Result<crate::runtime::Run, crate::Refusal> {
        let link = self.input(input, labels)?;
        let (run, _) = execute(
            self,
            self.world,
            FunctionId(u32::MAX),
            vec![link, value],
            origin,
            labels,
            16_777_216,
        )?;
        let clearance = self.session.clearance();
        crate::cfc::event_admitted(&run, clearance, labels)?;
        let [entry] = run.changes.as_slice() else {
            return Err(crate::Refusal::Refused);
        };
        let crate::runtime::Destination::Field(relation, _) = entry.destination else {
            return Err(crate::Refusal::Refused);
        };
        crate::cfc::check_roles(
            self.plan(),
            relation,
            self.policies,
            self.writer_authority.get(&relation),
            clearance,
            labels,
        )?;
        Ok(run)
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Machine<'_, '_, '_> {
    pub(super) fn stage_editor(
        &mut self,
        input: InputId,
        mut args: Vec<Datum>,
        setter: bool,
    ) -> Step<()> {
        use crate::runtime::{Destination, Staged};
        let mapped = args.pop().ok_or_else(Failure::invalid_value)?;
        let link = args.pop().ok_or_else(Failure::invalid_value)?;
        let Reference::Field {
            row,
            field,
            writable: true,
        } = Self::reference(&link)?
        else {
            return Err(Failure::invalid_value());
        };
        let relation = &self.plan.relations[&row.relation];
        let column = &relation.fields[field];
        let compatible = if setter {
            column.storage == StorageClass::Column
                && matches!(self.plan.types[column.ty.ty.0 as usize], TypeDef::Bool)
                && matches!(self.plan.types[self.plan.inputs[&input].ty.0 as usize],TypeDef::Reference{kind:RefKind::Writable{field:f,row_type}} if f==*field && row_type==relation.row_type)
        } else {
            column.storage == StorageClass::CollaborativeText && !self.scoped(row.relation, *field)
        };
        if !compatible
            || relation.scope == Scope::PerSession
            || matches!(relation.kind, RowKind::Statement { .. })
        {
            return Err(Failure::invalid_value());
        }
        if setter {
            self.existence(row, &link)?;
        } else {
            self.read_field(row, *field, &link)?;
        }
        let mut value = self.prepare_write(mapped)?;
        let observed = self.operation_label()?;
        value.label = if setter {
            // The provider resolved the exact setter value and its evidence.
            // Looking up the target contributes its own confidentiality.
            let direct = self.overwrite_label(&observed, &value.label)?;
            self.branch = self.labels.observed(&direct)?;
            direct
        } else {
            observed
        };
        self.overlay.staged.push(Staged {
            bound_verbs: PlanTable::new(),
            label: value.label.clone(),
            change: crate::runtime::Change::Set(row.clone(), *field, value),
            destination: Destination::Field(row.relation, *field),
            text: None,
            site: InstructionSite {
                function: FunctionId(u32::MAX),
                block_path: vec![],
                instruction: input.0,
            },
        });
        Ok(())
    }
}
