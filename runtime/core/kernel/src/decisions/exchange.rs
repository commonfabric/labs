//! Clause-local rewrites for the module template grammar in §4.3.6.

use super::{Atom, IntegrityAtom, Label};

/// The complete matched claim is the key for an unscoped transformation.
/// @spec 08-10-validation-at-boundaries.md §8.10.3 witness_key_for_required_match sha256:30722690b56544653cdbf962482325c1ca483116cf2d3d4e8149b86c9115d1d6
pub fn witness_key_for_required_match<'a>(
    required: &[super::super::Operation],
    atom: &'a IntegrityAtom,
) -> Option<&'a super::super::TransformedBy> {
    let IntegrityAtom::TransformedBy(witness) = atom else {
        return None;
    };
    (!required.is_empty()
        && witness.chain.len() <= super::super::INPUT_WITNESS_MAX_DEPTH + 1
        && witness.chain.starts_with(required))
    .then_some(witness)
}

/// Retains each transformation common to every confidential input, one claim per chain.
/// @spec 08-09-runtime-label-propagation.md §8.9.3 derive_transformed_label sha256:d8706ce08c3b56a3ccccce20a330440f57da4cb8058e53fb003abb09f0ac985a
pub fn derive_transformed_label(inputs: &[Label], identity: &super::super::Operation) -> Label {
    let mut result = Label::default();
    if let Some((first, rest)) = inputs.split_first() {
        result.integrity = super::join_integrity(&first.integrity, &first.integrity);
        for input in rest {
            result.integrity = super::join_integrity(&result.integrity, &input.integrity);
        }
    }
    result.confidentiality = inputs
        .iter()
        .flat_map(|input| input.confidentiality.iter().cloned())
        .collect();
    super::super::sort_unique(&mut result.confidentiality);
    let mut confidential = inputs.iter().filter(|l| !l.confidentiality.is_empty());
    let mut mint = |tail: &[super::super::Operation]| {
        let mut chain = vec![identity.clone()];
        chain.extend_from_slice(tail);
        result
            .integrity
            .push(IntegrityAtom::TransformedBy(super::super::TransformedBy {
                chain,
            }));
    };
    mint(&[]);
    if let Some(first) = confidential.next() {
        for atom in &first.integrity {
            if let IntegrityAtom::TransformedBy(w) = atom
                && !w.chain.is_empty()
                && w.chain.len() <= super::super::INPUT_WITNESS_MAX_DEPTH
                && confidential
                    .clone()
                    .all(|other| other.integrity.contains(atom))
            {
                mint(&w.chain);
            }
        }
    }
    super::super::sort_unique(&mut result.integrity);
    result
}

/// Each binding is one postcondition for the exact policy alternative being examined.
/// @spec 04-label-representation.md §4.3.4 match_rule_with_bindings sha256:cdb2b106f651165d4c4cfea41c817ec2bcde806914c7081537ee3a5e9ca8fa61
fn match_rule_with_bindings(
    rule: &super::super::ExchangeRule,
    reference: &super::super::PolicyRef,
    integrity: &[IntegrityAtom],
    facts: &[Atom],
) -> Vec<Option<Atom>> {
    match rule {
        super::super::ExchangeRule::Reader => facts
            .iter()
            .filter_map(|fact| match fact {
                Atom::SpaceReader { space, principal }
                    if *space == reference.space && !principal.is_empty() =>
                {
                    Some(Some(Atom::User(principal.clone())))
                }
                _ => None,
            })
            .collect(),
        super::super::ExchangeRule::Transform { required, to_seal } => {
            let local = required.iter().enumerate().all(|(i, op)| match op {
                super::super::Operation::Verified {
                    code_hash,
                    operation,
                } => code_hash == &reference.module && !operation.is_empty(),
                super::super::Operation::CustodySeal => i > 0 && i + 1 == required.len(),
            });
            if local
                && integrity
                    .iter()
                    .any(|a| witness_key_for_required_match(required, a).is_some())
            {
                vec![to_seal.then_some(Atom::CustodySeal)]
            } else {
                vec![]
            }
        }
    }
}

/// An empty postcondition removes only the matched alternative.
/// @spec 04-label-representation.md §4.4.5 applyExchangeRule sha256:bd802d37b0ba26bfbcc77d3f1a439f0c103826b02f679d3fb7e47fda3217f462
fn apply_exchange_rule(
    label: &mut Label,
    clause: usize,
    alternative: usize,
    post: Option<Atom>,
) -> bool {
    let choices = &mut label.confidentiality[clause];
    if let Some(atom) = post {
        if choices.contains(&atom) {
            return false;
        }
        choices.push(atom);
    } else {
        choices.remove(alternative);
        if choices.is_empty() {
            label.confidentiality.remove(clause);
        }
    }
    true
}

/// Resolves every selected record before firing. Failure never returns an intermediate label.
/// @spec 04-label-representation.md §4.4.5 evaluateExchangeRules sha256:bf9e01771ae03eaf9409398edab5fb2131f8c2b4e54caaef5e86c7483bcfd124
pub fn evaluate_exchange_rules(
    label: &Label,
    facts: &[Atom],
    policies: &[super::super::ModulePolicy],
    fuel: usize,
) -> Result<Label, super::super::ExchangeFailure> {
    let resolve = |reference: &super::super::PolicyRef| {
        let mut records = policies.iter().filter(|p| &p.reference == reference);
        records
            .next()
            .filter(|p| !p.rules.is_empty() && records.next().is_none())
            .ok_or(super::super::ExchangeFailure::Unresolved)
    };
    for atom in label.confidentiality.iter().flatten() {
        if let Atom::ModulePolicy(reference) = atom {
            resolve(reference)?;
        }
    }
    let mut result = label.clone();
    let mut remaining = fuel.min(super::super::DEFAULT_EXCHANGE_FUEL);
    loop {
        let mut changed = false;
        for i in (0..result.confidentiality.len()).rev() {
            for j in (0..result.confidentiality[i].len()).rev() {
                let Atom::ModulePolicy(reference) = &result.confidentiality[i][j] else {
                    continue;
                };
                let record = resolve(reference)?;
                let mut dropped = false;
                for rule in &record.rules {
                    for post in
                        match_rule_with_bindings(rule, &record.reference, &label.integrity, facts)
                    {
                        dropped = post.is_none();
                        if apply_exchange_rule(&mut result, i, j, post) {
                            remaining = remaining
                                .checked_sub(1)
                                .ok_or(super::super::ExchangeFailure::Exhausted)?;
                            changed = true;
                        }
                    }
                    if dropped {
                        break;
                    }
                }
            }
            if let Some(clause) = result.confidentiality.get_mut(i) {
                super::super::sort_unique(clause);
            }
        }
        if !changed {
            return Ok(result);
        }
    }
}

/// The closed operation grammar permits no extra integrity preservation.
/// @spec 08-07-transformation-rules.md §8.7.2 verify_endorsed_transformation sha256:44729ae3f12fe25ee3cd0d06f337620c7c2213af92a3ac19d7a2af91ee13da80
pub fn verify_endorsed_transformation(
    registry: &[[u8; 32]],
    measured: &[u8; 32],
    declared: &[u8; 32],
) -> bool {
    declared == measured && registry.contains(measured)
}
