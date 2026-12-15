//! The defects and the faults of a build with the feature `faults`, which
//! `serve` takes as `--fault NAME` (HTEST-8, HTEST-15, T-HTEST-2). No other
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
    /// Evidence of any surface is accepted (RUN-26).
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
    pub fn add(&mut self, name: &str) -> Result<(), String> {
        match name {
            "label-check-skipped" => self.defect = Some(Defect::LabelCheckSkipped),
            "handle-minted-from-text" => self.defect = Some(Defect::HandleMintedFromText),
            "withheld-value-shown" => self.defect = Some(Defect::WithheldValueShown),
            "sync-skipped" => self.defect = Some(Defect::SyncSkipped),
            "step-slowed" => self.defect = Some(Defect::StepSlowed),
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
        surfaces.accepts_any = self.evidence_from_anyone;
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
