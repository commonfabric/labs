//! Shared fixtures exercised by the native and WebAssembly test executables.

use std::cell::OnceCell;
use std::collections::BTreeMap;
use std::slice::Iter;

use serde::Deserialize;

use crate::{
    Atom, Clearance, Confidentiality, DeclaredPolicy, ExchangeUnit, FactoredLabel, FlowVerdict,
    IntegrityAtom, Label, LabelDictionary, LabelExpr, LabelId, MemoPosition, UnknownPolicy,
    check_flows, make_principal,
};

#[derive(Deserialize)]
struct Vectors {
    labels: BTreeMap<String, LabelVector>,
    joins: Vec<JoinVector>,
    access: Vec<AccessVector>,
    canonical: Vec<CanonicalVector>,
    policies: Vec<Option<String>>,
    flows: Vec<FlowVector>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LabelVector {
    #[serde(default)]
    confidentiality: Confidentiality,
    #[serde(default)]
    integrity: Vec<IntegrityAtom>,
    #[serde(default)]
    exchange_units: Vec<ExchangeVector>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ExchangeVector {
    default_ceiling: Confidentiality,
    lower_ceiling: Confidentiality,
    release_condition: Confidentiality,
}

impl From<LabelVector> for FactoredLabel {
    fn from(vector: LabelVector) -> Self {
        Self::new(
            Label {
                confidentiality: vector.confidentiality,
                integrity: vector.integrity,
            },
            vector
                .exchange_units
                .into_iter()
                .map(|unit| {
                    ExchangeUnit::new(
                        unit.default_ceiling,
                        unit.lower_ceiling,
                        unit.release_condition,
                    )
                })
                .collect(),
        )
    }
}

#[derive(Deserialize)]
struct JoinVector {
    name: String,
    left: String,
    right: String,
    expected: String,
}

#[derive(Deserialize)]
struct AccessVector {
    name: String,
    label: String,
    facts: Vec<Atom>,
    now: u64,
    required: Vec<IntegrityAtom>,
    allowed: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CanonicalVector {
    name: String,
    left: String,
    right: String,
    same_id: bool,
    equivalent: bool,
}

#[derive(Deserialize)]
struct FlowVector {
    name: String,
    source: FlowTerm,
    destination: FlowTerm,
    expected: FlowExpected,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
enum FlowTerm {
    Declared(u32),
    Param(u32),
    Field(u32, u32),
    Existence(u32),
    Context(u32),
    Join(Vec<FlowTerm>),
    Dynamic,
}

type JoinTerms<'a> = OnceCell<Vec<LabelExpr<'a>>>;

impl FlowTerm {
    fn join_count(&self) -> usize {
        match self {
            Self::Join(terms) => 1 + terms.iter().map(Self::join_count).sum::<usize>(),
            _ => 0,
        }
    }

    fn expression<'a>(&self, joins: &mut Iter<'a, JoinTerms<'a>>) -> LabelExpr<'a> {
        match self {
            Self::Declared(id) => LabelExpr::Declared(*id),
            Self::Param(index) => LabelExpr::Param(*index),
            Self::Field(relation, field) => LabelExpr::Field(*relation, *field),
            Self::Existence(relation) => LabelExpr::Existence(*relation),
            Self::Context(index) => LabelExpr::Context(*index),
            Self::Join(terms) => {
                let children = joins.next().unwrap();
                LabelExpr::Join(
                    children
                        .get_or_init(|| terms.iter().map(|term| term.expression(joins)).collect()),
                )
            }
            Self::Dynamic => LabelExpr::Dynamic,
        }
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum FlowExpected {
    Verdict(StaticVerdict),
    UnknownPolicy(u32),
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
enum StaticVerdict {
    Allowed,
    Refused,
    NotStatic,
}

fn vectors() -> Vectors {
    serde_json::from_str(include_str!("../test-vectors/kernel.json")).unwrap()
}

fn intern_labels(
    labels: BTreeMap<String, LabelVector>,
) -> (LabelDictionary, BTreeMap<String, LabelId>) {
    let mut dictionary = LabelDictionary::new();
    let ids = labels
        .into_iter()
        .map(|(name, label)| (name, dictionary.intern(FactoredLabel::from(label)).unwrap()))
        .collect();
    (dictionary, ids)
}

#[test]
fn dictionary_joins_match_shared_vectors() {
    let Vectors { labels, joins, .. } = vectors();
    let (mut dictionary, ids) = intern_labels(labels);
    for case in joins {
        let (left, right, expected) = (ids[&case.left], ids[&case.right], ids[&case.expected]);
        assert_eq!(
            dictionary.join_ids(left, right),
            Ok(expected),
            "{}",
            case.name
        );
        assert_eq!(
            dictionary.join_ids(right, left),
            Ok(expected),
            "{}",
            case.name
        );
    }
}

#[test]
fn clearance_matches_shared_vectors() {
    let Vectors { labels, access, .. } = vectors();
    let (mut dictionary, ids) = intern_labels(labels);
    for case in access {
        let clearance = Clearance::new(
            &make_principal(case.now, &case.facts),
            &case.required,
            MemoPosition::default(),
        );
        let label = ids[&case.label];
        assert_eq!(
            dictionary.can_access_id(&clearance, label),
            Ok(case.allowed),
            "{}",
            case.name
        );
        assert_eq!(
            dictionary.can_access_id(&clearance, label),
            Ok(case.allowed),
            "{}",
            case.name
        );
    }
}

#[test]
fn factored_canonicalization_matches_shared_vectors() {
    let Vectors {
        labels, canonical, ..
    } = vectors();
    let (mut dictionary, ids) = intern_labels(labels);
    for case in canonical {
        let (left, right) = (ids[&case.left], ids[&case.right]);
        assert_eq!(left == right, case.same_id, "{}", case.name);
        assert_eq!(
            dictionary.equivalent_ids(left, right),
            Ok(case.equivalent),
            "{}",
            case.name
        );
    }
}

#[test]
fn check_flows_matches_shared_vectors_without_a_space_or_store() {
    let Vectors {
        labels,
        policies,
        flows,
        ..
    } = vectors();
    let labels: BTreeMap<_, _> = labels
        .into_iter()
        .map(|(name, label)| (name, FactoredLabel::from(label)))
        .collect();
    let policies: Vec<_> = policies
        .iter()
        .map(|name| match name {
            Some(name) => DeclaredPolicy::FactoredConfidentialityOnly(&labels[name]),
            None => DeclaredPolicy::Runtime,
        })
        .collect();
    for case in flows {
        let join_count = case.source.join_count() + case.destination.join_count();
        let children: Vec<_> = (0..join_count).map(|_| OnceCell::new()).collect();
        let mut children = children.iter();
        let source = case.source.expression(&mut children);
        let destination = case.destination.expression(&mut children);
        let expected = match case.expected {
            FlowExpected::Verdict(verdict) => Ok(vec![match verdict {
                StaticVerdict::Allowed => FlowVerdict::Allowed,
                StaticVerdict::Refused => FlowVerdict::Refused,
                StaticVerdict::NotStatic => FlowVerdict::NotStatic,
            }]),
            FlowExpected::UnknownPolicy(id) => Err(UnknownPolicy(id)),
        };
        assert_eq!(
            check_flows(&policies, &[(&source, &destination)]),
            expected,
            "{}",
            case.name
        );
    }
}
