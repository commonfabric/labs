//! Kernel flow checks shared by label derivations and write ceilings.

use commonfabric_core_kernel as kernel;

use super::{reasons::*, *};

pub(super) struct Flows<'a> {
    labels: &'a [(PolicyId, Option<StaticLabel>)],
    policies: Vec<kernel::DeclaredPolicy<'a>>,
}

#[derive(Default)]
pub(super) struct Join {
    policies: Vec<PolicyId>,
    runtime: bool,
    integrity: bool,
}

impl Schema<'_> {
    pub fn static_flows(&mut self) -> Check<VerifiedLabels> {
        // Plan tables iterate in key order. The same position indexes both
        // the work estimates and the policies passed to the kernel.
        let mut labels = Vec::with_capacity(self.plan.policies.len());
        for (&id, policy) in &self.plan.policies {
            labels.push((id, static_label(policy)));
        }
        let mut policies = Vec::with_capacity(labels.len());
        for (_, label) in &labels {
            policies.push(match label {
                None => kernel::DeclaredPolicy::Runtime,
                Some(label) => kernel::DeclaredPolicy::ConfidentialityOnly(&label.value),
            });
        }
        let flows = Flows {
            labels: &labels,
            policies,
        };
        let verified = self.derivations(&flows)?;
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
            let mut source = Join::default();
            for expression in [
                Some(value),
                self.plan
                    .labels
                    .get(&LabelTarget::SinkDestination { site: site.clone() }),
                self.plan
                    .labels
                    .get(&LabelTarget::SinkBranch { site: site.clone() }),
            ] {
                source.expression(expression, self);
            }
            if source.runtime {
                continue;
            }
            for ceiling in ceilings {
                let mut destination = Join::default();
                destination.policy(ceiling);
                flows.check(self, &source, &destination)?;
            }
        }
        Ok(verified)
    }
}

impl Join {
    pub fn policy(&mut self, id: PolicyId) {
        self.policies.push(id);
    }

    pub fn expression(&mut self, expression: Option<&LabelExpr>, schema: &Schema<'_>) {
        match expression {
            Some(LabelExpr::Declared { policy }) => {
                self.integrity |= schema.plan.policies[policy].integrity != IntegrityExpr::None;
                self.policy(*policy);
            }
            Some(LabelExpr::Join { terms }) => {
                for term in terms {
                    self.expression(Some(term), schema);
                }
            }
            _ => self.runtime = true,
        }
    }
}

impl Flows<'_> {
    fn index(&self, id: PolicyId) -> usize {
        self.labels
            .binary_search_by_key(&id, |entry| entry.0)
            .expect("verified policy")
    }

    fn lower(&self, join: &Join) -> (Vec<kernel::LabelExpr<'static>>, usize) {
        let mut terms = Vec::with_capacity(join.policies.len());
        let mut work = 0_usize;
        for policy in &join.policies {
            let index = self.index(*policy);
            if let Some(label) = &self.labels[index].1 {
                work = work.saturating_add(label.work);
            }
            terms.push(kernel::LabelExpr::Declared(index as u32));
        }
        (terms, work)
    }

    fn check(&self, schema: &Schema<'_>, source: &Join, destination: &Join) -> Check<bool> {
        schema.charge(1 + source.policies.len() + destination.policies.len())?;
        let (source, source_work) = self.lower(source);
        let (destination, destination_work) = self.lower(destination);
        schema.charge(
            source_work
                .saturating_add(1)
                .saturating_mul(destination_work.saturating_add(1)),
        )?;
        let pair = (
            kernel::LabelExpr::Join(&source),
            kernel::LabelExpr::Join(&destination),
        );
        let verdict = kernel::check_flows(&self.policies, &[(&pair.0, &pair.1)])
            .map_err(|_| InvalidPolicy)?;
        require(verdict != [kernel::FlowVerdict::Refused], UnderivableFlow)?;
        Ok(verdict == [kernel::FlowVerdict::Allowed])
    }

    pub fn derive(
        &self,
        schema: &Schema<'_>,
        source: &mut Join,
        expression: &LabelExpr,
    ) -> Check<bool> {
        let mut destination = Join::default();
        destination.expression(Some(expression), schema);
        // CORE-99 cannot certify an integrity witness. A declaration that
        // asserts one needs evidence the static checker cannot supply.
        require(!destination.integrity, UnderivableFlow)?;
        if destination.runtime {
            return Ok(false);
        }
        // One runtime contributor makes the full pair NotStatic. Check the
        // fixed contributors independently so a known refusal still rejects.
        source.policies.retain(|id| {
            let fixed = self.labels[self.index(*id)].1.is_some();
            source.runtime |= !fixed;
            fixed
        });
        Ok(self.check(schema, source, &destination)? && !source.runtime)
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
    let mut confidentiality = Vec::new();
    for clause in &policy.confidentiality.clauses {
        work += 1;
        let mut alternatives = Vec::new();
        for atom in &clause.alternatives {
            if let Some((kind, source)) = atom.caveat() {
                work += 1 + kind.len() + source.len();
                alternatives.push(kernel::Atom::caveat(kind, source)?);
                continue;
            }
            let [AtomParameter::Principal { value }] = atom.parameters.as_slice() else {
                return None;
            };
            if !atom.guards.is_empty() || !atom.evidence.is_empty() {
                return None;
            }
            let name = std::str::from_utf8(value.index_key()).ok()?;
            work += 1 + name.len();
            alternatives.push(match atom.kind {
                atom_kind::USER => kernel::Atom::User(name.into()),
                atom_kind::SERVICE => kernel::Atom::Service(name.into()),
                atom_kind::DISPLAYABLE_TO_USER => kernel::Atom::DisplayableToUser(name.into()),
                _ => return None,
            });
        }
        confidentiality.push(alternatives);
    }
    Some(StaticLabel {
        value: kernel::Label {
            confidentiality,
            integrity: vec![],
        },
        work,
    })
}
