//! Clause-local rewrites for the module template grammar in §4.3.6.

use super::{Atom, IntegrityAtom, Label};

/// The complete matched claim is the key for an unscoped transformation.
/// @spec 08-10-validation-at-boundaries.md §8.10.3 witnessKeyForRequiredMatch sha256:339a1284f4cf6f4cd7a77b98fc30d93cf4291a7b9daecadf762ec17f7a512465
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
/// @spec 08-09-runtime-label-propagation.md §8.9.3 deriveTransformedLabel sha256:da3a425e6bdf2177c224fe5ebfe2c8827e891f96d1bd9b9e4b7baecbdcb10edb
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
/// @spec 04-label-representation.md §4.3.4 matchRuleWithBindings sha256:d015b959d7f330ea04bbea6d70b01a2f4a588ced64ac96749650927b81e377d2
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

fn resolve<'a>(
    policies: &'a [super::super::ModulePolicy],
    reference: &super::super::PolicyRef,
) -> Result<&'a super::super::ModulePolicy, super::super::ExchangeFailure> {
    let mut records = policies.iter().filter(|p| &p.reference == reference);
    records
        .next()
        .filter(|p| !p.rules.is_empty() && records.next().is_none())
        .ok_or(super::super::ExchangeFailure::Unresolved)
}

/// Only a transformation without a seal has an empty confidentiality postcondition.
fn is_release(rule: &super::super::ExchangeRule) -> bool {
    matches!(
        rule,
        super::super::ExchangeRule::Transform { to_seal: false, .. }
    )
}

/// Whether every alternative of the clause is released: a rule of its policy
/// matches and has an empty postcondition. An empty clause has nothing to release.
fn clause_released(
    clause: &[Atom],
    integrity: &[IntegrityAtom],
    facts: &[Atom],
    policies: &[super::super::ModulePolicy],
) -> Result<bool, super::super::ExchangeFailure> {
    for atom in clause {
        let Atom::ModulePolicy(reference) = atom else {
            return Ok(false);
        };
        let record = resolve(policies, reference)?;
        let released = record
            .rules
            .iter()
            .filter(|rule| is_release(rule))
            .any(|rule| {
                match_rule_with_bindings(rule, reference, integrity, facts).contains(&None)
            });
        if !released {
            return Ok(false);
        }
    }
    Ok(!clause.is_empty())
}

/// Removes each clause whose every alternative is released, and leaves the
/// others as they are, so that a release never takes away a reader (§4.4.5).
/// Each removed clause consumes one unit.
/// @spec 04-label-representation.md §4.4.5 releaseClauses sha256:e6fc3edc7d85138ec2f9629fdfb556f612b91b8eb45c969c10ff0d1a2171b516
fn release_clauses(
    label: &mut Label,
    facts: &[Atom],
    policies: &[super::super::ModulePolicy],
    remaining: &mut usize,
) -> Result<(), super::super::ExchangeFailure> {
    for i in (0..label.confidentiality.len()).rev() {
        if clause_released(&label.confidentiality[i], &label.integrity, facts, policies)? {
            label.confidentiality.remove(i);
            spend(remaining)?;
        }
    }
    Ok(())
}

fn spend(remaining: &mut usize) -> Result<(), super::super::ExchangeFailure> {
    *remaining = remaining
        .checked_sub(1)
        .ok_or(super::super::ExchangeFailure::Exhausted)?;
    Ok(())
}

/// Adds one alternative to the clause. Returns whether the clause changed.
/// @spec 04-label-representation.md §4.4.5 applyExchangeRule sha256:bc13625c84f2f0be1867c3da79653a8e5b4ac7b666aa649df5a2cd60f1ce1017
fn apply_exchange_rule(label: &mut Label, clause: usize, atom: Atom) -> bool {
    let choices = &mut label.confidentiality[clause];
    if choices.contains(&atom) {
        return false;
    }
    choices.push(atom);
    true
}

/// Resolves every selected record before firing. Each pass releases clauses first
/// and then adds alternatives. Failure never returns an intermediate label.
/// @spec 04-label-representation.md §4.4.5 evaluateExchangeRules sha256:2293d29f1911667e2793e444fb178d2c5e8c63b9b1904ee7032847e75873ff4a
pub fn evaluate_exchange_rules(
    label: &Label,
    facts: &[Atom],
    policies: &[super::super::ModulePolicy],
    fuel: usize,
) -> Result<Label, super::super::ExchangeFailure> {
    for atom in label.confidentiality.iter().flatten() {
        if let Atom::ModulePolicy(reference) = atom {
            resolve(policies, reference)?;
        }
    }
    let mut result = label.clone();
    let mut remaining = fuel.min(super::super::DEFAULT_EXCHANGE_FUEL);
    loop {
        release_clauses(&mut result, facts, policies, &mut remaining)?;
        let mut changed = false;
        for i in 0..result.confidentiality.len() {
            for j in (0..result.confidentiality[i].len()).rev() {
                let Atom::ModulePolicy(reference) = &result.confidentiality[i][j] else {
                    continue;
                };
                let record = resolve(policies, reference)?;
                for rule in record.rules.iter().filter(|rule| !is_release(rule)) {
                    let posts =
                        match_rule_with_bindings(rule, &record.reference, &label.integrity, facts);
                    for atom in posts.into_iter().flatten() {
                        if apply_exchange_rule(&mut result, i, atom) {
                            spend(&mut remaining)?;
                            changed = true;
                        }
                    }
                }
            }
            super::super::sort_unique(&mut result.confidentiality[i]);
        }
        if !changed {
            return Ok(result);
        }
    }
}

/// The closed operation grammar permits no extra integrity preservation.
/// @spec 08-07-transformation-rules.md §8.7.2 verifyEndorsedTransformation sha256:a4aa6826803f4fd409bc9280a8f841d71b7bef3f787ba89832a80084704a2da7
pub fn verify_endorsed_transformation(
    registry: &[[u8; 32]],
    measured: &[u8; 32],
    declared: &[u8; 32],
) -> bool {
    declared == measured && registry.contains(measured)
}
