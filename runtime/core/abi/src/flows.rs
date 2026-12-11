//! Lowers portable plan declarations for the kernel's static flow check.

use std::collections::BTreeMap;

use commonfabric_core_ir::plan::{self as ir, AtomParameter, PolicyId, atom_kind};
use commonfabric_core_kernel::{
    Atom, DeclaredPolicy, FactoredLabel, FlowVerdict, Label, LabelExpr, check_flows as decide,
};

use super::{
    Error, Result, reply,
    wire::{MAX_POLICY_BYTES, Reader, Writer},
};

const MAX_FLOW_BYTES: usize = 1024 * 1024;
const MAX_POLICIES: usize = 256;
const MAX_PAIRS: usize = 256;
const MAX_TERMS: usize = 256;
const MAX_DEPTH: usize = 16;
const MAX_REFERENCED_POLICY_BYTES: usize = 4 * 1024 * 1024;

/// Classifies pairs of portable label expressions over the plan's policies.
pub fn check_flows(bytes: &[u8]) -> Vec<u8> {
    reply(check(bytes))
}

fn check(bytes: &[u8]) -> Result<Writer> {
    let payload = Reader::new(bytes)?.rest();
    if payload.len() > MAX_FLOW_BYTES {
        return Err(Error::Limit);
    }
    let ir::FlowCheck { policies, pairs } =
        ir::decode_flow_check(payload).map_err(|error| match error {
            ir::CodecError::LimitExceeded => Error::Limit,
            _ => Error::Encoding,
        })?;
    if policies.len() > MAX_POLICIES || pairs.len() > MAX_PAIRS {
        return Err(Error::Limit);
    }

    let mut labels = Vec::with_capacity(policies.len());
    let mut indices = BTreeMap::new();
    for (id, policy) in policies {
        let (label, cost) = lower_policy(policy)?;
        indices.insert(id, (labels.len() as u32, cost));
        labels.push(label);
    }
    let declared: Vec<_> = labels
        .iter()
        .map(|label| match label {
            None => DeclaredPolicy::Runtime,
            Some(label) => DeclaredPolicy::FactoredConfidentialityOnly(label),
        })
        .collect();

    let mut lowering = Expressions {
        indices: &indices,
        policy_budget: MAX_REFERENCED_POLICY_BYTES,
    };
    let terms = pairs
        .iter()
        .flat_map(|pair| [&pair.source, &pair.destination])
        .map(|expression| {
            let mut terms = Vec::new();
            let mut remaining = MAX_TERMS;
            lowering.expression(expression, 0, &mut remaining, &mut terms)?;
            Ok(terms)
        })
        .collect::<Result<Vec<_>>>()?;
    let joined: Vec<_> = terms.iter().map(|terms| LabelExpr::Join(terms)).collect();
    let pairs: Vec<_> = joined
        .chunks_exact(2)
        .map(|pair| (&pair[0], &pair[1]))
        .collect();
    let verdicts = decide(&declared, &pairs).map_err(|_| Error::Encoding)?;
    let mut output = Writer::success();
    output.len(verdicts.len())?;
    for verdict in verdicts {
        output.byte(match verdict {
            FlowVerdict::Allowed => 0,
            FlowVerdict::Refused => 1,
            FlowVerdict::NotStatic => 2,
        })?;
    }
    Ok(output)
}

fn lower_policy(policy: ir::PolicyDef) -> Result<(Option<FactoredLabel>, usize)> {
    if policy.integrity != ir::IntegrityExpr::None
        || policy.authorship.is_some()
        || policy.represented_principal.is_some()
        || policy.authorized_writers.is_some()
    {
        return Ok((None, 0));
    }

    let mut cost = 0;
    let mut confidentiality = Vec::new();
    for clause in policy.confidentiality.clauses {
        let mut alternatives = Vec::new();
        cost += 1;
        for atom in clause.alternatives {
            let Some(lowered) = lower_atom(atom)? else {
                return Ok((None, 0));
            };
            cost += 1 + match &lowered {
                Atom::User(name) | Atom::Service(name) | Atom::DisplayableToUser(name) => {
                    name.len()
                }
                _ => 8,
            };
            if cost > MAX_POLICY_BYTES {
                return Err(Error::Limit);
            }
            alternatives.push(lowered);
        }
        if cost > MAX_POLICY_BYTES {
            return Err(Error::Limit);
        }
        confidentiality.push(alternatives);
    }
    let label = FactoredLabel::try_from(Label {
        confidentiality,
        integrity: Vec::new(),
    })
    .map_err(|_| Error::Label)?;
    Ok((Some(label), cost))
}

fn lower_atom(atom: ir::PolicyAtom) -> Result<Option<Atom>> {
    if !atom.guards.is_empty() || !atom.evidence.is_empty() {
        return Ok(None);
    }
    let atom = match (atom.kind, atom.parameters.as_slice()) {
        (
            kind @ (atom_kind::USER | atom_kind::SERVICE | atom_kind::DISPLAYABLE_TO_USER),
            [AtomParameter::Principal { value }],
        ) => {
            let name = std::str::from_utf8(value.index_key()).map_err(|_| Error::Label)?;
            match kind {
                atom_kind::USER => Atom::User(name.into()),
                atom_kind::SERVICE => Atom::Service(name.into()),
                _ => Atom::DisplayableToUser(name.into()),
            }
        }
        (atom_kind::EXPIRES, [AtomParameter::Time { ticks }]) => {
            Atom::Expires((*ticks).try_into().map_err(|_| Error::Label)?)
        }
        (atom_kind::TTL, [AtomParameter::Int { value }]) => {
            Atom::Ttl((*value).try_into().map_err(|_| Error::Label)?)
        }
        _ => return Ok(None),
    };
    Ok(Some(atom))
}

struct Expressions<'a> {
    indices: &'a BTreeMap<PolicyId, (u32, usize)>,
    policy_budget: usize,
}

impl Expressions<'_> {
    /// Flattens joins in encounter order, as the kernel does when resolving leaves.
    fn expression(
        &mut self,
        expression: &ir::LabelExpr,
        depth: usize,
        remaining: &mut usize,
        terms: &mut Vec<LabelExpr<'static>>,
    ) -> Result<()> {
        if depth > MAX_DEPTH {
            return Err(Error::Limit);
        }
        *remaining = remaining.checked_sub(1).ok_or(Error::Limit)?;
        match expression {
            ir::LabelExpr::Join { terms: nested } => {
                for term in nested {
                    self.expression(term, depth + 1, remaining, terms)?;
                }
            }
            ir::LabelExpr::Declared { policy } => {
                let &(index, cost) = self
                    .indices
                    .get(policy)
                    .ok_or(Error::UnknownPolicy(policy.0))?;
                self.policy_budget = self.policy_budget.checked_sub(cost).ok_or(Error::Limit)?;
                terms.push(LabelExpr::Declared(index));
            }
            ir::LabelExpr::Param { .. }
            | ir::LabelExpr::Field { .. }
            | ir::LabelExpr::Existence { .. }
            | ir::LabelExpr::Context { .. }
            | ir::LabelExpr::Dynamic => terms.push(LabelExpr::Dynamic),
        }
        Ok(())
    }
}
