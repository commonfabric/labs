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
const FLOW_LIMITS: ir::FlowCheckLimits = ir::FlowCheckLimits {
    max_policies: 256,
    max_pairs: 256,
    max_expression_terms: 256,
    max_expression_depth: 16,
};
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
    let ir::FlowCheck { policies, pairs } = ir::decode_flow_check_with_limits(payload, FLOW_LIMITS)
        .map_err(|error| match error {
            ir::CodecError::LimitExceeded => Error::Limit,
            _ => Error::Encoding,
        })?;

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
            lowering.expression(expression, &mut terms)?;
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
        terms: &mut Vec<LabelExpr<'static>>,
    ) -> Result<()> {
        match expression {
            ir::LabelExpr::Join { terms: nested } => {
                for term in nested {
                    self.expression(term, terms)?;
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

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(payload: &[u8]) -> Vec<u8> {
        [b"CRAB\x01".as_slice(), payload].concat()
    }

    #[test]
    fn refuses_257_policies_before_reading_entries() {
        // The canonical count for 257 occupies two bytes.
        for payload in [&[0x81, 0x02][..], &[0x81, 0x02, 0xff][..]] {
            assert_eq!(check_flows(&frame(payload)), Error::Limit.reply());
        }
    }

    #[test]
    fn refuses_257_pairs_before_reading_entries() {
        // An empty policy map followed by the canonical count for 257 pairs.
        for payload in [&[0, 0x81, 0x02][..], &[0, 0x81, 0x02, 0xff][..]] {
            assert_eq!(check_flows(&frame(payload)), Error::Limit.reply());
        }
    }

    #[test]
    fn refuses_join_counts_that_exceed_the_expression_budget() {
        // Join with 256 children would have 257 nodes, including the root.
        assert_eq!(
            check_flows(&frame(&[0, 1, 5, 0x80, 0x02])),
            Error::Limit.reply()
        );
        // The root reserves two children. The first child can introduce at most
        // 253 more, even though its sibling has yet to be read.
        assert_eq!(
            check_flows(&frame(&[0, 1, 5, 2, 5, 0xfe, 0x01])),
            Error::Limit.reply()
        );
    }

    #[test]
    fn refuses_a_child_count_beyond_the_expression_depth_limit() {
        let mut payload = vec![0, 1];
        for _ in 0..=16 {
            payload.extend([5, 1]);
        }
        assert_eq!(check_flows(&frame(&payload)), Error::Limit.reply());
    }

    #[test]
    fn accepts_the_policy_pair_and_expression_limits() {
        let mut source = ir::LabelExpr::Join {
            terms: vec![ir::LabelExpr::Dynamic; 240],
        };
        for _ in 0..15 {
            source = ir::LabelExpr::Join {
                terms: vec![source],
            };
        }
        // Fifteen enclosing joins plus 241 nodes in the innermost join.
        let final_pair = ir::FlowPair {
            source: source.clone(),
            destination: source,
        };
        let mut pairs = vec![
            ir::FlowPair {
                source: ir::LabelExpr::Dynamic,
                destination: ir::LabelExpr::Dynamic,
            };
            255
        ];
        pairs.push(final_pair);
        let policies = (0..256)
            .map(|id| {
                (
                    ir::PolicyId(id),
                    ir::PolicyDef {
                        confidentiality: ir::Confidentiality {
                            clauses: Default::default(),
                        },
                        integrity: ir::IntegrityExpr::None,
                        authorship: None,
                        represented_principal: None,
                        authorized_writers: None,
                    },
                )
            })
            .collect();
        let payload = ir::encode_flow_check(&ir::FlowCheck { policies, pairs }).unwrap();
        let mut expected = b"CRAB\x01\0".to_vec();
        expected.extend(256u32.to_le_bytes());
        expected.extend([2; 256]);
        assert_eq!(check_flows(&frame(&payload)), expected);
    }
}
