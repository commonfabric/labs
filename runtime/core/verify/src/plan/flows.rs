//! Admission of sink flows whose source and write ceiling are declared in the plan.

use commonfabric_core_kernel as kernel;

use super::{PlanRejection::*, *};

impl Schema<'_> {
    pub fn static_flows(&self) -> Check {
        let mut indexes = BTreeMap::new();
        let mut labels = Vec::new();
        for (&id, policy) in &self.plan.policies {
            indexes.insert(id, labels.len() as u32);
            labels.push(static_label(policy));
        }
        let policies: Vec<_> = labels
            .iter()
            .map(|label| {
                label
                    .as_ref()
                    .map_or(kernel::DeclaredPolicy::Runtime, |label| {
                        kernel::DeclaredPolicy::ConfidentialityOnly(&label.value)
                    })
            })
            .collect();
        for (target, value) in &self.plan.labels {
            let LabelTarget::SinkValue { site } = target else {
                continue;
            };
            let body = &self.function(site.function)?.body;
            let Operation::RowCreate { relation, .. } = sections::instruction_site(body, site)?
            else {
                continue;
            };
            let relation = self.relation(*relation)?;
            self.charge(1 + relation.fields.len())?;
            let ceilings = relation.policies.write_ceiling.into_iter().chain(
                relation
                    .fields
                    .values()
                    .filter_map(|field| field.write_ceiling),
            );
            let mut sources = Vec::new();
            let mut work = 0_usize;
            for expression in [
                Some(value),
                self.plan
                    .labels
                    .get(&LabelTarget::SinkDestination { site: site.clone() }),
                self.plan
                    .labels
                    .get(&LabelTarget::SinkBranch { site: site.clone() }),
            ] {
                let Some(expression) = expression else {
                    sources.push(kernel::LabelExpr::Dynamic);
                    continue;
                };
                let mut pending = vec![expression];
                while let Some(expression) = pending.pop() {
                    self.charge(1)?;
                    match expression {
                        LabelExpr::Declared { policy } => {
                            let index = indexes[policy];
                            if let Some(label) = &labels[index as usize] {
                                work = work.saturating_add(label.work);
                            }
                            sources.push(kernel::LabelExpr::Declared(index));
                        }
                        LabelExpr::Join { terms } => pending.extend(terms),
                        _ => sources.push(kernel::LabelExpr::Dynamic),
                    }
                }
            }
            let source = kernel::LabelExpr::Join(&sources);
            for ceiling in ceilings {
                let index = indexes[&ceiling];
                let destination = kernel::LabelExpr::Declared(index);
                let destination_work = labels[index as usize]
                    .as_ref()
                    .map_or(0, |label| label.work);
                self.charge(sources.len() + work.saturating_mul(1 + destination_work))?;
                let verdict = kernel::check_flows(&policies, &[(&source, &destination)])
                    .map_err(|_| InvalidPolicy)?;
                require(verdict != [kernel::FlowVerdict::Refused], UnderivableFlow)?;
            }
        }
        Ok(())
    }
}

struct StaticLabel {
    value: kernel::Label,
    work: usize,
}

fn static_label(policy: &PolicyDef) -> Option<StaticLabel> {
    if policy.integrity != IntegrityExpr::None
        || policy.authorship.is_some()
        || policy.represented_principal.is_some()
        || policy.authorized_writers.is_some()
    {
        return None;
    }
    let mut work = 0;
    let confidentiality = policy
        .confidentiality
        .clauses
        .iter()
        .map(|clause| {
            work += 1;
            clause
                .alternatives
                .iter()
                .map(|atom| {
                    // The bootstrap profile assigns tag zero to the User atom.
                    let (0, [AtomParameter::Principal { value }], true, true) = (
                        atom.kind,
                        atom.parameters.as_slice(),
                        atom.guards.is_empty(),
                        atom.evidence.is_empty(),
                    ) else {
                        return None;
                    };
                    let units = value.to_utf16();
                    work += 1 + units.len();
                    String::from_utf16(&units).ok().map(kernel::Atom::User)
                })
                .collect::<Option<Vec<_>>>()
        })
        .collect::<Option<Vec<_>>>()?;
    Some(StaticLabel {
        value: kernel::Label {
            confidentiality,
            integrity: vec![],
        },
        work,
    })
}
