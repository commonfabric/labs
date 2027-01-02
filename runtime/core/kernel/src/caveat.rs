//! Source-entry caveats in the row profile (§4.1, §10.1).

use crate::{Atom, Label, Principal, can_access, make_principal};

/// Material that has not been screened for instructions.
pub const PROMPT_RISK: &str =
    "https://commonfabric.org/cfc/concepts/prompt-injection-risk-unscreened";

/// A source that could have influenced the result even after screening.
pub const PROMPT_INFLUENCE: &str = "https://commonfabric.org/cfc/concepts/prompt-influence";

const CONCEPTS: &str = "https://commonfabric.org/cfc/concepts/";
const INJECTION_RISK: &str = "https://commonfabric.org/cfc/concepts/prompt-injection-risk";
const INGRESS_SCREENED: &str =
    "https://commonfabric.org/cfc/concepts/prompt-injection-risk-ingress-screened";
const VALUE_SCREENED: &str =
    "https://commonfabric.org/cfc/concepts/prompt-injection-risk-value-screened";

/// Whether `kind` is an absolute URI: a scheme, a colon and a name, without spaces.
pub(crate) fn canonical(kind: &str) -> bool {
    has_scheme(kind.as_bytes()) && !has_spaces(kind)
}

/// Whether the first byte that no scheme has is a colon with something behind it.
fn has_scheme(kind: &[u8]) -> bool {
    if !kind.first().is_some_and(|byte| byte.is_ascii_alphabetic()) {
        return false;
    }
    match kind.iter().position(|&byte| !in_scheme(byte)) {
        Some(end) => kind[end] == b':' && end + 1 < kind.len(),
        None => false,
    }
}

fn in_scheme(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'-' | b'.')
}

fn has_spaces(text: &str) -> bool {
    text.contains(|c: char| c.is_control() || c.is_whitespace())
}

impl Atom {
    /// Resolves the short names of the standard prompt concepts at authoring time.
    pub fn caveat(kind: &str, source: [u8; 32]) -> Option<Self> {
        let concept = [CONCEPTS, kind].concat();
        let kind = if prompt_kind(&concept) {
            concept
        } else {
            kind.into()
        };
        canonical(&kind).then_some(Self::Caveat { kind, source })
    }

    fn prompt_caveat(&self) -> bool {
        match self {
            Self::Caveat { kind, .. } => prompt_kind(kind),
            _ => false,
        }
    }
}

impl Label {
    /// A prompt containing a constrained value can only quote it (§18.3.1).
    pub fn has_caveat(&self) -> bool {
        self.confidentiality
            .iter()
            .any(|clause| clause.iter().any(|a| matches!(a, Atom::Caveat { .. })))
    }

    /// Whether a sink carrying only a reader bound can preserve every
    /// required source constraint (§8.10.5).
    pub fn fits_unlabeled_action(&self) -> bool {
        !self.has_caveat()
    }

    /// Adds the source constraints of a signed event to its verified floor.
    /// A statement can add a limit. It supplies no evidence or readers.
    pub fn with_stated_caveats<'a>(
        bound: Option<Self>,
        clauses: impl Iterator<Item = &'a crate::Clause>,
    ) -> Option<Self> {
        let mut additions = clauses.filter(|clause| {
            matches!(clause.as_slice(), [Atom::Caveat { kind, .. }] if canonical(kind))
        }).peekable();
        if additions.peek().is_none() {
            return bound;
        }
        let mut label = bound.unwrap_or_default();
        label.confidentiality.extend(additions.cloned());
        crate::sort_unique(&mut label.confidentiality);
        Some(label)
    }

    /// The single-loop observation policy admits prompt material as quoted
    /// data (§18.3). Each other constraint must fit the model's ceiling.
    /// The complete label contributes to the conversation and every write.
    pub fn within_observation(&self, ceiling: &Self) -> bool {
        self.confidentiality.iter().all(|clause| {
            matches!(clause.as_slice(), [atom] if atom.prompt_caveat())
                || crate::is_more_restrictive_cnf(
                    std::slice::from_ref(clause),
                    &ceiling.confidentiality,
                )
        })
    }

    /// A labeled delivery accepts declared prompt constraints as data. The access
    /// context lasts for this delivery only. Every reader clause still applies,
    /// and the delivered label retains the constraint for the next sink.
    pub(crate) fn allows_delivery(&self, principal: &Principal<'_>) -> bool {
        if !self.has_caveat() {
            return can_access(principal, self);
        }
        let mut facts = principal.facts.to_vec();
        self.accept_prompt_caveats(&mut facts);
        can_access(&make_principal(principal.now, &facts), self)
    }

    fn accept_prompt_caveats(&self, facts: &mut Vec<Atom>) {
        for clause in &self.confidentiality {
            for atom in clause {
                if atom.prompt_caveat() {
                    facts.push(atom.clone());
                }
            }
        }
    }

    /// Whether the principal may read the value, or may receive it in a
    /// delivery that carries this label along.
    pub(crate) fn admits(&self, principal: &Principal<'_>, labeled_delivery: bool) -> bool {
        if labeled_delivery {
            self.allows_delivery(principal)
        } else {
            can_access(principal, self)
        }
    }
}

fn prompt_kind(kind: &str) -> bool {
    matches!(
        kind,
        PROMPT_RISK | PROMPT_INFLUENCE | INJECTION_RISK | INGRESS_SCREENED | VALUE_SCREENED
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Clearance, FactoredLabel, IntegrityAtom, IntegrityPattern, LabelDictionary, MemoPosition,
        join_labels, within_ceiling,
    };

    fn mail() -> Label {
        Label {
            confidentiality: vec![
                vec![Atom::User("ada".into())],
                vec![Atom::caveat("prompt-injection-risk-unscreened", [7; 32]).unwrap()],
            ],
            integrity: vec![],
        }
    }

    #[test]
    fn a_caveat_kind_is_a_uri_or_the_short_name_of_a_prompt_concept() {
        for kind in ["a:b", "urn:example:review", "a+1-.x:/:", "a:h\u{e9}"] {
            let Some(Atom::Caveat { kind: stored, .. }) = Atom::caveat(kind, [1; 32]) else {
                panic!("{kind:?}");
            };
            assert_eq!(stored, kind);
        }
        for kind in [
            "",
            ":",
            "a",
            "a:",
            ":b",
            "1a:b",
            "+:b",
            "a b:c",
            "a/b:c",
            "a:b c",
            "a:\u{85}",
            "a:\u{a0}",
            "a:\u{2003}x",
            "a:\u{3000}",
            "a:\u{7f}",
            "h\u{e9}:x",
            "review",
        ] {
            assert_eq!(Atom::caveat(kind, [1; 32]), None, "{kind:?}");
        }
        for (name, uri) in [
            ("prompt-influence", PROMPT_INFLUENCE),
            ("prompt-injection-risk", INJECTION_RISK),
            ("prompt-injection-risk-unscreened", PROMPT_RISK),
            ("prompt-injection-risk-ingress-screened", INGRESS_SCREENED),
            ("prompt-injection-risk-value-screened", VALUE_SCREENED),
        ] {
            let named = Atom::caveat(name, [1; 32]).unwrap();
            assert!(named.prompt_caveat());
            assert_eq!(Some(named), Atom::caveat(uri, [1; 32]));
        }
    }

    #[test]
    fn caveat_identity_includes_the_source_and_the_canonical_kind() {
        let atom = Atom::caveat(PROMPT_RISK, [7; 32]).unwrap();
        assert_eq!(mail().confidentiality[1], std::slice::from_ref(&atom));
        let bytes = [7; 32];
        assert_eq!(
            serde_json::to_value(&atom).unwrap(),
            serde_json::json!({
                "caveat": {"kind": PROMPT_RISK, "source": bytes}
            })
        );
        let mut dict = LabelDictionary::new();
        let first = dict.intern(mail()).unwrap();
        let mut copy = mail();
        copy.confidentiality.reverse();
        copy.confidentiality.push(vec![atom.clone()]);
        assert_eq!(dict.intern(copy).unwrap(), first);
        let mut other = mail();
        other.confidentiality[1] = vec![Atom::caveat(PROMPT_RISK, [8; 32]).unwrap()];
        assert_ne!(dict.intern(other).unwrap(), first);
        let mut mixed = mail();
        mixed.confidentiality[0].push(atom);
        let fault = dict.intern(mixed.clone()).unwrap_err();
        assert!(matches!(fault, crate::KernelFault::InvalidCaveatClause));
        assert!(fault.to_string().contains("clause of its own"));
        assert!(!can_access(
            &make_principal(
                0,
                &[
                    Atom::User("ada".into()),
                    mixed.confidentiality[1][0].clone()
                ]
            ),
            &mixed
        ));
    }

    #[test]
    fn stated_caveats_add_only_source_constraints_to_the_verified_bound() {
        let mut bound = mail();
        let risk = bound.confidentiality.pop().unwrap();
        assert!(bound.fits_unlabeled_action());
        assert_eq!(
            Label::with_stated_caveats(None, bound.confidentiality.iter()),
            None
        );
        let stated = [vec![Atom::User("ben".into())], risk.clone(), risk.clone()];
        let combined = Label::with_stated_caveats(Some(bound), stated.iter()).unwrap();
        assert_eq!(combined, mail());
        assert!(!combined.fits_unlabeled_action());
        let alone = Label::with_stated_caveats(None, stated.iter()).unwrap();
        assert_eq!(alone.confidentiality, [risk]);
        assert!(!alone.fits_unlabeled_action());
    }

    #[test]
    fn a_derived_value_keeps_the_caveat_independently_of_its_writer() {
        for author in [
            IntegrityAtom::AuthoredBy {
                sender: "ada".into(),
                message_id: None,
            },
            IntegrityAtom::AuthoredFor {
                principal: "ada".into(),
                delegate: "agent".into(),
            },
        ] {
            let source = Label {
                integrity: vec![author],
                ..mail()
            };
            let result = join_labels(&source, &Label::default());
            assert_eq!(result, mail());
            let mut strict = mail();
            strict.confidentiality.pop();
            assert!(!within_ceiling(&result, &strict));
            assert!(within_ceiling(&result, &source));
        }
    }

    #[test]
    fn observing_prompt_material_still_requires_the_actual_readers_and_other_caveats() {
        let mut text = mail();
        let readers = Label {
            confidentiality: vec![text.confidentiality[0].clone()],
            ..Default::default()
        };
        assert!(text.within_observation(&readers));
        assert!(!text.within_observation(&Label::default()));
        let review = Atom::caveat("urn:example:review", [3; 32]).unwrap();
        text.confidentiality.push(vec![review]);
        assert!(!text.within_observation(&readers));
        assert!(text.within_observation(&text));
    }

    #[test]
    fn a_labeled_delivery_checks_every_component_of_an_exchange() {
        let hidden = vec![vec![Atom::User("ben".into())]];
        let required = mail().confidentiality;
        let ada = Atom::User("ada".into());
        let facts = [ada];
        let reader = Clearance::new(
            &make_principal(0, &facts),
            &[],
            MemoPosition::default(),
            None,
        );
        let delivery = reader.clone().for_labeled_delivery();
        for (default, lower, release, expected) in [
            (required.clone(), hidden.clone(), vec![], true),
            (hidden.clone(), required.clone(), vec![], true),
            (hidden.clone(), vec![], required.clone(), true),
            (hidden.clone(), required, hidden, false),
        ] {
            let unit = crate::ExchangeUnit::new(default, lower, release).unwrap();
            let label = FactoredLabel::new(Label::default(), vec![unit]).unwrap();
            assert!(!reader.allows(&label));
            assert_eq!(delivery.allows(&label), expected);
        }
    }

    #[test]
    fn a_display_admits_prompt_caveats_without_releasing_a_person_or_an_integrity_floor() {
        let viewer = |name: &str| {
            Clearance::new(
                &make_principal(
                    0,
                    &[
                        Atom::User(name.into()),
                        Atom::DisplayableToUser(name.into()),
                    ],
                ),
                &[],
                MemoPosition::default(),
                None,
            )
        };
        let label = FactoredLabel::try_from(mail()).unwrap();
        let display = viewer("ada").for_labeled_delivery();
        assert!(display.allows(&label));
        assert!(!viewer("ada").allows(&label));
        assert!(!viewer("ben").for_labeled_delivery().allows(&label));
        let mut dict = LabelDictionary::new();
        let stored = dict.intern(mail()).unwrap();
        for recipient in [crate::Recipient::Service, crate::Recipient::Everyone] {
            assert!(matches!(
                dict.may_send(&display, &stored, recipient),
                Ok(crate::Access::Refused(_))
            ));
        }
        assert_eq!(
            dict.may_send(&display, &stored, crate::Recipient::LabeledService),
            Ok(crate::Access::Allowed)
        );
        assert!(dict.can_access_id(&display, &stored).unwrap());
        assert!(!dict.can_access_id(&viewer("ada"), &stored).unwrap());
        assert!(
            !display
                .requiring(&[IntegrityPattern::AuthoredBy {
                    sender: Some("ada".into()),
                    message_id: None,
                }])
                .allows(&label)
        );
        let mut other = mail();
        other.confidentiality[1] = vec![Atom::caveat("urn:example:review", [7; 32]).unwrap()];
        assert!(!display.allows(&FactoredLabel::try_from(other).unwrap()));
        assert!(!can_access(
            &make_principal(0, &[Atom::User("ada".into())]),
            &mail()
        ));
    }
}
