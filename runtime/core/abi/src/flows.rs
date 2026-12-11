//! Canonical request codec and bounded adapter for CORE-99.

use commonfabric_core_kernel::{
    Atom, Confidentiality, DeclaredPolicy, FlowVerdict, Label, LabelExpr, check_flows as classify,
};
use serde::{Deserialize, Serialize};

pub const MAX_FLOW_REQUEST_BYTES: usize = 64 * 1024;
const VERSION: u8 = 1;
const MAX_POLICIES: usize = 128;
const MAX_PAIRS: usize = 128;
const MAX_CLAUSES: usize = 16;
const MAX_ALTERNATIVES: usize = 16;
const MAX_SUBJECT_BYTES: usize = 256;
const MAX_TERMS: usize = 16;
const MAX_SIDE_WEIGHT: usize = 256;
const MAX_COMPARISON_WORK: usize = 200_000;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Request {
    version: u8,
    policies: Vec<Policy>,
    pairs: Vec<Pair>,
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Policy {
    ConfidentialityOnly { confidentiality: Confidentiality },
    Runtime {},
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Pair {
    source: Vec<Term>,
    destination: Vec<Term>,
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Term {
    Declared { policy: u32 },
    Param { index: u32 },
    Field { relation: u32, field: u32 },
    Existence { relation: u32 },
    Context { value: u32 },
    Dynamic {},
}

impl From<Term> for LabelExpr<'_> {
    fn from(term: Term) -> Self {
        match term {
            Term::Declared { policy } => Self::Declared(policy),
            Term::Param { index } => Self::Param(index),
            Term::Field { relation, field } => Self::Field(relation, field),
            Term::Existence { relation } => Self::Existence(relation),
            Term::Context { value } => Self::Context(value),
            Term::Dynamic {} => Self::Dynamic,
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "snake_case")]
enum ErrorCode {
    InvalidRequest,
    UnsupportedVersion,
    NonCanonical,
    RequestTooLarge,
    UnknownPolicy,
}

#[derive(Serialize)]
struct Error {
    code: ErrorCode,
}

#[derive(Serialize)]
struct Failure {
    ok: bool,
    error: Error,
}

/// Runs a bounded, stateless flow-check request in the v1 wire format.
pub fn check_flows(bytes: &[u8]) -> Vec<u8> {
    match run(bytes) {
        Ok(verdicts) => {
            #[derive(Serialize)]
            struct Answer {
                ok: bool,
                verdicts: Vec<&'static str>,
            }
            serde_json::to_vec(&Answer {
                ok: true,
                verdicts: verdicts
                    .into_iter()
                    .map(|verdict| match verdict {
                        FlowVerdict::Allowed => "allowed",
                        FlowVerdict::Refused => "refused",
                        FlowVerdict::NotStatic => "not_static",
                    })
                    .collect(),
            })
            .expect("flow verdict encoding")
        }
        Err(code) => serde_json::to_vec(&Failure {
            ok: false,
            error: Error { code },
        })
        .expect("flow error encoding"),
    }
}

fn run(bytes: &[u8]) -> Result<Vec<FlowVerdict>, ErrorCode> {
    if bytes.len() > MAX_FLOW_REQUEST_BYTES {
        return Err(ErrorCode::RequestTooLarge);
    }
    let request: Request = serde_json::from_slice(bytes).map_err(|_| ErrorCode::InvalidRequest)?;
    if request.version != VERSION {
        return Err(ErrorCode::UnsupportedVersion);
    }
    if serde_json::to_vec(&request).expect("flow request encoding") != bytes {
        return Err(ErrorCode::NonCanonical);
    }
    check_work(&request)?;

    let labels: Vec<_> = request
        .policies
        .into_iter()
        .map(|policy| match policy {
            Policy::ConfidentialityOnly { confidentiality } => Some(Label {
                confidentiality,
                integrity: Vec::new(),
            }),
            Policy::Runtime {} => None,
        })
        .collect();
    let policies: Vec<_> = labels
        .iter()
        .map(|label| {
            label
                .as_ref()
                .map_or(DeclaredPolicy::Runtime, DeclaredPolicy::ConfidentialityOnly)
        })
        .collect();
    let terms: Vec<(Vec<_>, Vec<_>)> = request
        .pairs
        .into_iter()
        .map(|pair| {
            (
                pair.source.into_iter().map(LabelExpr::from).collect(),
                pair.destination.into_iter().map(LabelExpr::from).collect(),
            )
        })
        .collect();
    let joins: Vec<_> = terms
        .iter()
        .map(|(source, destination)| (LabelExpr::Join(source), LabelExpr::Join(destination)))
        .collect();
    let pairs: Vec<_> = joins
        .iter()
        .map(|(source, destination)| (source, destination))
        .collect();
    classify(&policies, &pairs).map_err(|_| ErrorCode::UnknownPolicy)
}

fn check_work(request: &Request) -> Result<(), ErrorCode> {
    if request.policies.len() > MAX_POLICIES || request.pairs.len() > MAX_PAIRS {
        return Err(ErrorCode::RequestTooLarge);
    }
    let weights = request
        .policies
        .iter()
        .map(policy_weight)
        .collect::<Result<Vec<_>, _>>()?;
    let mut comparisons = 0;
    for pair in &request.pairs {
        let source = side_weight(&pair.source, &weights)?;
        let destination = side_weight(&pair.destination, &weights)?;
        comparisons += source.max(1) * destination.max(1);
        if comparisons > MAX_COMPARISON_WORK {
            return Err(ErrorCode::RequestTooLarge);
        }
    }
    Ok(())
}

fn policy_weight(policy: &Policy) -> Result<usize, ErrorCode> {
    let Policy::ConfidentialityOnly { confidentiality } = policy else {
        return Ok(1);
    };
    if confidentiality.len() > MAX_CLAUSES {
        return Err(ErrorCode::RequestTooLarge);
    }
    let mut weight = confidentiality.len();
    for clause in confidentiality {
        if clause.len() > MAX_ALTERNATIVES {
            return Err(ErrorCode::RequestTooLarge);
        }
        for atom in clause {
            match atom {
                Atom::User(subject) | Atom::DisplayableToUser(subject) => {
                    if subject.is_empty() {
                        return Err(ErrorCode::InvalidRequest);
                    }
                    if subject.len() > MAX_SUBJECT_BYTES {
                        return Err(ErrorCode::RequestTooLarge);
                    }
                }
                Atom::Ttl(_) | Atom::Expires(_) => {}
            }
        }
        weight += clause.len();
    }
    Ok(weight.max(1))
}

fn side_weight(terms: &[Term], weights: &[usize]) -> Result<usize, ErrorCode> {
    if terms.len() > MAX_TERMS {
        return Err(ErrorCode::RequestTooLarge);
    }
    let weight = terms.iter().try_fold(0, |sum, term| {
        let units = match term {
            Term::Declared { policy } => *weights
                .get(*policy as usize)
                .ok_or(ErrorCode::UnknownPolicy)?,
            _ => 1,
        };
        Ok(sum + units)
    })?;
    if weight > MAX_SIDE_WEIGHT {
        return Err(ErrorCode::RequestTooLarge);
    }
    Ok(weight)
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    fn answer(body: &str) -> Value {
        serde_json::from_slice(&check_flows(body.as_bytes())).unwrap()
    }

    #[test]
    fn demands_the_exact_canonical_frame() {
        let canonical = r#"{"version":1,"policies":[],"pairs":[{"source":[],"destination":[]}]}"#;
        assert_eq!(answer(canonical), json!({"ok":true,"verdicts":["allowed"]}));
        assert_eq!(
            answer(&format!("{canonical} "))["error"]["code"],
            "non_canonical"
        );
        assert_eq!(
            answer(&canonical.replace("1", "2"))["error"]["code"],
            "unsupported_version"
        );
        assert_eq!(
            answer(r#"{"version":1,"policies":[],"pairs":[],"pairs":[]}"#)["error"]["code"],
            "invalid_request"
        );
    }

    #[test]
    fn rejects_missing_policies_and_unbound_policy_objects() {
        let unbound = r#"{"version":1,"policies":[],"pairs":[{"source":[{"kind":"dynamic"},{"kind":"declared","policy":1}],"destination":[]}]}"#;
        assert_eq!(answer(unbound)["error"]["code"], "unknown_policy");
        let unmodeled = r#"{"version":1,"policies":[{"kind":"runtime","floor":[]}],"pairs":[]}"#;
        assert_eq!(answer(unmodeled)["error"]["code"], "invalid_request");
    }

    #[test]
    fn bounds_comparison_work_even_for_small_frames_with_repeated_terms() {
        let policy = Policy::ConfidentialityOnly {
            confidentiality: vec![vec![Atom::User("did:example:alice".into()); 8]; 8],
        };
        let pair = || Pair {
            source: (0..3).map(|_| Term::Declared { policy: 0 }).collect(),
            destination: (0..3).map(|_| Term::Declared { policy: 0 }).collect(),
        };
        let request = Request {
            version: 1,
            policies: vec![policy],
            pairs: (0..5).map(|_| pair()).collect(),
        };
        let bytes = serde_json::to_string(&request).unwrap();
        assert!(bytes.len() < MAX_FLOW_REQUEST_BYTES);
        assert_eq!(answer(&bytes)["error"]["code"], "request_too_large");
    }
}
