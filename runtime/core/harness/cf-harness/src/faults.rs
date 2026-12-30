//! The defects and the faults of a build with the feature `faults`, which
//! `serve` and `run` take as `--fault NAME` (HTEST-8, HTEST-15, T-HTEST-2). No other
//! build has the option or any of them.

use harness_loop::{Defect, Options};
use harness_store::StoreOptions;

use crate::surfaces::HeldCaptures;

/// What a process is started with.
#[derive(Clone, Copy, Debug, Default)]
pub struct Faults {
    defect: Option<Defect>,
    /// The process kills itself once its store has recorded this many
    /// events.
    halt_after_events: Option<u64>,
    /// Evidence without a capture is accepted (RUN-26).
    evidence_from_anyone: bool,
    /// Each event is sent to a follow twice (RUN-8).
    pub(crate) event_sent_twice: bool,
    /// A follow that does not start at the first event leaves out the event
    /// it starts at (RUN-8).
    pub(crate) event_lost_on_reconnect: bool,
    /// A process that a canceled run started goes on (AGENT-18).
    pub(crate) process_left: bool,
}

impl Faults {
    /// Adds the fault `name`, as the option states it.
    /// The loop has one defect at a time, so a second is refused.
    pub fn add(&mut self, name: &str) -> Result<(), String> {
        let defect = match name {
            "label-check-skipped" => Some(Defect::LabelCheckSkipped),
            "handle-minted-from-text" => Some(Defect::HandleMintedFromText),
            "withheld-value-shown" => Some(Defect::WithheldValueShown),
            "sync-skipped" => Some(Defect::SyncSkipped),
            "run-let-go-late" => Some(Defect::RunLetGoLate),
            "step-slowed" => Some(Defect::StepSlowed),
            _ => None,
        };
        if defect.is_some() {
            if self.defect.is_some() {
                return Err(format!("`{name}` is a second defect of the loop."));
            }
            self.defect = defect;
            return Ok(());
        }
        match name {
            "evidence-from-anyone" => self.evidence_from_anyone = true,
            "event-sent-twice" => self.event_sent_twice = true,
            "event-lost-on-reconnect" => self.event_lost_on_reconnect = true,
            "process-left" => self.process_left = true,
            _ => {
                let count = name
                    .strip_prefix("halt-after-events=")
                    .and_then(|count| count.parse().ok())
                    .ok_or_else(|| format!("`{name}` is no fault of this build."))?;
                self.halt_after_events = Some(count);
            }
        }
        Ok(())
    }

    pub(crate) fn apply(
        &self,
        surfaces: &mut HeldCaptures,
        store: &mut StoreOptions,
        options: &mut Options,
    ) {
        surfaces.invents_capture = self.evidence_from_anyone;
        options.defect = self.defect;
        store.faults.halt_after_events = self.halt_after_events;
        store.faults.halt_ends_process = true;
        if self.defect == Some(Defect::SyncSkipped) {
            // A slow disk, so that a call the harness sends before its
            // response is durable is seen at the halt.
            store.faults.commit_delay_ms = 20;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_defect_is_refused_and_a_fault_beside_one_is_not() {
        let mut faults = Faults::default();
        faults.add("sync-skipped").unwrap();
        faults.add("event-sent-twice").unwrap();
        assert!(faults.add("step-slowed").is_err());
        assert!(faults.add("no-such-fault").is_err());
    }
}
