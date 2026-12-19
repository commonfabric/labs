//! Checks reference writes against the concrete relations bound at installation.

use std::collections::BTreeMap;

use commonfabric_core_ir::plan::*;
use commonfabric_core_kernel::{decisions::authorize_write, ref_writes::Writer};

use crate::{PlanRejection, VerifiedPlan};

/// The concrete destination of an installed input within its owner's plan.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Target {
    Row(RelationId),
    Field(RelationId, FieldId),
}

/// Checks every handler against the destination of each writable input.
/// Whole-plan verification has already traced operations through calls and
/// checked the parameter effect summaries. Relation bindings select the
/// owner's field policy even when several relations share one row type.
/// This check establishes declarations only. Live grants are checked at commit.
pub fn verify_ref_writes(
    verified: &VerifiedPlan<'_>,
    targets: &BTreeMap<InputId, Target>,
) -> Result<(), PlanRejection> {
    use crate::plan::diagnostics::*;

    let plan = verified.executable();
    let artifact = verified.hash().0;
    for (&id, handler) in &plan.handlers {
        let writer = Writer {
            artifact,
            symbol: id.0,
        };
        let body = &plan.functions[handler.function.0 as usize];
        if handler.effects.writes_through_parameters != body.effects.writes_through_parameters {
            return Err(UndeclaredReferenceWrite);
        }
        for (parameter, fields) in &handler.effects.writes_through_parameters {
            if fields.is_empty() {
                continue;
            }
            let input_id = handler.state.get(parameter).ok_or(InvalidBinding)?;
            let input = &plan.inputs[input_id];
            let target = *targets.get(input_id).ok_or(InvalidBinding)?;
            let TypeDef::Reference { kind } = &plan.types[input.ty.0 as usize] else {
                return Err(InvalidReferenceKind);
            };
            // The base verifier checks each field against the type and the input's
            // writes. Binding must preserve both the row type and the precise slot.
            let (target, row) = match (target, kind) {
                (Target::Row(id), RefKind::RowRef { row_type }) => (id, row_type),
                (Target::Field(id, slot), RefKind::Writable { row_type, field })
                    if slot == *field =>
                {
                    (id, row_type)
                }
                _ => return Err(InvalidBinding),
            };
            let relation = plan.relations.get(&target).ok_or(UnknownRelation(target))?;
            if relation.row_type != *row
                || !matches!(
                    relation.source,
                    RelationSource::Stored | RelationSource::Occurrences { .. }
                )
            {
                return Err(InvalidBinding);
            }
            for &field in fields {
                let writers = relation
                    .fields
                    .get(&field)
                    .ok_or(UnknownField(field))?
                    .write_ceiling
                    .and_then(|id| plan.policies[&id].authorized_writers.as_ref())
                    .ok_or(InvalidPolicy)?;
                if !declares_writer(writers, writer) {
                    return Err(InvalidPolicy);
                }
            }
        }
    }
    Ok(())
}

/// Resolves a verified plan's local handler IDs in its own artifact.
fn declares_writer(writers: &Confidentiality, writer: Writer) -> bool {
    writers.clauses.iter().any(|clause| {
        clause
            .alternatives
            .iter()
            .any(|a| matches!(a.kind, atom_kind::HANDLER | atom_kind::REVIEWED_HANDLER))
    }) && writers.clauses.iter().all(|clause| {
        clause.alternatives.iter().any(|atom| {
            if matches!(
                atom.kind,
                atom_kind::OWNER_PRINCIPAL | atom_kind::UI_ACTION | atom_kind::ADD_INTEGRITY
            ) {
                return true;
            }
            let [AtomParameter::Int { value }] = atom.parameters.as_slice() else {
                return false;
            };
            let Ok(symbol) = u32::try_from(*value) else {
                return false;
            };
            matches!(atom.kind, atom_kind::HANDLER | atom_kind::REVIEWED_HANDLER)
                && authorize_write(&writer, &[Writer { symbol, ..writer }])
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{BOOTSTRAP_EXECUTION_PROFILE, verify_plan};

    const FIELD: FieldId = FieldId(7);
    const INPUT: InputId = InputId(8);
    const PARAM: ParameterId = ParameterId(1);
    const TARGET: RelationId = RelationId(9);
    const SLOT: Target = Target::Field(TARGET, FIELD);
    const POLICY: PolicyId = PolicyId(2);
    const HANDLER: HandlerId = HandlerId(3);

    fn plan() -> ExecutablePlan {
        let unit = TypeId(0);
        let row = TypeId(1);
        let reference = TypeId(2);
        let ty = FieldType {
            ty: unit,
            optional: false,
            requires_integrity: None,
        };
        let effects = EffectSummary {
            writes_through_parameters: PlanTable::from([(PARAM, [FIELD].into())]),
            ..Default::default()
        };
        let parameters = vec![row, reference];
        let writer = PolicyAtom {
            kind: atom_kind::HANDLER,
            parameters: vec![AtomParameter::Int {
                value: HANDLER.0.into(),
            }],
            evidence: Default::default(),
            guards: Default::default(),
        };
        ExecutablePlan {
            header: Header {
                format_version: 1,
                language_version: 1,
                execution_profile: BOOTSTRAP_EXECUTION_PROFILE,
                lineage: LineageId([0; 32]),
            },
            types: vec![
                TypeDef::Unit,
                TypeDef::Row {
                    fields: [(FIELD, ty.clone())].into(),
                },
                TypeDef::Reference {
                    kind: RefKind::Writable {
                        row_type: row,
                        field: FIELD,
                    },
                },
                TypeDef::Signature {
                    parameters: parameters.clone(),
                    result: unit,
                },
            ],
            relations: [(
                TARGET,
                RelationDef {
                    row_type: row,
                    kind: RowKind::Record,
                    scope: Scope::PerSpace,
                    source: RelationSource::Stored,
                    owner_column: None,
                    allow_skip: false,
                    policies: Default::default(),
                    indexes: Default::default(),
                    fields: [(
                        FIELD,
                        FieldDef {
                            ty,
                            nested_path: None,
                            storage: StorageClass::Column,
                            default: None,
                            floor: None,
                            write_ceiling: Some(POLICY),
                        },
                    )]
                    .into(),
                },
            )]
            .into(),
            inputs: [(
                INPUT,
                InputDef {
                    wish: None,
                    scope: None,
                    ty: reference,
                    default: None,
                    requires_integrity: None,
                    kind: InputKind::Reference {
                        reads: Default::default(),
                        writes: [FIELD].into(),
                    },
                },
            )]
            .into(),
            constants: vec![Constant::Value {
                ty: unit,
                value: Literal::Unit,
            }],
            functions: vec![Function {
                kind: FunctionKind::Handler,
                signature: TypeId(3),
                effects: effects.clone(),
                locals: vec![],
                calls: Default::default(),
                result_label: LabelExpr::Dynamic,
                body: Block {
                    parameters,
                    result: None,
                    instructions: vec![
                        Instruction {
                            result: Some(unit),
                            operation: Operation::Constant {
                                constant: ConstantId(0),
                            },
                        },
                        Instruction {
                            result: None,
                            operation: Operation::FieldSet {
                                reference: ValueId(1),
                                value: ValueId(2),
                            },
                        },
                    ],
                    exit: Exit::Return { value: None },
                },
            }],
            handlers: [(
                HANDLER,
                HandlerDef {
                    function: FunctionId(0),
                    argument_row_type: row,
                    result: unit,
                    state: [(PARAM, INPUT)].into(),
                    exported_verb: None,
                    bound: false,
                    effects,
                },
            )]
            .into(),
            policies: [(
                POLICY,
                PolicyDef {
                    confidentiality: Confidentiality {
                        clauses: Default::default(),
                    },
                    integrity: IntegrityExpr::None,
                    authorship: None,
                    represented_principal: None,
                    authorized_writers: Some(Confidentiality {
                        clauses: [PolicyClause {
                            alternatives: [writer].into(),
                        }]
                        .into(),
                    }),
                },
            )]
            .into(),
            queries: Default::default(),
            views: Default::default(),
            rules: Default::default(),
            effects: Default::default(),
            templates: Default::default(),
            sub_plans: Default::default(),
            labels: Default::default(),
            interface: Default::default(),
        }
    }

    fn check(plan: &ExecutablePlan) -> Result<(), PlanRejection> {
        verify_ref_writes(&verify_plan(plan)?, &[(INPUT, SLOT)].into())
    }

    #[test]
    fn binds_the_exact_field_and_refuses_a_missing_or_different_slot() {
        let plan = plan();
        let verified = verify_plan(&plan).unwrap();
        assert_eq!(
            verify_ref_writes(&verified, &[(INPUT, SLOT)].into()),
            Ok(())
        );
        for targets in [
            BTreeMap::new(),
            [(INPUT, Target::Row(TARGET))].into(),
            [(INPUT, Target::Field(TARGET, FieldId(8)))].into(),
        ] {
            assert_eq!(
                verify_ref_writes(&verified, &targets),
                Err(PlanRejection::InvalidBinding)
            );
        }
    }

    #[test]
    fn two_inputs_can_share_a_target_but_not_borrow_its_policy_for_another_relation() {
        let mut p = plan();
        let second = InputId(10);
        p.inputs.insert(second, p.inputs[&INPUT].clone());
        let mut other = p.handlers[&HANDLER].clone();
        other.state.insert(PARAM, second);
        p.handlers.insert(HandlerId(4), other);
        let writers = p
            .policies
            .get_mut(&POLICY)
            .unwrap()
            .authorized_writers
            .as_mut()
            .unwrap();
        let mut clause = writers.clauses.first().unwrap().clone();
        writers.clauses.remove(&clause);
        let mut atom = clause.alternatives.first().unwrap().clone();
        atom.parameters = vec![AtomParameter::Int { value: 4 }];
        clause.alternatives.insert(atom);
        writers.clauses.insert(clause);

        let mut restricted = p.relations[&TARGET].clone();
        restricted.fields.get_mut(&FIELD).unwrap().write_ceiling = None;
        let other = RelationId(2);
        p.relations.insert(other, restricted);
        let verified = verify_plan(&p).unwrap();
        let mut bindings = [(INPUT, SLOT), (second, SLOT)].into();
        assert_eq!(verify_ref_writes(&verified, &bindings), Ok(()));
        bindings.insert(second, Target::Field(other, FIELD));
        assert_eq!(
            verify_ref_writes(&verified, &bindings),
            Err(PlanRejection::InvalidPolicy)
        );
    }

    #[test]
    fn a_write_must_be_declared_on_the_input_and_handler() {
        let mut p = plan();
        p.inputs.get_mut(&INPUT).unwrap().kind = InputKind::Reference {
            reads: [FIELD].into(),
            writes: Default::default(),
        };
        assert_eq!(check(&p), Err(PlanRejection::UndeclaredReferenceWrite));
        let mut p = plan();
        p.handlers
            .get_mut(&HANDLER)
            .unwrap()
            .effects
            .writes_through_parameters
            .clear();
        assert_eq!(check(&p), Err(PlanRejection::UndeclaredReferenceWrite));
        p.functions[0].effects.writes_through_parameters.clear();
        assert_eq!(check(&p), Err(PlanRejection::UndeclaredReferenceWrite));
    }

    #[test]
    fn a_read_only_field_reference_cannot_be_declared_writable() {
        let mut p = plan();
        p.types[2] = TypeDef::Reference {
            kind: RefKind::FieldRef {
                row_type: TypeId(1),
                field: FIELD,
            },
        };
        assert_eq!(check(&p), Err(PlanRejection::InvalidReferenceKind));
    }

    #[test]
    fn the_bound_field_must_name_this_handler() {
        let mut p = plan();
        p.handlers
            .insert(HandlerId(4), p.handlers[&HANDLER].clone());
        assert_eq!(check(&p), Err(PlanRejection::InvalidPolicy));
        p.handlers.remove(&HandlerId(4));
        p.policies.get_mut(&POLICY).unwrap().authorized_writers = None;
        assert_eq!(check(&p), Err(PlanRejection::InvalidPolicy));
        let mut p = plan();
        p.relations
            .get_mut(&TARGET)
            .unwrap()
            .fields
            .get_mut(&FIELD)
            .unwrap()
            .write_ceiling = None;
        assert_eq!(check(&p), Err(PlanRejection::InvalidPolicy));
    }
}
