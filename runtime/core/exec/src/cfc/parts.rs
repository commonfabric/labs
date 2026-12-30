//! Decides the policies of a part of a page for the viewer of the page.

use super::{
    AtomParameter, Clearance, LabelDictionary, Refusal, Session, TimedLabel, World, atom_kind, ir,
};
use crate::{Datum, Value, runtime::Versioned};
use commonfabric_core_kernel::{IntegrityPattern, Label};
use std::collections::BTreeSet;

type Floors = ir::PlanTable<ir::PolicyId, Vec<IntegrityPattern>>;

/// Takes the one term out of a list of one.
pub fn unwrap_singleton(mut expr: &ir::IntegrityExpr) -> &ir::IntegrityExpr {
    while let ir::IntegrityExpr::All { terms } | ir::IntegrityExpr::Any { terms } = expr {
        let [term] = terms.as_slice() else { break };
        expr = term;
    }
    expr
}

/// Binds the integrity that a policy requires to the principal `name`. The
/// kernel requires every pattern of the list, so the only expressions that the
/// list can state are an atom and a conjunction of atoms.
pub fn integrity_floor(
    expr: &ir::IntegrityExpr,
    name: &str,
) -> Result<Vec<IntegrityPattern>, Refusal> {
    use ir::IntegrityExpr as Expr;
    if matches!(expr, Expr::None) {
        return Ok(Vec::new());
    }
    let expr = unwrap_singleton(expr);
    let terms = match expr {
        Expr::Atom { .. } => std::slice::from_ref(expr),
        Expr::All { terms } if !terms.is_empty() => terms.as_slice(),
        _ => return Err(Refusal::Refused),
    };
    let text = |value: &ir::Text| match std::str::from_utf8(value.index_key()) {
        Ok(text) if !text.is_empty() => Ok(text.to_owned()),
        _ => Err(Refusal::Refused),
    };
    let mut floor = Vec::with_capacity(terms.len());
    for term in terms {
        let Expr::Atom { atom } = unwrap_singleton(term) else {
            return Err(Refusal::Refused);
        };
        let [parameter] = atom.parameters.as_slice() else {
            return Err(Refusal::Refused);
        };
        if !atom.guards.is_empty() || !atom.evidence.is_empty() {
            return Err(Refusal::Refused);
        }
        if atom.kind == atom_kind::POLICY_CERTIFIED {
            let AtomParameter::Text { value } = parameter else {
                return Err(Refusal::Refused);
            };
            floor.push(IntegrityPattern::PolicyCertified {
                policy_id: Some(text(value)?),
                enforcer: None,
            });
            continue;
        }
        let subject = match parameter {
            AtomParameter::Context {
                value: ir::ContextValue::Principal,
            } => name.to_owned(),
            AtomParameter::Principal { value } => text(value)?,
            _ => return Err(Refusal::Refused),
        };
        floor.push(match atom.kind {
            atom_kind::REPRESENTS_PRINCIPAL => IntegrityPattern::RepresentsPrincipal { subject },
            atom_kind::AUTHORED_BY => IntegrityPattern::AuthoredBy {
                sender: Some(subject),
                message_id: None,
            },
            atom_kind::AUTHORED_FOR => IntegrityPattern::AuthoredFor { principal: subject },
            _ => return Err(Refusal::Refused),
        });
    }
    Ok(floor)
}

/// Returns true if each value that a page gives to an input of `part` has the
/// integrity that the input requires, by the floors of the part (§8.10.3,
/// `08-10-validation-at-boundaries.md`).
pub fn meets_requirements(
    part: &ir::ExecutablePlan,
    floors: &ir::PlanTable<ir::PolicyId, Clearance>,
    inputs: &ir::PlanTable<ir::InputId, Datum>,
    labels: &LabelDictionary,
) -> bool {
    let met = inputs.iter().all(|(id, value)| {
        let required = part.inputs.get(id).and_then(|i| i.requires_integrity);
        required.is_none_or(|policy| {
            floors
                .get(&policy)
                .is_some_and(|floor| labels.satisfies_integrity_id(floor, &value.label) == Ok(true))
        })
    });
    if !met {
        // Only the diagnosis needs it. The part shows nothing.
        super::Cause::Integrity.refused();
    }
    met
}

impl Session {
    fn name(&self) -> std::borrow::Cow<'_, str> {
        let Value::Principal(name) = &*self.principal.value else {
            unreachable!()
        };
        String::from_utf8_lossy(name.index_key())
    }

    /// The integrity that each policy of `plan` requires of a value.
    pub(crate) fn floors(&self, plan: &ir::ExecutablePlan) -> Result<Floors, Refusal> {
        let name = self.name();
        let mut floors = Floors::new();
        for (&id, def) in &plan.policies {
            let floor = integrity_floor(&def.integrity, &name)?;
            if !floor.is_empty() {
                floors.insert(id, floor);
            }
        }
        Ok(floors)
    }
}

/// The policies of one part, resolved for the viewer of its page. Each program
/// numbers its own policies, so a number says nothing about another program's.
pub struct PartPolicies {
    ceilings: Versioned<ir::PlanTable<ir::PolicyId, TimedLabel>>,
    floors: Versioned<ir::PlanTable<ir::PolicyId, Clearance>>,
}

impl PartPolicies {
    /// Leaves out what does not resolve. A read, a function or a sink that
    /// needs it is then refused. A module policy names the space of its part,
    /// so it resolves only with `space`.
    pub fn new(
        part: &ir::ExecutablePlan,
        session: &Session,
        space: Option<[u8; 32]>,
        labels: &mut LabelDictionary,
    ) -> Self {
        let name = session.name();
        let mut ceilings = ir::PlanTable::new();
        let mut floors = ir::PlanTable::new();
        for (&id, def) in &part.policies {
            // A sink checks only a floor that is there, so a policy without its
            // floor must have no ceiling either.
            let Ok(floor) = integrity_floor(&def.integrity, &name) else {
                continue;
            };
            if !floor.is_empty() {
                floors.insert(id, session.clearance.requiring(&floor));
            }
            let source = space.map(|space| (part, space));
            let readers =
                super::readers(&def.confidentiality, &name, &ir::PlanTable::new(), source);
            let ceiling = readers.ok().and_then(|confidentiality| {
                let label = Label {
                    confidentiality,
                    integrity: vec![],
                };
                labels.intern(label).ok()
            });
            ceilings.extend(ceiling.map(|label| (id, label)));
        }
        Self {
            ceilings: ceilings.into_iter().collect(),
            floors: floors.into_iter().collect(),
        }
    }

    /// The integrity that each policy requires. A policy that requires none, or
    /// whose requirement does not resolve, has no entry.
    pub fn floors(&self) -> &ir::PlanTable<ir::PolicyId, Clearance> {
        &self.floors
    }

    /// The declared label of a field of this part, including the floor of
    /// its relation, as for a column in the browser's world.
    pub fn field_label(
        &self,
        part: &ir::ExecutablePlan,
        binding: &ir::FieldUse,
        labels: &mut LabelDictionary,
    ) -> Option<TimedLabel> {
        let relation = part.relations.get(&binding.relation)?;
        let field = relation.fields.get(&binding.field)?;
        let public = labels.public();
        let get = |id: Option<ir::PolicyId>| match id {
            None => Some(&public),
            Some(id) => self.ceilings.get(&id),
        };
        let floor = get(relation.policies.declared_floor)?;
        super::join(labels, floor, get(field.floor)?).ok()
    }

    /// The declared labels of the fields that a person or a tab has in this part.
    /// A text control compares its text with the label of the field that it edits.
    /// A field whose policy does not resolve has no entry.
    pub fn editor_labels(
        &self,
        part: &ir::ExecutablePlan,
        labels: &mut LabelDictionary,
    ) -> Versioned<ir::PlanTable<(ir::RelationId, ir::FieldId), TimedLabel>> {
        let mut declared = ir::PlanTable::new();
        let own = |(_, def): &(_, &ir::RelationDef)| def.scope != ir::Scope::PerSpace;
        for (&relation, def) in part.relations.iter().filter(own) {
            for &field in def.fields.keys() {
                let label = self.field_label(part, &ir::FieldUse { relation, field }, labels);
                declared.extend(label.map(|label| ((relation, field), label)));
            }
        }
        declared.into_iter().collect()
    }

    /// Gives these policies to the world in which the part runs.
    pub fn enter(&self, world: &mut World) {
        world.policies = self.ceilings.clone();
        world.integrity = self.floors.clone();
    }

    /// Labels the lists that the page does not pass to the part, as `resolve` does
    /// for a page. Each program numbers its own lists, so the label that the page
    /// has under such a number can belong to another list. A list whose policy does
    /// not resolve gets no label, and a read of it is then refused.
    pub fn label_own_lists(
        &self,
        part: &ir::ExecutablePlan,
        passed: &BTreeSet<ir::RelationId>,
        world: &mut World,
        labels: &LabelDictionary,
    ) {
        let public = labels.public();
        let get = |policy: Option<ir::PolicyId>| match policy {
            Some(policy) => self.ceilings.get(&policy),
            None => Some(&public),
        };
        for (&relation, def) in &part.relations {
            if passed.contains(&relation) && world.existence.contains_key(&relation) {
                continue;
            }
            let policies = &def.policies;
            let existence = get(policies.existence);
            // PLAN-87 binds the default membership ceiling to the collection floor.
            let ceiling = match policies.write_ceiling {
                None if policies.existence == policies.declared_floor => existence,
                ceiling => get(ceiling),
            };
            if let (Some(existence), Some(ceiling)) = (existence, ceiling) {
                if world.existence.get(&relation) != Some(existence) {
                    world.existence.insert(relation, existence.clone());
                }
                world.existence_ceilings.insert(relation, ceiling.clone());
            } else {
                world.existence.remove(&relation);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use commonfabric_core_kernel::{Atom, MemoPosition, make_principal};
    use ir::{ContextValue, IntegrityExpr, PolicyAtom, PolicyId};

    #[test]
    fn integrity_floors_preserve_each_required_atom() {
        let term = |kind| IntegrityExpr::Atom {
            atom: PolicyAtom {
                kind,
                parameters: vec![AtomParameter::Context {
                    value: ContextValue::Principal,
                }],
                guards: Default::default(),
                evidence: Default::default(),
            },
        };
        let terms = vec![
            term(atom_kind::AUTHORED_BY),
            term(atom_kind::AUTHORED_FOR),
            term(atom_kind::REPRESENTS_PRINCIPAL),
        ];
        assert_eq!(
            integrity_floor(
                &IntegrityExpr::All {
                    terms: terms.clone()
                },
                "viewer"
            )
            .unwrap(),
            vec![
                IntegrityPattern::AuthoredBy {
                    sender: Some("viewer".into()),
                    message_id: None
                },
                IntegrityPattern::AuthoredFor {
                    principal: "viewer".into()
                },
                IntegrityPattern::RepresentsPrincipal {
                    subject: "viewer".into()
                }
            ]
        );
        let wrapped = |term| IntegrityExpr::Any {
            terms: vec![IntegrityExpr::All { terms: vec![term] }],
        };
        for term in &terms {
            assert_eq!(
                integrity_floor(&wrapped(term.clone()), "viewer").unwrap(),
                integrity_floor(term, "viewer").unwrap()
            );
        }
        let conjunction = IntegrityExpr::All {
            terms: terms.iter().cloned().map(wrapped).collect(),
        };
        assert_eq!(
            integrity_floor(&wrapped(conjunction), "viewer").unwrap(),
            integrity_floor(
                &IntegrityExpr::All {
                    terms: terms.clone()
                },
                "viewer"
            )
            .unwrap()
        );
        assert!(integrity_floor(&wrapped(IntegrityExpr::None), "viewer").is_err());
        assert!(integrity_floor(&wrapped(IntegrityExpr::Any { terms }), "viewer").is_err());
        assert!(integrity_floor(&IntegrityExpr::All { terms: vec![] }, "viewer").is_err());
        assert!(integrity_floor(&IntegrityExpr::Any { terms: vec![] }, "viewer").is_err());
    }

    #[test]
    fn certification_floors_require_one_named_policy() {
        let certified = |parameters| IntegrityExpr::Atom {
            atom: PolicyAtom {
                kind: atom_kind::POLICY_CERTIFIED,
                parameters,
                guards: Default::default(),
                evidence: Default::default(),
            },
        };
        let policy = AtomParameter::Text {
            value: "review".into(),
        };
        assert_eq!(
            integrity_floor(&certified(vec![policy.clone()]), "viewer").unwrap(),
            vec![IntegrityPattern::PolicyCertified {
                policy_id: Some("review".into()),
                enforcer: None,
            }]
        );
        for invalid in [
            vec![],
            vec![AtomParameter::Text { value: "".into() }],
            vec![AtomParameter::Principal {
                value: "review".into(),
            }],
            vec![policy.clone(), policy],
        ] {
            assert!(integrity_floor(&certified(invalid), "viewer").is_err());
        }
    }

    fn viewer(labels: &LabelDictionary) -> Session {
        let user = [Atom::User("viewer".into())];
        Session::authenticated(
            "viewer".into(),
            labels.public(),
            Clearance::new(
                &make_principal(0, &user),
                &[],
                MemoPosition::default(),
                None,
            ),
            Vec::new(),
            Vec::new(),
            0,
        )
    }

    /// A part with three policies. The floor of the last one does not resolve.
    fn part() -> ir::ExecutablePlan {
        let required = |kind| IntegrityExpr::Atom {
            atom: PolicyAtom {
                kind,
                parameters: vec![AtomParameter::Context {
                    value: ContextValue::Principal,
                }],
                guards: Default::default(),
                evidence: Default::default(),
            },
        };
        let integrity = [
            IntegrityExpr::None,
            required(atom_kind::AUTHORED_BY),
            required(atom_kind::USER),
        ];
        let mut part = crate::browser_fixture::fixture();
        part.policies = (0..)
            .map(PolicyId)
            .zip(integrity.map(|integrity| ir::PolicyDef {
                confidentiality: ir::Confidentiality {
                    clauses: Default::default(),
                },
                integrity,
                authorship: None,
                represented_principal: None,
                authorized_writers: None,
            }))
            .collect();
        part
    }

    #[test]
    fn a_part_has_no_ceiling_for_a_policy_whose_floor_does_not_resolve() {
        let part = part();
        let mut labels = LabelDictionary::new();
        let session = viewer(&labels);
        let own = PartPolicies::new(&part, &session, Some([7; 32]), &mut labels);
        let mut world = World::default();
        own.enter(&mut world);
        assert!(world.policies.keys().eq([&PolicyId(0), &PolicyId(1)]));
        assert!(world.integrity.keys().eq([&PolicyId(1)]));
    }

    #[test]
    fn a_part_labels_the_fields_of_a_person_or_tab_whose_policy_resolves() {
        let mut labels = LabelDictionary::new();
        let session = viewer(&labels);
        for (scope, floor, labeled) in [
            (ir::Scope::PerUser, None, true),
            (ir::Scope::PerUser, Some(PolicyId(1)), true),
            (ir::Scope::PerSession, Some(PolicyId(1)), true),
            (ir::Scope::PerUser, Some(PolicyId(2)), false),
            (ir::Scope::PerSpace, None, false),
        ] {
            let mut part = part();
            let (&relation, def) = part.relations.iter_mut().next().unwrap();
            def.scope = scope;
            def.policies.declared_floor = None;
            let (&field, column) = def.fields.iter_mut().next().unwrap();
            column.floor = floor;
            let own = PartPolicies::new(&part, &session, Some([7; 32]), &mut labels);
            let binding = ir::FieldUse { relation, field };
            let declared = own.field_label(&part, &binding, &mut labels);
            let given = own.editor_labels(&part, &mut labels);
            assert_eq!(
                given.get(&(relation, field)),
                declared.as_ref().filter(|_| labeled),
                "{scope:?} {floor:?}"
            );
            assert_eq!(given.contains_key(&(relation, field)), labeled);
        }
    }
}
