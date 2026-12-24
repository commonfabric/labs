//! Decides the policies of a part of a page for the viewer of the page.

use super::{AtomParameter, Clearance, LabelDictionary, Refusal, Session, atom_kind, ir};
use crate::{Datum, Value};
use commonfabric_core_kernel::IntegrityPattern;
#[cfg(not(target_arch = "wasm32"))]
use {
    super::TimedLabel,
    crate::{World, runtime::Versioned},
    commonfabric_core_kernel::Label,
};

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
/// integrity that the input requires (§8.10.3), by the floors of the part.
pub fn meets_requirements(
    part: &ir::ExecutablePlan,
    floors: &ir::PlanTable<ir::PolicyId, Clearance>,
    inputs: &ir::PlanTable<ir::InputId, Datum>,
    labels: &LabelDictionary,
) -> bool {
    inputs.iter().all(|(id, value)| {
        let required = part.inputs.get(id).and_then(|i| i.requires_integrity);
        required.is_none_or(|policy| {
            floors
                .get(&policy)
                .is_some_and(|floor| labels.satisfies_integrity_id(floor, &value.label) == Ok(true))
        })
    })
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
#[cfg(not(target_arch = "wasm32"))]
pub struct PartPolicies {
    ceilings: Versioned<ir::PlanTable<ir::PolicyId, TimedLabel>>,
    floors: Versioned<ir::PlanTable<ir::PolicyId, Clearance>>,
}

#[cfg(not(target_arch = "wasm32"))]
impl PartPolicies {
    /// Leaves out what does not resolve. A read, a function or a sink that
    /// needs it is then refused.
    pub fn new(
        part: &ir::ExecutablePlan,
        session: &Session,
        space: [u8; 32],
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
            let readers = super::space_readers(part, &def.confidentiality, &name, space);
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

    pub fn floors(&self) -> &ir::PlanTable<ir::PolicyId, Clearance> {
        &self.floors
    }

    /// Gives these policies to the world in which the part runs.
    pub fn enter(&self, world: &mut World) {
        world.policies = self.ceilings.clone();
        world.integrity = self.floors.clone();
    }
}
