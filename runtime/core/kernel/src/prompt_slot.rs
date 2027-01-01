//! RULING-PENDING(LABEL-101) Prompt provenance for one trusted capture.

use crate::{IntegrityMatchEnv, IntegrityPattern, Label, can_write, integrity_satisfies_floor};

/// Only a direct command can supply command authority.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[cfg_attr(
    any(feature = "serde", test, not(target_arch = "wasm32")),
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "kebab-case")
)]
pub enum PromptSlotRole {
    DirectCommand,
    Context,
    Quote,
}

/// Identity of the slot that influenced one invocation. The metadata alone
/// grants no authority to act on the text.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[cfg_attr(
    any(feature = "serde", test, not(target_arch = "wasm32")),
    derive(serde::Serialize, serde::Deserialize),
    serde(deny_unknown_fields)
)]
pub struct PromptSlotInfluence {
    pub role: PromptSlotRole,
    pub kernel_name: String,
    pub surface: String,
    pub subject: String,
    pub event_id: Option<String>,
    pub slot_digest: [u8; 32],
    pub value_digest: [u8; 32],
    pub snapshot_digest: Option<[u8; 32]>,
    pub target_path: Option<String>,
}

/// Trusted capture of a labeled value at a particular source and slot.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PromptSlotBound {
    pub source: String,
    pub influence: PromptSlotInfluence,
    pub label: Label,
}

impl Label {
    /// The live loop and replay admit a caveated capture only as quoted data.
    pub fn fits_prompt_slot(&self, role: PromptSlotRole, ceiling: &Label) -> bool {
        match role {
            PromptSlotRole::Quote => self.within_observation(ceiling),
            PromptSlotRole::DirectCommand | PromptSlotRole::Context => {
                !self.has_caveat() && can_write(self, ceiling)
            }
        }
    }
}

/// RULING-PENDING(LABEL-101) Checks a presented record against the host's
/// independent capture for the requested role, origin, subject and bytes.
/// The destination sets the confidentiality ceiling and the reader supplies
/// its integrity floor. A successful check grants no tool permission.
pub fn verify_prompt_slot_bound(
    presented: &PromptSlotBound,
    capture: Option<&PromptSlotBound>,
    required_role: PromptSlotRole,
    destination: &Label,
    floor: &[IntegrityPattern],
) -> bool {
    let slot = &presented.influence;
    let valid = |s: &str| !s.trim().is_empty() && !s.contains(char::is_control);
    capture == Some(presented)
        && slot.role == required_role
        && valid(&presented.source)
        && valid(&slot.kernel_name)
        && valid(&slot.surface)
        && valid(&slot.subject)
        && slot.event_id.as_deref().is_none_or(valid)
        && slot.target_path.as_deref().is_none_or(valid)
        && slot.slot_digest != [0; 32]
        && slot.value_digest != [0; 32]
        && slot.snapshot_digest != Some([0; 32])
        && presented.label.fits_prompt_slot(required_role, destination)
        && integrity_satisfies_floor(
            &presented.label.integrity,
            floor,
            &IntegrityMatchEnv {
                value_digest: Some(&crate::ingest::digest(&slot.value_digest)),
                ..Default::default()
            },
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Atom, FactoredLabel, IntegrityAtom, join_labels};
    use PromptSlotRole::*;

    #[test]
    fn a_transfer_checks_readers_before_authority_and_lifts_only_the_selected_authors_limits() {
        use crate::{Check, Recipient};
        let own = bound(DirectCommand);
        let mut other = own.influence.clone();
        other.subject = "bea".into();
        let quote = bound(Quote);
        let commands = [&quote.influence, &other, &own.influence];
        let send = |known: Option<&Label>, changes, release| {
            Recipient::Everyone.may_leave(known, changes, commands.into_iter(), release)
        };
        for index in [None, Some(0), Some(1), Some(3)] {
            assert_eq!(send(Some(&own.label), true, index), Err(Check::Readers));
        }
        assert_eq!(send(None, false, Some(2)), Err(Check::Readers));
        assert_eq!(send(Some(&own.label), true, Some(2)), Ok(()));
        let mut both = own.label.clone();
        both.confidentiality.push(vec![Atom::User("bea".into())]);
        assert_eq!(send(Some(&both), false, Some(2)), Err(Check::Readers));
        let no_command = || std::iter::once(&quote.influence);
        assert_eq!(
            Recipient::Everyone.may_leave(Some(&own.label), true, no_command(), None),
            Err(Check::Readers)
        );
        assert_eq!(
            Recipient::Service.may_leave(Some(&own.label), true, no_command(), None),
            Err(Check::Integrity)
        );
        assert_eq!(
            Recipient::Service.may_leave(Some(&own.label), false, no_command(), None),
            Ok(())
        );
    }

    fn bound(role: PromptSlotRole) -> PromptSlotBound {
        PromptSlotBound {
            source: "input".into(),
            influence: PromptSlotInfluence {
                role,
                kernel_name: "assistant".into(),
                surface: "composer".into(),
                subject: "ada".into(),
                event_id: Some("event".into()),
                slot_digest: [1; 32],
                value_digest: [2; 32],
                snapshot_digest: Some([3; 32]),
                target_path: Some("prompt".into()),
            },
            label: Label {
                confidentiality: vec![vec![Atom::User("ada".into())]],
                integrity: vec![IntegrityAtom::AuthoredBy {
                    sender: "ada".into(),
                    message_id: None,
                }],
            },
        }
    }

    #[test]
    fn t_label_36_checks_each_role_and_both_flow_constraints() {
        for role in [DirectCommand, Context, Quote] {
            let record = bound(role);
            let check = |required, destination: &Label, sender: &str| {
                verify_prompt_slot_bound(
                    &record,
                    Some(&record),
                    required,
                    destination,
                    &[IntegrityPattern::AuthoredBy {
                        sender: Some(sender.into()),
                        message_id: None,
                    }],
                )
            };
            for required in [DirectCommand, Context, Quote] {
                assert_eq!(check(required, &record.label, "ada"), role == required);
            }
            assert!(!check(role, &Label::default(), "ada"));
            assert!(!check(role, &record.label, "bea"));
        }
    }

    #[test]
    fn a_matching_command_capture_cannot_authorize_caveated_text() {
        for role in [DirectCommand, Context, Quote] {
            let mut record = bound(role);
            let ceiling = record.label.clone();
            record.label.confidentiality.push(vec![Atom::Caveat {
                kind: crate::PROMPT_RISK.into(),
                source: [42; 32],
            }]);
            assert_eq!(
                verify_prompt_slot_bound(&record, Some(&record), role, &ceiling, &[]),
                role == Quote
            );
            assert_eq!(
                verify_prompt_slot_bound(&record, Some(&record), role, &record.label, &[]),
                role == Quote
            );
        }
    }

    #[test]
    fn t_label_36_rejects_missing_forged_or_incomplete_captures() {
        let original = bound(DirectCommand);
        let check = |record: &PromptSlotBound, capture| {
            verify_prompt_slot_bound(record, capture, record.influence.role, &original.label, &[])
        };
        assert!(!check(&original, None));
        for change in [
            (|b: &mut PromptSlotBound| b.source.push('x')) as fn(&mut PromptSlotBound),
            |b| b.influence.role = Quote,
            |b| b.influence.kernel_name.push('x'),
            |b| b.influence.surface.push('x'),
            |b| b.influence.subject.push('x'),
            |b| b.influence.event_id = None,
            |b| b.influence.value_digest = [4; 32],
            |b| b.influence.slot_digest = [4; 32],
            |b| b.influence.snapshot_digest = None,
            |b| b.influence.target_path = None,
            |b| b.label.confidentiality.clear(),
            |b| b.label.integrity.clear(),
        ] {
            let mut forged = original.clone();
            change(&mut forged);
            assert!(!check(&forged, Some(&original)));
        }
        let mut missing = original.clone();
        missing.source.clear();
        assert!(!check(&missing, Some(&missing)));
        let mut missing = original.clone();
        missing.influence.slot_digest = [0; 32];
        assert!(!check(&missing, Some(&missing)));
    }

    #[test]
    fn t_label_36_canonicalizes_influence_without_inheriting_authority() {
        let influence = |role| IntegrityAtom::PromptSlotInfluence(Box::new(bound(role).influence));
        let a = influence(DirectCommand);
        let b = influence(Quote);
        let mut next = bound(Quote).influence;
        next.event_id = Some("next".into());
        assert_ne!(b, IntegrityAtom::PromptSlotInfluence(Box::new(next)));
        let label = Label {
            integrity: vec![b.clone(), a.clone(), b.clone()],
            ..Default::default()
        };
        assert_eq!(
            FactoredLabel::try_from(label.clone()).unwrap().integrity(),
            &[a, b]
        );
        assert!(join_labels(&label, &label).integrity.is_empty());
    }
}
