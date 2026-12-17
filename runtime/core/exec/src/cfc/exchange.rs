//! Binds the installed template table to the authenticated space.

use super::{Atom, Refusal, ir};
use commonfabric_core_kernel::{ExchangeRule, ModulePolicy, Operation, PolicyRef};

fn text(value: &ir::Text) -> Result<String, Refusal> {
    std::str::from_utf8(value.index_key())
        .map(str::to_owned)
        .map_err(|_| Refusal::Refused)
}

pub(super) fn reference(
    plan: &ir::ExecutablePlan,
    atom: &ir::PolicyAtom,
    space: Option<[u8; 32]>,
) -> Result<Atom, Refusal> {
    let (module, symbol, digest) = atom.module_reference().ok_or(Refusal::Refused)?;
    let record = plan
        .interface
        .module_policies
        .get(digest)
        .ok_or(Refusal::Refused)?;
    if &record.module != module || &record.symbol != symbol {
        return Err(Refusal::Refused);
    }
    Ok(Atom::ModulePolicy(Box::new(PolicyRef {
        module: *module,
        symbol: text(symbol)?,
        digest: *digest,
        space: space.ok_or(Refusal::Refused)?,
    })))
}

pub(super) fn records(
    plan: &ir::ExecutablePlan,
    space: Option<[u8; 32]>,
) -> Result<Vec<ModulePolicy>, Refusal> {
    let mut records = vec![];
    for (digest, policy) in &plan.interface.module_policies {
        if policy.digest() != Some(*digest) {
            return Err(Refusal::Refused);
        }
        let mut rules: Vec<_> = policy.rules.iter().collect();
        ir::stable_sort_by(&mut rules, |a, b| a.name.cmp(&b.name));
        let mut bound = vec![];
        for rule in rules {
            bound.push(match &rule.guard {
                ir::ExchangeGuard::Reader { .. } => ExchangeRule::Reader,
                ir::ExchangeGuard::Transformation { chain, to_seal } => {
                    let mut required = vec![];
                    for step in chain {
                        required.push(match step {
                            ir::WitnessStep::Export { symbol } => Operation::Verified {
                                code_hash: policy.module,
                                operation: text(symbol)?,
                            },
                            ir::WitnessStep::CustodySeal => Operation::CustodySeal,
                        });
                    }
                    ExchangeRule::Transform {
                        required,
                        to_seal: *to_seal,
                    }
                }
            });
        }
        records.push(ModulePolicy {
            reference: PolicyRef {
                module: policy.module,
                symbol: text(&policy.symbol)?,
                digest: *digest,
                space: space.ok_or(Refusal::Refused)?,
            },
            rules: bound,
        });
    }
    Ok(records)
}

/// Resolves one authenticated subject's HasRole facts (LABEL-110, §4.9.3,
/// §18.4.5). The kernel applies the installed rules to each alternative.
/// Facts belong to the clearance and never enter the stored label.
#[cfg(not(target_arch = "wasm32"))]
pub fn reader_fact(
    space: [u8; 32],
    principal: &str,
    role: Option<commonfabric_core_store::schema::Role>,
) -> Option<Atom> {
    (role.is_some_and(|r| r.can_read()) && !principal.is_empty()).then(|| Atom::SpaceReader {
        space,
        principal: principal.to_owned(),
    })
}
