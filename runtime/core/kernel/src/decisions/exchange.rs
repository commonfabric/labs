//! Clause-local rewrites for the module template grammar in §4.3.6.

use super::{Atom, Confidentiality, IntegrityAtom, Label};

/// The complete matched claim is the key for an unscoped transformation.
/// @spec 08-10-validation-at-boundaries.md §8.10.3 witnessKeyForRequiredMatch sha256:339a1284f4cf6f4cd7a77b98fc30d93cf4291a7b9daecadf762ec17f7a512465
pub fn witness_key_for_required_match<'a>(
    required: &[super::super::Operation],
    atom: &'a IntegrityAtom,
) -> Option<&'a super::super::TransformedBy> {
    let IntegrityAtom::TransformedBy(witness) = atom else {
        return None;
    };
    if required.is_empty() || witness.chain.len() > super::super::INPUT_WITNESS_MAX_DEPTH + 1 {
        return None;
    }
    if witness.chain.starts_with(required) {
        Some(witness)
    } else {
        None
    }
}

/// Retains each transformation common to every confidential input, one claim per chain.
/// @spec 08-09-runtime-label-propagation.md §8.9.3 deriveTransformedLabel sha256:da3a425e6bdf2177c224fe5ebfe2c8827e891f96d1bd9b9e4b7baecbdcb10edb
pub fn derive_transformed_label(inputs: &[Label], identity: &super::super::Operation) -> Label {
    let mut integrity = common_integrity(inputs);
    let confidentiality = input_confidentiality(inputs);
    integrity.push(transformation(identity, &[]));
    if let Some(i) = first_confidential(inputs) {
        let rest = &inputs[i + 1..];
        for atom in &inputs[i].integrity {
            if let IntegrityAtom::TransformedBy(w) = atom
                && !w.chain.is_empty()
                && w.chain.len() <= super::super::INPUT_WITNESS_MAX_DEPTH
                && rest
                    .iter()
                    .all(|other| other.confidentiality.is_empty() || other.integrity.contains(atom))
            {
                integrity.push(transformation(identity, &w.chain));
            }
        }
    }
    super::super::sort_unique(&mut integrity);
    Label {
        confidentiality,
        integrity,
    }
}

fn common_integrity(inputs: &[Label]) -> Vec<IntegrityAtom> {
    let mut common = Vec::new();
    if let Some((first, rest)) = inputs.split_first() {
        common = super::join_integrity(&first.integrity, &first.integrity);
        for input in rest {
            common = super::join_integrity(&common, &input.integrity);
        }
    }
    common
}

fn input_confidentiality(inputs: &[Label]) -> Confidentiality {
    let mut clauses = Vec::new();
    for input in inputs {
        clauses.extend_from_slice(&input.confidentiality);
    }
    super::super::sort_unique(&mut clauses);
    clauses
}

fn first_confidential(inputs: &[Label]) -> Option<usize> {
    for (i, input) in inputs.iter().enumerate() {
        if !input.confidentiality.is_empty() {
            return Some(i);
        }
    }
    None
}

fn transformation(
    identity: &super::super::Operation,
    tail: &[super::super::Operation],
) -> IntegrityAtom {
    let mut chain = vec![identity.clone()];
    chain.extend_from_slice(tail);
    IntegrityAtom::TransformedBy(super::super::TransformedBy { chain })
}

/// Each binding is one postcondition for the exact policy alternative being examined.
/// @spec 04-label-representation.md §4.3.4 matchRuleWithBindings sha256:d015b959d7f330ea04bbea6d70b01a2f4a588ced64ac96749650927b81e377d2
fn match_rule_with_bindings(
    rule: &super::super::ExchangeRule,
    reference: &super::super::PolicyRef,
    integrity: &[IntegrityAtom],
    facts: &[Atom],
) -> Vec<Option<Atom>> {
    let mut matches = Vec::new();
    match rule {
        super::super::ExchangeRule::Reader => {
            for fact in facts {
                if let Atom::SpaceReader { space, principal } = fact
                    && *space == reference.space
                    && !principal.is_empty()
                {
                    matches.push(Some(Atom::User(principal.clone())));
                }
            }
        }
        super::super::ExchangeRule::Transform { required, to_seal } => {
            for (i, op) in required.iter().enumerate() {
                let local = match op {
                    super::super::Operation::Verified {
                        code_hash,
                        operation,
                    } => code_hash == &reference.module && !operation.is_empty(),
                    super::super::Operation::CustodySeal => i > 0 && i + 1 == required.len(),
                };
                if !local {
                    return matches;
                }
            }
            if integrity
                .iter()
                .any(|claim| witness_key_for_required_match(required, claim).is_some())
            {
                matches.push(if *to_seal {
                    Some(Atom::CustodySeal)
                } else {
                    None
                });
            }
        }
    }
    matches
}

/// Removes each clause whose every alternative is released, and leaves the
/// others as they are, so that a release never takes away a reader (§4.4.5).
/// Each removed clause consumes one unit.
/// @spec 04-label-representation.md §4.4.5 releaseClauses sha256:e6fc3edc7d85138ec2f9629fdfb556f612b91b8eb45c969c10ff0d1a2171b516
fn release_clauses(
    label: &mut Label,
    integrity: &[IntegrityAtom],
    facts: &[Atom],
    policies: &[super::super::ModulePolicy],
    mut remaining: usize,
) -> Result<usize, super::super::ExchangeFailure> {
    // Visit clauses in reverse so a removal cannot shift an unvisited position.
    let mut i = label.confidentiality.len();
    while i > 0 {
        i -= 1;
        if clause_released(&label.confidentiality[i], integrity, facts, policies)? {
            label.confidentiality.remove(i);
            remaining = remaining
                .checked_sub(1)
                .ok_or(super::super::ExchangeFailure::Exhausted)?;
        }
    }
    Ok(remaining)
}

/// An empty clause has nothing to release.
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
        let record =
            resolve(policies, reference).ok_or(super::super::ExchangeFailure::Unresolved)?;
        if !record_releases(record, integrity, facts) {
            return Ok(false);
        }
    }
    Ok(!clause.is_empty())
}

/// Only a transformation without a seal has an empty confidentiality postcondition.
fn is_release(rule: &super::super::ExchangeRule) -> bool {
    match rule {
        super::super::ExchangeRule::Transform { to_seal, .. } => !*to_seal,
        super::super::ExchangeRule::Reader => false,
    }
}

/// An empty postcondition releases the alternative that its rule matched.
fn record_releases(
    record: &super::super::ModulePolicy,
    integrity: &[IntegrityAtom],
    facts: &[Atom],
) -> bool {
    for rule in &record.rules {
        if is_release(rule) {
            let posts = match_rule_with_bindings(rule, &record.reference, integrity, facts);
            if posts.iter().any(|post| post.is_none()) {
                return true;
            }
        }
    }
    false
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
    if !label.confidentiality.iter().all(|clause| {
        clause.iter().all(|atom| match atom {
            Atom::ModulePolicy(reference) => resolve(policies, reference).is_some(),
            _ => true,
        })
    }) {
        return Err(super::super::ExchangeFailure::Unresolved);
    }
    let remaining = fuel.min(super::super::DEFAULT_EXCHANGE_FUEL);
    apply_passes(label.clone(), &label.integrity, facts, policies, remaining)
}

fn apply_passes(
    mut result: Label,
    integrity: &[IntegrityAtom],
    facts: &[Atom],
    policies: &[super::super::ModulePolicy],
    mut remaining: usize,
) -> Result<Label, super::super::ExchangeFailure> {
    loop {
        // Each change consumes exactly one unit, including the last available unit.
        let before = remaining;
        remaining = apply_pass(&mut result, integrity, facts, policies, remaining)?;
        if remaining == before {
            return Ok(result);
        }
    }
}

fn resolve<'a>(
    policies: &'a [super::super::ModulePolicy],
    reference: &super::super::PolicyRef,
) -> Option<&'a super::super::ModulePolicy> {
    let mut found = None;
    for (i, policy) in policies.iter().enumerate() {
        if &policy.reference == reference {
            if policy.rules.is_empty() || found.is_some() {
                return None;
            }
            found = Some(i);
        }
    }
    match found {
        Some(i) => Some(&policies[i]),
        None => None,
    }
}

fn apply_pass(
    result: &mut Label,
    integrity: &[IntegrityAtom],
    facts: &[Atom],
    policies: &[super::super::ModulePolicy],
    mut remaining: usize,
) -> Result<usize, super::super::ExchangeFailure> {
    remaining = release_clauses(result, integrity, facts, policies, remaining)?;
    let mut i = result.confidentiality.len();
    while i > 0 {
        i -= 1;
        remaining = apply_clause(result, i, integrity, facts, policies, remaining)?;
    }
    Ok(remaining)
}

fn apply_clause(
    result: &mut Label,
    i: usize,
    integrity: &[IntegrityAtom],
    facts: &[Atom],
    policies: &[super::super::ModulePolicy],
    mut remaining: usize,
) -> Result<usize, super::super::ExchangeFailure> {
    let mut j = result.confidentiality[i].len();
    while j > 0 {
        j -= 1;
        if let Atom::ModulePolicy(reference) = &result.confidentiality[i][j] {
            let record =
                resolve(policies, reference).ok_or(super::super::ExchangeFailure::Unresolved)?;
            remaining = apply_record(result, i, record, integrity, facts, remaining)?;
        }
    }
    super::super::sort_unique(&mut result.confidentiality[i]);
    Ok(remaining)
}

fn apply_record(
    result: &mut Label,
    i: usize,
    record: &super::super::ModulePolicy,
    integrity: &[IntegrityAtom],
    facts: &[Atom],
    mut remaining: usize,
) -> Result<usize, super::super::ExchangeFailure> {
    for rule in &record.rules {
        if !is_release(rule) {
            let posts = match_rule_with_bindings(rule, &record.reference, integrity, facts);
            remaining = apply_posts(result, i, posts, remaining)?;
        }
    }
    Ok(remaining)
}

fn apply_posts(
    result: &mut Label,
    i: usize,
    posts: Vec<Option<Atom>>,
    mut remaining: usize,
) -> Result<usize, super::super::ExchangeFailure> {
    for post in posts {
        // A release here belongs to a clause that keeps another alternative.
        if let Some(atom) = post
            && apply_exchange_rule(result, i, atom)
        {
            remaining = remaining
                .checked_sub(1)
                .ok_or(super::super::ExchangeFailure::Exhausted)?;
        }
    }
    Ok(remaining)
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
