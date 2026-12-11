//! Stateless adapter to the kernel's static subset of declared policies.

use commonfabric_core_kernel::{
    DeclaredPolicy, FactoredLabel, FlowVerdict, Label, LabelExpr, check_flows as decide,
};

use super::{
    Error, Result, reply,
    wire::{Reader, Writer},
};

const MAX_POLICIES: usize = 256;
const MAX_PAIRS: usize = 256;
const MAX_TERMS: usize = 256;
const MAX_DEPTH: usize = 16;
const MAX_REFERENCED_POLICY_BYTES: usize = 4 * 1024 * 1024;

struct Policy {
    id: u32,
    label: Option<FactoredLabel>,
    size: usize,
}

/// Classifies source and destination expressions over kernel declarations.
pub fn check_flows(bytes: &[u8]) -> Vec<u8> {
    reply(check(bytes))
}

fn check(bytes: &[u8]) -> Result<Writer> {
    let mut input = Reader::new(bytes)?;
    let count = input.count(MAX_POLICIES, 5)?;
    let mut policies: Vec<Policy> = Vec::with_capacity(count);
    for _ in 0..count {
        let id = input.u32()?;
        if policies.last().is_some_and(|last| last.id >= id) {
            return Err(Error::Encoding);
        }
        let (label, size) = match input.byte()? {
            0 => (None, 0),
            1 => {
                let (label, size): (Label, _) = input.policy()?;
                (
                    Some(FactoredLabel::try_from(label).map_err(|_| Error::Label)?),
                    size,
                )
            }
            _ => return Err(Error::Encoding),
        };
        policies.push(Policy { id, label, size });
    }
    let declared: Vec<_> = policies
        .iter()
        .map(|policy| match &policy.label {
            None => DeclaredPolicy::Runtime,
            Some(label) => DeclaredPolicy::FactoredConfidentialityOnly(label),
        })
        .collect();

    let count = input.count(MAX_PAIRS, 2)?;
    let mut decoder = Expressions {
        policies: &policies,
        policy_budget: MAX_REFERENCED_POLICY_BYTES,
    };
    let terms = (0..count * 2)
        .map(|_| {
            let mut terms = Vec::new();
            let mut remaining = MAX_TERMS;
            decoder.expression(&mut input, 0, &mut remaining, &mut terms)?;
            Ok(terms)
        })
        .collect::<Result<Vec<_>>>()?;
    input.finish()?;
    let joined: Vec<_> = terms.iter().map(|terms| LabelExpr::Join(terms)).collect();
    let pairs: Vec<_> = joined
        .chunks_exact(2)
        .map(|pair| (&pair[0], &pair[1]))
        .collect();
    let verdicts = decide(&declared, &pairs).map_err(|error| Error::UnknownPolicy(error.0))?;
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

struct Expressions<'a> {
    policies: &'a [Policy],
    policy_budget: usize,
}

impl Expressions<'_> {
    /// Flattens joins in encounter order, as the kernel does when resolving leaves.
    fn expression(
        &mut self,
        input: &mut Reader<'_>,
        depth: usize,
        remaining: &mut usize,
        terms: &mut Vec<LabelExpr<'static>>,
    ) -> Result<()> {
        if depth > MAX_DEPTH {
            return Err(Error::Limit);
        }
        *remaining = remaining.checked_sub(1).ok_or(Error::Limit)?;
        let term = match input.byte()? {
            0 => LabelExpr::Declared(self.policy_index(input.u32()?)?),
            1 => LabelExpr::Param(input.u32()?),
            2 => LabelExpr::Field(input.u32()?, input.u32()?),
            3 => LabelExpr::Existence(input.u32()?),
            4 => LabelExpr::Context(input.u32()?),
            5 => {
                let count = input.count(*remaining, 1)?;
                for _ in 0..count {
                    self.expression(input, depth + 1, remaining, terms)?;
                }
                return Ok(());
            }
            6 => LabelExpr::Dynamic,
            _ => return Err(Error::Encoding),
        };
        terms.push(term);
        Ok(())
    }

    /// Translates a plan-local identifier into the kernel's dense policy index.
    fn policy_index(&mut self, id: u32) -> Result<u32> {
        let index = self
            .policies
            .binary_search_by_key(&id, |policy| policy.id)
            .map_err(|_| Error::UnknownPolicy(id))?;
        self.policy_budget = self
            .policy_budget
            .checked_sub(self.policies[index].size)
            .ok_or(Error::Limit)?;
        Ok(index as u32)
    }
}
