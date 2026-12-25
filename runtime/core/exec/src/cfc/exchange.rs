//! Binds the installed template table to the authenticated space.

use super::{Atom, Refusal, ir};
use commonfabric_core_kernel::{ExchangeRule, ModulePolicy, Operation, PolicyRef};

fn text(value: &ir::Text) -> Result<String, Refusal> {
    std::str::from_utf8(value.index_key())
        .map(str::to_owned)
        .map_err(|_| {
            eprintln!("REF {}:{}", file!(), line!());
            Refusal::Refused
        })
}

pub(super) fn reference(
    plan: &ir::ExecutablePlan,
    atom: &ir::PolicyAtom,
    space: Option<[u8; 32]>,
) -> Result<Atom, Refusal> {
    let (module, symbol, digest) = atom.module_reference().ok_or_else(|| {
        eprintln!("REF {}:{}", file!(), line!());
        Refusal::Refused
    })?;
    let record = plan.interface.module_policies.get(digest).ok_or_else(|| {
        eprintln!("REF {}:{}", file!(), line!());
        Refusal::Refused
    })?;
    if &record.module != module || &record.symbol != symbol {
        return Err({
            eprintln!("REF {}:{}", file!(), line!());
            Refusal::Refused
        });
    }
    Ok(Atom::ModulePolicy(Box::new(PolicyRef {
        module: *module,
        symbol: text(symbol)?,
        digest: *digest,
        space: space.ok_or_else(|| {
            eprintln!("REF {}:{}", file!(), line!());
            Refusal::Refused
        })?,
    })))
}

pub fn records(
    plan: &ir::ExecutablePlan,
    space: Option<[u8; 32]>,
) -> Result<Vec<ModulePolicy>, Refusal> {
    let mut records = vec![];
    for (digest, policy) in &plan.interface.module_policies {
        if policy.digest() != Some(*digest) {
            return Err({
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::Refused
            });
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
                space: space.ok_or_else(|| {
                    eprintln!("REF {}:{}", file!(), line!());
                    Refusal::Refused
                })?,
            },
            rules: bound,
        });
    }
    Ok(records)
}

impl crate::client::BrowserPolicy {
    /// Binds a decoded delivery to its authenticated subscription. A frame
    /// inherits the space, but its membership evidence replaces the old role.
    pub(crate) fn bind_space(&mut self, space: &[u8], viewer: &str) -> Result<(), Refusal> {
        let space = space.try_into().map_err(|_| {
            eprintln!("REF {}:{}", file!(), line!());
            Refusal::Refused
        })?;
        if let Some(bound) = self.policy_space {
            return (bound == space).then_some(()).ok_or_else(|| {
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::Refused
            });
        }
        self.policy_space = Some(space);
        if let Some(fact) = reader_fact(space, viewer, self.viewer_role) {
            self.access.facts.push(fact.clone());
            self.access.display.push(fact);
        }
        Ok(())
    }
}

/// Resolves one authenticated subject's HasRole facts (LABEL-110, §4.9.3,
/// §18.4.5). The kernel applies the installed rules to each alternative.
/// Facts belong to the clearance and never enter the stored label.
pub fn reader_fact(
    space: [u8; 32],
    principal: &str,
    role: Option<commonfabric_core_store::schema::Role>,
) -> Option<Atom> {
    (role.is_some_and(|r| r >= commonfabric_core_store::schema::Role::Reader)
        && !principal.is_empty())
    .then(|| Atom::SpaceReader {
        space,
        principal: principal.to_owned(),
    })
}

#[cfg(not(target_arch = "wasm32"))]
thread_local! {
    static RELEASE_READER: std::cell::RefCell<Option<Atom>> = const { std::cell::RefCell::new(None) };
}

/// Supplies the authenticated point fact for one synchronous release check.
/// The checked policy itself carries only portable evidence.
#[cfg(not(target_arch = "wasm32"))]
pub fn with_release_reader<T>(reader: Option<Atom>, check: impl FnOnce() -> T) -> T {
    struct Restore(Option<Atom>);
    impl Drop for Restore {
        fn drop(&mut self) {
            RELEASE_READER.replace(self.0.take());
        }
    }
    let _scope = Restore(RELEASE_READER.replace(reader));
    check()
}

#[cfg(not(target_arch = "wasm32"))]
pub(super) fn release_reader(facts: &[Atom]) -> Option<Atom> {
    RELEASE_READER.with_borrow(|reader| {
        let fact @ Atom::SpaceReader { principal, .. } = reader.as_ref()? else {
            return None;
        };
        // BrowserPolicy::session appends the authenticated viewer after
        // any delegated subjects in the transport evidence.
        match facts {
            [.., Atom::User(user), Atom::DisplayableToUser(display)]
                if user == principal && display == principal =>
            {
                Some(fact.clone())
            }
            _ => None,
        }
    })
}
