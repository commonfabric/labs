//! Captures presented by the process and by a worker (RUN-26, AGENT-50).
//! The loop checks the bytes, ceiling and single use of each capture.

use std::sync::{Mutex, MutexGuard};

use commonfabric_core_kernel::PromptSlotBound;
use harness_loop::{Capture, Surfaces};
use harness_records::{
    CapturedCommand, Digest, Label, PromptEvidence, PromptPart, PromptRole, SessionId,
};

use crate::private;

/// The captures of the requests being handled.
#[derive(Default)]
pub struct HeldCaptures {
    /// An entry is removed when its request is done.
    captured: Mutex<Vec<(SessionId, PromptSlotBound)>>,
    /// A defective harness invents a missing capture (T-HTEST-2).
    #[cfg(feature = "faults")]
    pub(crate) invents_capture: bool,
}

/// The captures of one request. They end with it.
pub struct Held<'a> {
    held: &'a HeldCaptures,
    captures: Vec<(SessionId, PromptSlotBound)>,
}

impl Drop for Held<'_> {
    fn drop(&mut self) {
        let mut captured = self.held.lock();
        for capture in &self.captures {
            if let Some(place) = captured.iter().position(|held| held == capture) {
                captured.swap_remove(place);
            }
        }
    }
}

impl HeldCaptures {
    fn lock(&self) -> MutexGuard<'_, Vec<(SessionId, PromptSlotBound)>> {
        self.captured
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Holds captures for this request in this session until the guard drops.
    pub fn hold(&self, session: &SessionId, parts: &[PromptPart]) -> Held<'_> {
        let captures: Vec<(SessionId, PromptSlotBound)> = parts
            .iter()
            .filter_map(|part| {
                part.evidence
                    .as_ref()
                    .filter(|e| e.influence.0.role == part.role.into())
            })
            .map(|evidence| (session.clone(), evidence.clone().into()))
            .collect();
        self.lock().extend(captures.iter().cloned());
        Held {
            held: self,
            captures,
        }
    }
}

impl Surfaces for HeldCaptures {
    fn capture(&self, session: &SessionId, evidence: &PromptEvidence) -> Option<Capture> {
        let presented: PromptSlotBound = evidence.clone().into();
        let held = self
            .lock()
            .iter()
            .any(|(holder, bound)| holder == session && *bound == presented);
        held.then(|| Capture {
            bound: presented,
            floor: Vec::new(),
        })
    }
}

pub(crate) const LOCAL: &str = "local";

/// Captures a prompt of the local operator. A delegated session binds
/// the capture to its issuer before the turn starts.
pub(crate) fn command(text: &str) -> Result<PromptPart, String> {
    const SOURCE: &str = "command-line";
    let evidence = PromptEvidence::direct_command(
        CapturedCommand {
            source: SOURCE.into(),
            kernel_name: "cf-harness".into(),
            surface: SOURCE.into(),
            subject: LOCAL.into(),
            capture: format!("run-{}", private::random_hexadecimal::<16>()?),
            slot_digest: Digest::of(SOURCE.as_bytes()).to_bytes(),
            label: Label::default(),
        },
        text,
    );
    Ok(PromptPart {
        role: PromptRole::DirectCommand,
        content: text.into(),
        label: None,
        evidence: Some(evidence),
        data: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_capture_for_another_role_is_not_held() {
        let captures = HeldCaptures::default();
        let session = SessionId::from("ses_1");
        let mut part = command("Order bread.").unwrap();
        part.role = PromptRole::Context;
        let _held = captures.hold(&session, std::slice::from_ref(&part));
        assert!(
            captures
                .capture(&session, part.evidence.as_ref().unwrap())
                .is_none()
        );
    }

    #[test]
    fn a_capture_is_of_its_session_and_ends_with_its_request() {
        let captures = HeldCaptures::default();
        let session = SessionId::from("ses_1");
        let parts = [command("Order bread.").unwrap()];
        let evidence = parts[0].evidence.as_ref().unwrap();
        let first = captures.hold(&session, &parts);
        let second = captures.hold(&session, &parts);
        assert!(captures.capture(&"ses_2".into(), evidence).is_none());
        drop(first);
        assert!(captures.capture(&session, evidence).is_some());
        drop(second);
        assert!(captures.capture(&session, evidence).is_none());
    }

    #[test]
    fn agent_50_each_command_of_the_command_line_is_a_capture_of_its_own() {
        let capture = || command("Order bread.").unwrap().evidence.unwrap();
        assert_ne!(capture().capture(), capture().capture());
    }
}
