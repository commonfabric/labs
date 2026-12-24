//! Shared fixtures exercised by the native and WebAssembly test executables.

use std::cell::OnceCell;
use std::collections::BTreeMap;
use std::slice::Iter;

use serde::Deserialize;

use crate::{
    Access, Atom, Check, Clearance, Confidentiality, DeclaredPolicy, ExchangeUnit, FactoredLabel,
    FlowVerdict, IntegrityAtom, IntegrityDerivation, IntegrityMatchEnv, IntegrityPattern,
    KernelFault, Label, LabelDictionary, LabelExpr, MemoPosition, TimedLabel, UnknownPolicy,
    check_flows, integrity_satisfies_floor, make_principal,
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Vectors {
    labels: BTreeMap<String, LabelVector>,
    joins: Vec<JoinVector>,
    integrity_floors: Vec<IntegrityFloorVector>,
    kernel_only_joins: Vec<JoinVector>,
    kernel_only_access: Vec<AccessVector>,
    kernel_only_canonical: Vec<CanonicalVector>,
    policies: Vec<Option<String>>,
    kernel_only_flows: Vec<FlowVector>,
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

impl TryFrom<LabelVector> for FactoredLabel {
    type Error = KernelFault;

    fn try_from(vector: LabelVector) -> Result<Self, Self::Error> {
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
                .collect::<Result<_, _>>()?,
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
#[serde(rename_all = "camelCase")]
struct IntegrityFloorVector {
    name: String,
    label: String,
    required: Vec<IntegrityPattern>,
    value_digest: Option<String>,
    #[serde(default)]
    derivations: Vec<IntegrityDerivation>,
    allowed: bool,
}

#[derive(Deserialize)]
struct AccessVector {
    name: String,
    label: String,
    facts: Vec<Atom>,
    now: u64,
    required: Vec<IntegrityPattern>,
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
) -> (LabelDictionary, BTreeMap<String, TimedLabel>) {
    let mut dictionary = LabelDictionary::new();
    let ids = labels
        .into_iter()
        .map(|(name, label)| (name, dictionary.intern(label).unwrap()))
        .collect();
    (dictionary, ids)
}

#[test]
fn dictionary_joins_match_shared_vectors() {
    let Vectors {
        labels,
        joins,
        kernel_only_joins,
        ..
    } = vectors();
    let (mut dictionary, ids) = intern_labels(labels);
    for case in joins.into_iter().chain(kernel_only_joins) {
        let (left, right, expected) = (&ids[&case.left], &ids[&case.right], &ids[&case.expected]);
        assert_eq!(
            dictionary.join_ids(left, right).as_ref(),
            Ok(expected),
            "{}",
            case.name
        );
        assert_eq!(
            dictionary.join_ids(right, left).as_ref(),
            Ok(expected),
            "{}",
            case.name
        );
    }
}

#[test]
fn integrity_floor_matches_shared_runner_vectors() {
    let Vectors {
        labels,
        integrity_floors,
        ..
    } = vectors();
    let (dictionary, labels) = intern_labels(labels);
    for case in integrity_floors {
        let label = dictionary.resolve(&labels[&case.label]).unwrap();
        assert_eq!(
            integrity_satisfies_floor(
                label.integrity(),
                &case.required,
                &IntegrityMatchEnv {
                    derivations: &case.derivations,
                    value_digest: case.value_digest.as_deref(),
                },
            ),
            case.allowed,
            "{}",
            case.name
        );
    }
}

#[test]
fn clearance_matches_kernel_vectors() {
    let Vectors {
        labels,
        kernel_only_access,
        ..
    } = vectors();
    let (mut dictionary, ids) = intern_labels(labels);
    for case in kernel_only_access {
        let clearance = Clearance::new(
            &make_principal(case.now, &case.facts),
            &case.required,
            MemoPosition::default(),
        );
        let label = &ids[&case.label];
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

/// Each check allows what its boolean form allows. A refused read says whether
/// the reader or the evidence was missing.
#[test]
fn a_check_refuses_what_its_boolean_form_refuses() {
    let Vectors {
        labels,
        kernel_only_access,
        integrity_floors,
        ..
    } = vectors();
    let (mut dictionary, ids) = intern_labels(labels);
    let said = |access: Access| match access {
        Access::Allowed => None,
        Access::Refused(denied) => Some((denied.check(), denied.value(), denied.required())),
    };
    let mut reasons = vec![];
    for case in kernel_only_access {
        let label = &ids[&case.label];
        let principal = make_principal(case.now, &case.facts);
        let clearance = Clearance::new(&principal, &case.required, MemoPosition::default());
        let reader = Clearance::new(&principal, &[], MemoPosition::default());
        let check = if dictionary.can_access_id(&reader, label).unwrap() {
            Check::Integrity
        } else {
            Check::Readers
        };
        let access = dictionary.check_read(&clearance, label).unwrap();
        let expected = (!case.allowed).then_some((check, label.class_id(), None));
        assert_eq!(said(access), expected, "{}", case.name);
        reasons.extend(expected.map(|(check, ..)| check));
    }
    assert!(reasons.contains(&Check::Readers) && reasons.contains(&Check::Integrity));

    for case in integrity_floors {
        let label = &ids[&case.label];
        let nobody = make_principal(0, &[]);
        let floor = Clearance::new(&nobody, &case.required, MemoPosition::default())
            .with_trust_closure(case.derivations.into());
        let allowed = dictionary.satisfies_integrity_id(&floor, label).unwrap();
        let access = dictionary.check_evidence(&floor, label).unwrap();
        let expected = (!allowed).then_some((Check::Integrity, label.class_id(), None));
        assert_eq!(said(access), expected, "{}", case.name);
    }

    for (name, value) in &ids {
        for (field_name, field) in &ids {
            let allowed = dictionary.can_write_ids(value, field).unwrap();
            let access = dictionary.check_write(value, field).unwrap();
            let refused = (Check::Writers, value.class_id(), Some(field.class_id()));
            let expected = (!allowed).then_some(refused);
            assert_eq!(said(access), expected, "{name} into {field_name}");
        }
    }
}

/// The kernel cannot decide at another revision of the policies. That is no
/// refusal.
#[test]
fn a_check_that_cannot_be_made_is_a_fault() {
    let mut dictionary = LabelDictionary::new();
    let later = MemoPosition {
        policy: 1,
        grants: 0,
    };
    let clearance = Clearance::new(&make_principal(0, &[]), &[], later);
    let public = dictionary.public();
    for access in [
        dictionary.check_read(&clearance, &public),
        dictionary.check_evidence(&clearance, &public),
    ] {
        assert!(matches!(
            access,
            Err(KernelFault::ClearancePositionMismatch { .. })
        ));
    }
}

#[test]
fn factored_canonicalization_matches_kernel_vectors() {
    let Vectors {
        labels,
        kernel_only_canonical,
        ..
    } = vectors();
    let (mut dictionary, ids) = intern_labels(labels);
    for case in kernel_only_canonical {
        let (left, right) = (&ids[&case.left], &ids[&case.right]);
        assert_eq!(
            left.class_id() == right.class_id(),
            case.same_id,
            "{}",
            case.name
        );
        assert_eq!(
            dictionary.equivalent_ids(left, right),
            Ok(case.equivalent),
            "{}",
            case.name
        );
    }
}

#[test]
fn check_flows_matches_kernel_vectors_without_a_space_or_store() {
    let Vectors {
        labels,
        policies,
        kernel_only_flows,
        ..
    } = vectors();
    let labels: BTreeMap<_, _> = labels
        .into_iter()
        .map(|(name, label)| (name, FactoredLabel::try_from(label).unwrap()))
        .collect();
    let policies: Vec<_> = policies
        .iter()
        .map(|name| match name {
            Some(name) => DeclaredPolicy::FactoredConfidentialityOnly(&labels[name]),
            None => DeclaredPolicy::Runtime,
        })
        .collect();
    for case in kernel_only_flows {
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
