//! The evidence of direct commands: which connection may give a command, and
//! for whom (RUN-26, AGENT-50).
//!
//! The right to give a command belongs to the connection it arrives on. The
//! process that started the harness may give the commands of every surface
//! and subject the configuration names, and a connection of the socket those
//! of its entry. For each part whose evidence names such a pair, a capture is
//! held for the loop while the request is handled, and the loop tests the
//! digest of the part's bytes, the ceiling, and that no other turn used the
//! capture. A part with any other evidence is context, and the turn goes on.

use std::sync::{Mutex, MutexGuard};

use commonfabric_core_kernel::PromptSlotBound;
use harness_loop::{Capture, Surfaces};
use harness_records::{
    CapturedCommand, Digest, Label, PromptEvidence, PromptPart, PromptRole, SessionId,
};

use crate::{
    configuration::{CommandLine, Commands},
    private,
};

/// The captures of the requests being handled.
#[derive(Default)]
pub struct HeldCaptures {
    /// An entry is removed when its request is done.
    captured: Mutex<Vec<(SessionId, PromptSlotBound)>>,
    /// Whether evidence of any surface is accepted, as a harness with that
    /// defect does (T-HTEST-2).
    #[cfg(feature = "faults")]
    pub(crate) accepts_any: bool,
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

    /// Holds a capture for each of `parts`, which arrived for `session`,
    /// whose evidence names a surface and a subject that `may_give` admits,
    /// while the returned value lives.
    pub fn hold(&self, may_give: &Commands, session: &SessionId, parts: &[PromptPart]) -> Held<'_> {
        let captures: Vec<(SessionId, PromptSlotBound)> = parts
            .iter()
            .filter_map(|part| {
                part.evidence
                    .as_ref()
                    .filter(|e| e.influence.0.role == part.role.into())
            })
            .filter(|evidence| {
                let influence = &evidence.influence.0;
                may_give.admit(&influence.surface, &influence.subject)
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
        #[cfg(feature = "faults")]
        let held = held || self.accepts_any;
        held.then(|| Capture {
            bound: presented,
            floor: Vec::new(),
        })
    }
}

/// `text` as a direct command that the person `stated` names gave on the
/// command line. Each call is one capture.
pub(crate) fn command(stated: &CommandLine, text: &str) -> Result<PromptPart, String> {
    const SOURCE: &str = "command-line";
    let evidence = PromptEvidence::direct_command(
        CapturedCommand {
            source: SOURCE.into(),
            kernel_name: "cf-harness".into(),
            surface: stated.surface.clone(),
            subject: stated.subject.clone(),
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
    use std::collections::BTreeMap;

    use super::*;

    const ADA: &str = "did:key:z6MkAda";

    fn part(surface: &str, subject: &str) -> PromptPart {
        let stated = CommandLine {
            surface: surface.into(),
            subject: subject.into(),
        };
        command(&stated, "Order two loaves.").unwrap()
    }

    fn may_give(surface: &str, subject: &str) -> Commands {
        Commands(BTreeMap::from([(surface.into(), vec![subject.into()])]))
    }

    #[test]
    fn run_26_a_capture_is_held_for_a_surface_and_a_subject_the_connection_may_speak_for() {
        let captures = HeldCaptures::default();
        let session = SessionId::from("ses_1");
        let accepted = |may_give: &Commands, part: &PromptPart| {
            let _held = captures.hold(may_give, &session, std::slice::from_ref(part));
            captures
                .capture(&session, part.evidence.as_ref().unwrap())
                .is_some()
        };
        let console = may_give("console", ADA);
        let command = part("console", ADA);
        assert!(accepted(&console, &command));
        assert!(!accepted(&Commands::default(), &command));
        assert!(!accepted(&may_give("console", "did:key:z6MkBea"), &command));
        assert!(!accepted(&may_give("other", ADA), &command));
        let context = PromptPart {
            role: PromptRole::Context,
            ..command
        };
        assert!(!accepted(&console, &context));
    }

    #[test]
    fn a_capture_is_of_its_session_and_ends_with_its_request() {
        let captures = HeldCaptures::default();
        let session = SessionId::from("ses_1");
        let parts = [part("console", ADA)];
        let evidence = parts[0].evidence.as_ref().unwrap();
        let console = may_give("console", ADA);
        let first = captures.hold(&console, &session, &parts);
        let second = captures.hold(&console, &session, &parts);
        assert!(captures.capture(&"ses_2".into(), evidence).is_none());
        drop(first);
        assert!(captures.capture(&session, evidence).is_some());
        drop(second);
        assert!(captures.capture(&session, evidence).is_none());
    }

    #[test]
    fn agent_50_each_command_of_the_command_line_is_a_capture_of_its_own() {
        let capture = || part("console", ADA).evidence.unwrap();
        assert_ne!(capture().capture(), capture().capture());
    }
}
