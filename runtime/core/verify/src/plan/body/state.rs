//! Reference operations and their declared reads, writes, and effects.

use super::*;

impl InstructionCheck<'_, '_, '_> {
    fn embedding(&self, sink: &str, text: ValueId) -> Check<()> {
        let s = self.schema();
        require(
            !sink.is_empty() && sink != "numbers" && self.ty(text)? == &TypeDef::String,
            OperandType,
        )?;
        let TypeDef::Record { fields } = self.outcome()? else {
            return Err(ResultType);
        };
        require(fields.len() == 3, ResultType)?;
        for index in 0..3 {
            let field = fields.get(&index).ok_or(ResultType)?;
            require(
                field.optional == (index != 1)
                    && field.requires_integrity.is_none()
                    && match (index, s.ty(field.ty)?) {
                        (0, TypeDef::String) | (1, TypeDef::Bool) => true,
                        (
                            2,
                            TypeDef::Vector {
                                source:
                                    VectorSource::Embedding {
                                        sink: source,
                                        repeatable: true,
                                    },
                            },
                        ) => source == sink,
                        _ => false,
                    },
                ResultType,
            )?;
        }
        Ok(())
    }

    #[cfg_attr(target_arch = "wasm32", inline(never))]
    pub(super) fn state(&self, operation: &Operation) -> Check<u128> {
        let s = self.schema();
        let effects = &self.body.function.effects;
        let origins = match operation {
            Operation::RowProbe {
                relation,
                row,
                field,
                reason,
            } => {
                let rel = s.relation(*relation)?;
                self.operand(
                    *row,
                    &TypeDef::Reference {
                        kind: RefKind::RowRef {
                            row_type: rel.row_type,
                        },
                    },
                )?;
                require(
                    matches!(rel.source, RelationSource::Stored)
                        && rel.fields.contains_key(field)
                        && matches!(
                            reason,
                            None | Some(UnavailableReason::Refused | UnavailableReason::Syncing)
                        ),
                    InvalidBinding,
                )?;
                require(
                    effects.reads.relations.contains(relation)
                        && effects.reads.fields.contains(&FieldUse {
                            relation: *relation,
                            field: *field,
                        }),
                    UndeclaredRead,
                )?;
                self.result_kind(kind::BOOL)?;
                0
            }
            Operation::RowGet { row, field } => {
                let value = self.value(*row)?;
                let row = self.row_type(value, false)?;
                self.field_result(s.row_field(row, *field)?)?;
                self.field_access(value, row, *field, false)?;
                if matches!(s.ty(value.ty)?, TypeDef::Row { .. }) {
                    value.provenance.origins
                } else {
                    UNBOUND
                }
            }
            Operation::RowExists { row } => {
                let value = self.value(*row)?;
                let row = self.row_type(value, false)?;
                if matches!(s.ty(value.ty)?, TypeDef::Reference { .. })
                    && s.relations_for(row)?.is_empty()
                {
                    self.binding_read(value, row)?;
                } else {
                    self.read_row(row)?;
                }
                self.result_kind(kind::BOOL)?;
                0
            }
            Operation::FieldGet { reference } | Operation::FieldSet { reference, .. } => {
                let value = self.value(*reference)?;
                let (row, field, writable) = match *s.reference(value.ty)? {
                    RefKind::FieldRef { row_type, field } => (row_type, field, false),
                    RefKind::Writable { row_type, field } => (row_type, field, true),
                    _ => return Err(InvalidReferenceKind),
                };
                let ty = s.row_field(row, field)?;
                if let Operation::FieldSet {
                    value: assigned, ..
                } = operation
                {
                    self.handler_only()?;
                    require(writable, InvalidReferenceKind)?;
                    self.field_value(*assigned, ty)?;
                    self.exact_result(None)?;
                    self.field_access(value, row, field, true)?;
                    0
                } else {
                    self.field_result(ty)?;
                    self.field_access(value, row, field, false)?;
                    0
                }
            }
            Operation::RowCreate {
                relation, record, ..
            } => {
                self.handler_only()?;
                let rel = s.relation(*relation)?;
                require(
                    matches!(rel.source, RelationSource::Stored),
                    InvalidRelationShape,
                )?;
                // The record can leave out fields that have a default.
                let value = self.slot(*record).ok_or(UndefinedValue(*record))?;
                require(value.ty == rel.row_type, OperandType)?;
                self.result(&TypeDef::Reference {
                    kind: RefKind::RowRef {
                        row_type: rel.row_type,
                    },
                })?;
                require(effects.creates.contains(relation), UndeclaredCreation)?;
                LOCAL
            }
            Operation::RowSet { row, field, value } => {
                self.handler_only()?;
                let reference = self.value(*row)?;
                let row = self.row_type(reference, true)?;
                self.field_value(*value, s.row_field(row, *field)?)?;
                self.exact_result(None)?;
                self.field_access(reference, row, *field, true)?;
                0
            }
            Operation::Issue {
                rule,
                event,
                key,
                owner,
            } => {
                require(self.body.function.kind == FunctionKind::Pure, InvalidRule)?;
                let rule = s.plan.rules.get(rule).ok_or(InvalidRule)?;
                let RulePrincipal::Writer { output, .. } = rule.principal else {
                    return Err(InvalidRule);
                };
                self.exact_result(Some(output))?;
                let arg = s.durable_handler(rule.handler)?.argument_row_type;
                require(
                    self.value(*event)?.ty == arg
                        || matches!(self.ty(*event)?,TypeDef::Optional{value} if *value==arg),
                    OperandType,
                )?;
                require(s.plan.issue_key(self.value(*key)?.ty), OperandType)?;
                self.owner(owner)?;
                0
            }
            Operation::Request {
                rule,
                arguments,
                owner,
            } => {
                require(self.body.function.kind == FunctionKind::Pure, InvalidRule)?;
                let field = s.plan.response_field(*rule).ok_or(InvalidRule)?;
                let relation = RelationId(rule.0);
                require(
                    effects.reads.relations.contains(&relation)
                        && effects.reads.fields.contains(&FieldUse { relation, field }),
                    UndeclaredRead,
                )?;
                if let Some(sink) = s.plan.embedding_sink(*rule) {
                    let [text] = arguments.as_slice() else {
                        return Err(InvalidRule);
                    };
                    require(
                        crate::upgrade::fixed_response(s.plan, relation),
                        InvalidRule,
                    )?;
                    self.owner(owner)?;
                    self.embedding(sink, *text)?;
                } else {
                    self.exact_result(Some(s.plan.reply(*rule).ok_or(InvalidRule)?))?;
                    self.query_arguments(s.plan.rules[rule].query, arguments)?;
                    self.owner(owner)?;
                }
                0
            }
            Operation::Embedding { sink, text } => {
                self.embedding(sink, *text)?;
                0
            }
            Operation::RowSeek {
                relation,
                index,
                values,
                first,
            } => {
                self.handler_only()?;
                let rel = s.relation(*relation)?;
                require(
                    matches!(rel.source, RelationSource::Stored),
                    InvalidRelationShape,
                )?;
                require(effects.reads.relations.contains(relation), UndeclaredRead)?;
                let Some(IndexDef::Ordered { keys }) = rel.indexes.get(index) else {
                    return Err(QueryOrder);
                };
                require(
                    !values.is_empty()
                        && keys.len() == values.len() + 2
                        && keys[values.len()].column == OrderColumn::InputOrder
                        && keys.iter().all(|k| k.direction == Direction::Ascending),
                    QueryOrder,
                )?;
                for (key, value) in keys.iter().zip(values) {
                    let OrderColumn::Field { field } = key.column else {
                        return Err(QueryOrder);
                    };
                    let column = rel.fields.get(&field).ok_or(InvalidRelationShape)?;
                    // A key is never absent, so it matches no absent field.
                    require(
                        column.ty.requires_integrity.is_none() && column.nested_path.is_none(),
                        OperandType,
                    )?;
                    self.typed(*value, column.ty.ty)?;
                    require(
                        effects.reads.fields.contains(&FieldUse {
                            relation: *relation,
                            field,
                        }),
                        UndeclaredRead,
                    )?;
                }
                let element = match self.outcome()? {
                    TypeDef::Optional { value } if *first => value,
                    TypeDef::Array { element } if !first => element,
                    _ => return Err(ResultType),
                };
                require(
                    s.ty(*element)?
                        == &TypeDef::Reference {
                            kind: RefKind::RowRef {
                                row_type: rel.row_type,
                            },
                        },
                    ResultType,
                )?;
                LOCAL
            }
            Operation::RowScan { relation } | Operation::RowResolve { relation, .. } => {
                let rel = s.relation(*relation)?;
                require(
                    matches!(rel.source, RelationSource::Stored),
                    InvalidRelationShape,
                )?;
                require(effects.reads.relations.contains(relation), UndeclaredRead)?;
                let reference = TypeDef::Reference {
                    kind: RefKind::RowRef {
                        row_type: rel.row_type,
                    },
                };
                if let Operation::RowResolve { row, .. } = operation {
                    self.operand(*row, &reference)?;
                    if let TypeDef::Optional { value } = self.outcome()? {
                        require(s.ty(*value)? == &reference, ResultType)?;
                    } else {
                        self.result(&reference)?;
                    }
                    // A membership check establishes a local origin for an unbound
                    // handle. Every input contract on the same value still applies.
                    let sources = self.value(*row)?.provenance.origins;
                    let mut resolved = sources & LOCAL;
                    for parameter in origins(sources) {
                        // Loop joins conservatively include unrelated reference kinds.
                        if s.ty(parameter_type(
                            &self.body.function.body.parameters,
                            parameter,
                        )?)? == &reference
                        {
                            resolved |= 1 << parameter.0;
                        }
                    }
                    return Ok(if sources & UNBOUND != 0 || resolved == 0 {
                        resolved | LOCAL
                    } else {
                        resolved
                    });
                } else {
                    self.handler_only()?;
                    require(
                        matches!(self.outcome()?, TypeDef::Array { element } if s.ty(*element)? == &reference),
                        ResultType,
                    )?;
                }
                LOCAL
            }
            Operation::RowRemove { row } | Operation::RowMoveAfter { row, .. } => {
                if let Operation::RowMoveAfter { previous, .. } = operation {
                    let anchor = self.value(*previous)?;
                    self.require_mutation_origin(anchor)?;
                    self.typed(*row, anchor.ty)?;
                }
                self.handler_only()?;
                let reference = self.value(*row)?;
                let row = self.row_type(reference, true)?;
                self.require_mutation_origin(reference)?;
                self.exact_result(None)?;
                let relations = s.relations_for(row)?;
                require(
                    !relations.is_empty()
                        && relations.iter().all(|id| effects.removes.contains(id)),
                    UndeclaredRemoval,
                )?;
                for &relation in relations {
                    require(
                        matches!(
                            s.relation(relation)?.source,
                            RelationSource::Stored | RelationSource::Occurrences { .. }
                        ),
                        InvalidRelationShape,
                    )?;
                }
                0
            }
            Operation::Query {
                query,
                arguments,
                cardinality,
            } => {
                self.run_query(*query, arguments, cardinality)?;
                0
            }
            Operation::TextSearch { query, arguments }
            | Operation::Nearest { query, arguments } => {
                let def = s.query(*query)?;
                s.charge_scan(def.nodes.len())?;
                require(
                    def.nodes.iter().any(|node| {
                        matches!(
                            (operation, &node.operator),
                            (Operation::TextSearch { .. }, Operator::TextSearch { .. })
                                | (Operation::Nearest { .. }, Operator::Nearest { .. })
                        )
                    }),
                    QueryOperatorType,
                )?;
                self.run_query(*query, arguments, &Cardinality::Many)?;
                0
            }
            Operation::QueryRef {
                reference,
                arguments,
                cardinality,
            } => {
                let value = self.value(*reference)?;
                let RefKind::Query { signature } = s.reference(value.ty)? else {
                    return Err(InvalidReferenceKind);
                };
                let (params, row) = s.signature(*signature)?;
                self.arguments(arguments, params, FunctionSignature)?;
                self.binding_read(value, row)?;
                self.cardinality(row, cardinality)?;
                0
            }
            Operation::OutputRead {
                output,
                cardinality,
            } => {
                let value = self.value(*output)?;
                let RefKind::Output { row_type } = s.reference(value.ty)? else {
                    return Err(InvalidReferenceKind);
                };
                self.binding_read(value, *row_type)?;
                self.cardinality(*row_type, cardinality)?;
                0
            }
            Operation::CollectionRead { collection }
            | Operation::CollectionPointRead { collection, .. } => {
                let value = self.value(*collection)?;
                let row = self.collection(value)?;
                self.binding_read(value, row)?;
                if let Operation::CollectionPointRead { reference, .. } = operation {
                    require(
                        self.row_type(self.value(*reference)?, true)? == row,
                        OperandType,
                    )?;
                    self.cardinality(row, &Cardinality::OptionalRow)?;
                } else {
                    self.cardinality(row, &Cardinality::Many)?;
                }
                0
            }
            Operation::CollectionAppend { collection, value }
            | Operation::CollectionInsert {
                collection, value, ..
            } => {
                self.handler_only()?;
                let collection = self.value(*collection)?;
                let row = self.mutable_collection(collection)?;
                self.typed(*value, row)?;
                require(
                    self.collection_effect(row, |effects, id, _| effects.creates.contains(&id))?,
                    UndeclaredCreation,
                )?;
                if let Operation::CollectionInsert { before, .. } = operation {
                    self.occurrence(*before, row)?;
                }
                if self.result.is_some() {
                    self.result(&TypeDef::Reference {
                        kind: RefKind::RowRef { row_type: row },
                    })?;
                }
                LOCAL
            }
            Operation::CollectionMove {
                collection,
                occurrence,
                before,
            } => {
                self.handler_only()?;
                let row = self.mutable_collection(self.value(*collection)?)?;
                self.occurrence(*occurrence, row)?;
                if let Some(before) = before {
                    self.occurrence(*before, row)?;
                }
                require(
                    self.collection_effect(row, |effects, relation, field| {
                        effects.writes.contains(&FieldUse { relation, field })
                    })?,
                    UndeclaredWrite,
                )?;
                self.exact_result(None)?;
                0
            }
            Operation::CollectionRemove {
                collection,
                occurrence,
            } => {
                self.handler_only()?;
                let row = self.mutable_collection(self.value(*collection)?)?;
                self.occurrence(*occurrence, row)?;
                require(
                    self.collection_effect(row, |effects, id, _| effects.removes.contains(&id))?,
                    UndeclaredRemoval,
                )?;
                self.exact_result(None)?;
                0
            }
            Operation::InstanceCreate { sub_plan, bindings }
            | Operation::InstanceCreateRef {
                sub_plan, bindings, ..
            } => {
                self.handler_only()?;
                let sub = s.sub_plan(*sub_plan)?;
                require(
                    effects.creates_instances.contains(sub_plan),
                    UndeclaredCreation,
                )?;
                match operation {
                    Operation::InstanceCreateRef { reference, .. } => {
                        let SubPlanTarget::Reference { interface } = sub.target else {
                            return Err(InvalidReferenceKind);
                        };
                        self.operand(
                            *reference,
                            &TypeDef::Reference {
                                kind: RefKind::PatternRef { interface },
                            },
                        )?;
                        let TypeDef::Reference {
                            kind: RefKind::Instance { interface: out },
                        } = self.outcome()?
                        else {
                            return Err(ResultType);
                        };
                        if *out != interface {
                            let target = s.interface(interface)?;
                            let result = s.interface(*out)?;
                            s.charge(interface_work(target))?;
                            require(
                                result.inputs.is_empty()
                                    && target.outputs == result.outputs
                                    && target.verbs == result.verbs
                                    && target.queries.values().eq(result.queries.values())
                                    && result.allow_skip == target.allow_skip
                                    && s.plan.interface.text_contracts.get(&interface)
                                        == s.plan.interface.text_contracts.get(out),
                                InvalidBinding,
                            )?;
                        }
                    }
                    _ => {
                        require(
                            matches!(sub.target, SubPlanTarget::Plan { .. }),
                            InvalidReferenceKind,
                        )?;
                        let TypeDef::Reference {
                            kind: RefKind::Instance { interface },
                        } = self.outcome()?
                        else {
                            return Err(ResultType);
                        };
                        s.instance_interface(&sub.target, *interface)?;
                    }
                }
                require(
                    sub.mode != SubPlanMode::NewSpace || bindings.is_empty(),
                    InvalidBinding,
                )?;
                self.instance_bindings(bindings, *sub_plan, sub)?;
                0
            }
            Operation::PatternRef { sub_plan } => {
                let sub = s.sub_plan(*sub_plan)?;
                require(sub.mode != SubPlanMode::NewSpace, InvalidBinding)?;
                require(
                    matches!(sub.target, SubPlanTarget::Plan { .. }),
                    InvalidReferenceOrigin,
                )?;
                let TypeDef::Reference {
                    kind: RefKind::PatternRef { interface },
                } = self.outcome()?
                else {
                    return Err(ResultType);
                };
                s.instance_interface(&sub.target, *interface)?;
                0
            }
            Operation::PatternBind {
                reference,
                bindings,
            } => {
                let value = self.value(*reference)?;
                let RefKind::PatternRef { interface } = s.reference(value.ty)? else {
                    return Err(InvalidReferenceKind);
                };
                let contract = s.interface(*interface)?;
                for (&id, &argument) in bindings {
                    let field = contract
                        .inputs
                        .get(&ExportFieldId(id.0))
                        .ok_or(UnknownInput(id))?;
                    self.field_value(argument, &field.ty)?;
                }
                if self.outcome()? != s.ty(value.ty)? {
                    let TypeDef::Reference {
                        kind:
                            RefKind::PatternRef {
                                interface: remaining,
                            },
                    } = self.outcome()?
                    else {
                        return Err(InvalidReferenceKind);
                    };
                    let result = s.interface(*remaining)?;
                    s.charge(interface_work(contract))?;
                    require(
                        contract
                            .inputs
                            .iter()
                            .filter(|(id, _)| !bindings.contains_key(&InputId(id.0)))
                            .eq(result.inputs.iter())
                            && s.plan.interface.text_contracts.get(interface)
                                == s.plan.interface.text_contracts.get(remaining)
                            && contract.outputs == result.outputs
                            && contract.verbs == result.verbs
                            && contract.queries.values().eq(result.queries.values())
                            && contract.allow_skip == result.allow_skip,
                        InvalidBinding,
                    )?;
                } else {
                    require(bindings.is_empty(), InvalidBinding)?;
                }
                value.provenance.origins
            }
            Operation::MyRole { viewer, reference } => {
                require(
                    self.body.function.kind == FunctionKind::Pure,
                    InvalidBinding,
                )?;
                self.operand(*viewer, &TypeDef::Principal)?;
                if let Some(id) = reference {
                    require(
                        matches!(
                            self.ty(*id)?,
                            TypeDef::Row { .. }
                                | TypeDef::Reference {
                                    kind: RefKind::Instance { .. } | RefKind::RowRef { .. }
                                }
                        ),
                        InvalidReferenceKind,
                    )?;
                }
                self.result(&viewer_role_type())?;
                0
            }
            Operation::PrincipalOf { values, kind } => {
                require(
                    matches!(
                        *kind,
                        atom_kind::AUTHORED_BY
                            | atom_kind::AUTHORED_FOR
                            | atom_kind::REPRESENTS_PRINCIPAL
                    ) && !values.is_empty(),
                    InvalidBinding,
                )?;
                for id in values {
                    self.value(*id)?;
                }
                let TypeDef::Optional { value } = self.outcome()? else {
                    return Err(InvalidBinding);
                };
                require(matches!(s.ty(*value)?, TypeDef::Principal), InvalidBinding)?;
                0
            }
            Operation::LabelMeets { value, requirement } => {
                self.value(*value)?;
                s.policy(*requirement)?;
                self.result_kind(kind::BOOL)?;
                0
            }
            Operation::RequireIntegrity { value, meets } => {
                let value = self.value(*value)?;
                self.operand(*meets, &TypeDef::Bool)?;
                self.exact_result(Some(value.ty))?;
                value.provenance.origins
            }
            Operation::ReasonOf { input } => {
                let ty = parameter_type(&self.body.function.body.parameters, *input)?;
                require(
                    matches!(s.ty(ty)?, TypeDef::Available { .. }),
                    InvalidAvailability,
                )?;
                self.result_kind(kind::REASON)?;
                0
            }
            Operation::Send { handler, event } => {
                self.handler_only()?;
                self.typed(*event, s.handler(*handler)?.argument_row_type)?;
                self.exact_result(None)?;
                require(
                    effects
                        .sends
                        .contains(&EventTarget::Handler { handler: *handler }),
                    UndeclaredSend,
                )?;
                0
            }
            Operation::Space { action, subject } => {
                self.handler_only()?;
                if let Some(id) = subject {
                    require(
                        !matches!(action, SpaceAction::Leave | SpaceAction::Delete),
                        InvalidBinding,
                    )?;
                    self.operand(*id, &TypeDef::Principal)?;
                } else {
                    require(*action != SpaceAction::GiveOwner, InvalidBinding)?;
                }
                self.exact_result(None)?;
                require(
                    effects
                        .sends
                        .contains(&EventTarget::Space { action: *action }),
                    UndeclaredSend,
                )?;
                0
            }
            Operation::SendMember {
                member,
                interface,
                verb,
                event,
            } => {
                self.handler_only()?;
                self.operand(
                    *member,
                    &TypeDef::Reference {
                        kind: RefKind::Instance {
                            interface: *interface,
                        },
                    },
                )?;
                self.typed(*event, s.verb(*interface, *verb)?.argument_row_type)?;
                self.exact_result(None)?;
                require(
                    effects.sends.contains(&EventTarget::Member {
                        interface: *interface,
                        verb: *verb,
                    }),
                    UndeclaredSend,
                )?;
                0
            }
            Operation::SendVerb { reference, event } => {
                self.handler_only()?;
                let value = self.value(*reference)?;
                let RefKind::Verb { signature } = s.reference(value.ty)? else {
                    return Err(InvalidReferenceKind);
                };
                let (params, _) = s.signature(*signature)?;
                self.arguments(&[*event], params, FunctionSignature)?;
                self.exact_result(None)?;
                require(
                    value.provenance.origins != 0
                        && value.provenance.origins & UNBOUND == 0
                        && origins(value.provenance.origins).all(|parameter| {
                            effects
                                .sends
                                .contains(&EventTarget::VerbParameter { parameter })
                        }),
                    UndeclaredSend,
                )?;
                0
            }
            Operation::Enqueue { effect, request } => {
                self.handler_only()?;
                self.typed(*request, s.pure(s.effect(*effect)?.request)?.1)?;
                self.exact_result(None)?;
                require(effects.effects.contains(effect), UndeclaredEffect)?;
                0
            }
            Operation::Context { value } => {
                self.handler_only()?;
                require(effects.context.contains(value), UndeclaredContext)?;
                match value {
                    ContextValue::Principal | ContextValue::SessionKey => {
                        self.result_kind(kind::PRINCIPAL)?
                    }
                    ContextValue::Time => self.result_kind(kind::TIME)?,
                    ContextValue::Random => self.result_kind(kind::NUMBER)?,
                    ContextValue::Owner => require(
                        matches!(
                            self.outcome()?,
                            TypeDef::Reference {
                                kind: RefKind::RowRef { .. }
                            }
                        ),
                        ResultType,
                    )?,
                }
                0
            }
            // These instructions require access to the enclosing block.
            Operation::LocalGet { .. }
            | Operation::LocalSet { .. }
            | Operation::Block { .. }
            | Operation::If { .. }
            | Operation::Switch { .. }
            | Operation::Loop { .. }
            | Operation::Call { .. } => return Err(InvalidExit),
            _ => return Err(OperandType),
        };
        Ok(origins)
    }

    fn handler_only(&self) -> Check {
        require(
            self.body.function.kind == FunctionKind::Handler,
            PureEffects,
        )
    }

    fn row_type(&self, value: &Value, reference_required: bool) -> Check<TypeId> {
        match self.schema().ty(value.ty)? {
            TypeDef::Reference {
                kind: RefKind::RowRef { row_type },
            } => Ok(*row_type),
            TypeDef::Row { .. } if !reference_required => Ok(value.ty),
            _ => Err(InvalidReferenceKind),
        }
    }

    fn collection(&self, value: &Value) -> Check<TypeId> {
        let RefKind::Collection { row_type } = self.schema().reference(value.ty)? else {
            return Err(InvalidReferenceKind);
        };
        Ok(*row_type)
    }

    fn mutable_collection(&self, value: &Value) -> Check<TypeId> {
        let row = self.collection(value)?;
        self.require_mutation_origin(value)?;
        Ok(row)
    }

    fn collection_effect(
        &self,
        row: TypeId,
        covers: fn(&EffectSummary, RelationId, FieldId) -> bool,
    ) -> Check<bool> {
        let s = self.schema();
        let mut found = false;
        for &id in s.relations_for(row)? {
            if let RelationSource::Occurrences { order, .. } = s.relation(id)?.source {
                found = true;
                if !covers(&self.body.function.effects, id, order) {
                    return Ok(false);
                }
            }
        }
        Ok(found)
    }

    fn occurrence(&self, reference: ValueId, row: TypeId) -> Check {
        let value = self.value(reference)?;
        require(self.row_type(value, true)? == row, OperandType)?;
        self.require_mutation_origin(value)
    }

    fn require_mutation_origin(&self, value: &Value) -> Check {
        let sources = value.provenance.origins;
        require_reference_origin(sources)?;
        self.body.mutation_origins.borrow_mut().required[self.body.id.0 as usize] |= sources;
        Ok(())
    }

    fn read_row(&self, row: TypeId) -> Check {
        let reads = &self.body.function.effects.reads;
        require(
            self.schema()
                .relations_for(row)?
                .iter()
                .all(|id| reads.relations.contains(id)),
            UndeclaredRead,
        )
    }

    fn field_access(&self, value: &Value, row: TypeId, field: FieldId, write: bool) -> Check {
        let effects = &self.body.function.effects;
        let s = self.schema();
        let reference = matches!(s.ty(value.ty)?, TypeDef::Reference { .. });
        if reference {
            require_reference_origin(value.provenance.origins)?;
        }
        let relations = if !reference || value.provenance.origins & LOCAL != 0 {
            s.relations_for(row)?
        } else {
            &[]
        };
        if write {
            for parameter in origins(value.provenance.origins) {
                covers_parameter(
                    &effects.writes_through_parameters,
                    parameter,
                    field,
                    UndeclaredReferenceWrite,
                )?;
            }
            for &relation in relations {
                require(
                    effects.writes.contains(&FieldUse { relation, field }),
                    UndeclaredWrite,
                )?;
                require(
                    matches!(
                        s.relation(relation)?.source,
                        RelationSource::Stored | RelationSource::Occurrences { .. }
                    ),
                    InvalidRelationShape,
                )?;
            }
        } else {
            for &relation in relations {
                require(
                    effects.reads.relations.contains(&relation)
                        && effects.reads.fields.contains(&FieldUse { relation, field }),
                    UndeclaredRead,
                )?;
            }
            if reference {
                for parameter in origins(value.provenance.origins) {
                    covers_parameter(
                        &effects.reads.through_parameters,
                        parameter,
                        field,
                        UndeclaredRead,
                    )?;
                }
            }
        }
        Ok(())
    }

    fn binding_read(&self, value: &Value, row: TypeId) -> Check {
        let s = self.schema();
        self.read_row(row)?;
        require(
            value.provenance.origins != 0 && value.provenance.origins & UNBOUND == 0,
            UndeclaredRead,
        )?;
        for parameter in origins(value.provenance.origins) {
            let states = s.states_for(self.body.id);
            if states.is_empty() {
                require(
                    s.parameter_binding(self.body.id, parameter, value.ty)?
                        .is_some(),
                    UndeclaredRead,
                )?;
            } else {
                s.charge(states.len())?;
                for state in states {
                    let input = state.get(&parameter).ok_or(UnknownParameter(parameter))?;
                    require(
                        self.body.function.effects.reads.inputs.contains(input),
                        UndeclaredRead,
                    )?;
                }
            }
        }
        Ok(())
    }

    /// A derived event or request belongs to at most one stored row.
    fn owner(&self, owner: &Option<ValueId>) -> Check {
        let Some(owner) = owner else { return Ok(()) };
        require(
            matches!(
                self.ty(*owner)?,
                TypeDef::Reference {
                    kind: RefKind::RowRef { .. }
                }
            ),
            OperandType,
        )
    }

    fn run_query(&self, query: QueryId, arguments: &[ValueId], cardinality: &Cardinality) -> Check {
        self.query_arguments(query, arguments)?;
        self.cardinality(
            self.schema().strict_query(query)?.output.row_type,
            cardinality,
        )
    }

    fn query_arguments(&self, query: QueryId, arguments: &[ValueId]) -> Check {
        let def = self.schema().strict_query(query)?;
        self.schema().charge_scan(def.parameters.len())?;
        let params: Vec<_> = def
            .parameters
            .iter()
            .filter(|p| p.source == ParameterSource::Caller)
            .map(|p| p.ty)
            .collect();
        self.arguments(arguments, &params, FunctionSignature)?;
        require(
            self.body.function.effects.reads.queries.contains(&query),
            UndeclaredRead,
        )
    }

    fn cardinality(&self, row: TypeId, cardinality: &Cardinality) -> Check {
        match cardinality {
            Cardinality::Many => self.result(&TypeDef::Array { element: row }),
            Cardinality::OptionalRow => self.optional_result(row),
        }
    }

    fn instance_bindings(
        &self,
        bindings: &PlanTable<InputId, ValueId>,
        id: SubPlanUseId,
        sub: &SubPlanUse,
    ) -> Check {
        let captures = self.schema().plan.interface.verb_captures.get(&id);
        if let Some(captures) = captures {
            require(
                captures.keys().all(|input| bindings.contains_key(input)),
                InvalidBinding,
            )?;
        }
        let mut filled = PlanKeys::new();
        for (&input, &value) in bindings {
            match sub.target {
                SubPlanTarget::Reference { interface } => {
                    let field = self
                        .schema()
                        .interface(interface)?
                        .inputs
                        .get(&ExportFieldId(input.0))
                        .ok_or(UnknownInput(input))?;
                    if let Some(capture) = captures.and_then(|m| m.get(&input)) {
                        self.typed(value, self.schema().input(capture.input)?.ty)?;
                    } else {
                        self.field_value(value, &field.ty)?;
                    }
                }
                SubPlanTarget::Plan { hash } => {
                    let remote = self.schema().imported(hash)?;
                    let expected = remote.inputs.get(&input).ok_or(UnknownInput(input))?;
                    let ty = self.value(value)?.ty;
                    if let TypeDef::Record { fields } = self.schema().ty(ty)?
                        && let Some(row) = remote.list_input(input)
                    {
                        let relation = self.schema().first_rows(fields, remote, row)?;
                        require(filled.insert(relation), InvalidBinding)?;
                    } else {
                        self.schema().export_type(ty, remote, expected.ty)?;
                    }
                }
            }
        }
        Ok(())
    }
}

impl InstructionCheck<'_, '_, '_> {
    /// RULING-PENDING(LABEL-95) Versions and offsets are reads through the
    /// same authenticated reference and require its declared effect.
    pub(super) fn member_range(&self, args: &[ValueId]) -> Check {
        self.handler_only()?;
        require(matches!(args.len(), 2 | 3), OperandType)?;
        for id in args {
            self.operand(*id, &TypeDef::Number)?;
        }
        let TypeDef::Record { fields } = self.outcome()? else {
            return Err(ResultType);
        };
        require(
            fields.len() == 2
                && (0..2).all(|i| {
                    fields.get(&i).is_some_and(|f| {
                        !f.optional
                            && f.requires_integrity.is_none()
                            && matches!(self.schema().ty(f.ty), Ok(TypeDef::Number))
                    })
                }),
            ResultType,
        )
    }
    pub(super) fn text_field(&self, op: LibraryOpId, args: &[ValueId]) -> Check<u128> {
        let s = self.schema();
        let (first, rest) = args.split_first().ok_or(OperandType)?;
        let value = self.value(*first)?;
        let (row, field, writable) = match *s.reference(value.ty)? {
            RefKind::FieldRef { row_type, field } => (row_type, field, false),
            RefKind::Writable { row_type, field } => (row_type, field, true),
            _ => return Err(InvalidReferenceKind),
        };
        let relations = s.relations_for(row)?;
        require(!relations.is_empty(), InvalidRelationShape)?;
        for id in relations {
            require(
                s.relation(*id)?
                    .fields
                    .get(&field)
                    .is_some_and(|f| f.storage == StorageClass::CollaborativeText),
                InvalidRelationShape,
            )?;
        }
        self.field_access(value, row, field, false)?;
        let record = |ty: &TypeDef, types: &[TypeDef]| -> Check {
            let TypeDef::Record { fields } = ty else {
                return Err(OperandType);
            };
            require(fields.len() == types.len(), OperandType)?;
            for (i, t) in types.iter().enumerate() {
                let f = fields.get(&(i as u32)).ok_or(OperandType)?;
                require(
                    !f.optional && f.requires_integrity.is_none() && s.ty(f.ty)? == t,
                    OperandType,
                )?;
            }
            Ok(())
        };
        match (op, rest) {
            (LibraryOpId::TEXT_VERSION, []) => self.result(&TypeDef::Number)?,
            (LibraryOpId::TEXT_ANCHORS, []) => {
                let TypeDef::Map { key, value } = self.outcome()? else {
                    return Err(ResultType);
                };
                require(
                    s.ty(*key)? == &TypeDef::String && s.ty(*value)? == &TypeDef::Number,
                    ResultType,
                )?;
            }
            (LibraryOpId::TEXT_APPLY, [changes]) => {
                self.handler_only()?;
                require(writable, InvalidReferenceKind)?;
                self.field_access(value, row, field, true)?;
                let TypeDef::Array { element } = self.ty(*changes)? else {
                    return Err(OperandType);
                };
                record(
                    s.ty(*element)?,
                    &[TypeDef::Number, TypeDef::String, TypeDef::Number],
                )?;
                self.result(&TypeDef::String)?;
            }
            (LibraryOpId::TEXT_ANCHOR, [_] | [_, _])
            | (LibraryOpId::TEXT_RANGE, [_, _] | [_, _, _]) => {
                self.handler_only()?;
                for id in rest {
                    self.operand(*id, &TypeDef::Number)?;
                }
                let n = if op == LibraryOpId::TEXT_RANGE { 2 } else { 1 };
                record(self.outcome()?, &[TypeDef::Number, TypeDef::Number][..n])?;
            }
            _ => return Err(OperandType),
        }
        Ok(0)
    }
}
