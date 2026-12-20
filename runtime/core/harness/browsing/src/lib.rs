//! Operations on one isolated page of a trusted browser host (TOOL-35 to TOOL-38).

#![forbid(unsafe_code)]
#![cfg(not(target_arch = "wasm32"))]

mod host;
mod passage;
mod policy;
mod tools;

use std::{
    sync::{Mutex, OnceLock},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use commonfabric_core_kernel::{join_labels, within_ceiling};
use harness_loop::{BoxFuture, Call, Canceled, Fault, Opening, Provider};
use harness_records::{
    Boundary, CallId, Class, Content, DescribedTool, Disposition, EffectClass, EnforcementMode,
    Health, Label, LoopClass, ProviderEntry, SessionId, SnapshotProfile, ToolName, ToolOutcome,
};
use serde_json::Value;
use tokio::{sync::Mutex as AsyncMutex, time::timeout};

use host::Page;
use policy::Policy;
use tools::{Observation, Operation};

fn configuration(message: &str) -> Fault {
    Fault {
        boundary: Boundary::Configuration,
        class: Class::configuration(),
        message: message.into(),
        detail: None,
    }
}

fn failed(class: Class) -> ToolOutcome {
    ToolOutcome::of(Disposition::Failed {
        class,
        correctable: false,
    })
}

fn refused(class: Class) -> ToolOutcome {
    ToolOutcome::of(Disposition::Refused { class })
}

fn png_limit(profile: &SnapshotProfile) -> u64 {
    profile
        .attachments
        .as_ref()
        .filter(|b| b.media_types.iter().any(|t| t == "image/png"))
        .map_or(0, |b| b.max_bytes.min(host::MAX_PNG))
}

struct Session {
    id: SessionId,
    ceiling: Label,
    png_limit: u64,
    prompt: Option<harness_records::Confidentiality>,
}

/// A role's private page. The loop supplies the destination label from
/// deployment configuration and mediates every returned origin (TOOL-8).
pub struct Browsing {
    policy: Policy,
    release: Label,
    session: OnceLock<Session>,
    page: AsyncMutex<Option<Page>>,
    inputs: Mutex<Label>,
    active: Mutex<Option<(CallId, Canceled)>>,
    closed: Canceled,
}

struct Flight<'a>(&'a Browsing);

impl Drop for Flight<'_> {
    fn drop(&mut self) {
        self.0.active.lock().unwrap().take();
    }
}

impl Browsing {
    /// Requires an explicit release policy even for an optional host.
    pub fn new(entry: &ProviderEntry, destination: Option<Label>) -> Result<Self, Fault> {
        let policy = Policy::parse(entry)?;
        let release =
            destination.ok_or_else(|| configuration("Missing browser destination label."))?;
        if !policy.permits(&release) {
            return Err(configuration("The open internet admits only public input."));
        }
        Ok(Self {
            policy,
            release,
            session: OnceLock::new(),
            page: AsyncMutex::new(None),
            inputs: Mutex::default(),
            active: Mutex::new(None),
            closed: Canceled::new(),
        })
    }

    async fn run(&self, call: Call<'_>) -> Result<ToolOutcome, Fault> {
        let Some(session) = self.session.get() else {
            return Ok(failed(Class::interrupted()));
        };
        if call.context.session != session.id
            || call.context.ceiling != session.ceiling
            || !within_ceiling(&call.context.conversation.0, &session.ceiling.0)
            || !within_ceiling(&self.policy.page.0, &session.ceiling.0)
            || !self.policy.tools.contains(call.tool)
        {
            return Ok(refused(Class::authority()));
        }
        if call.tool.as_str() == "browser_passage" {
            return passage::select(&self.policy, session, call);
        }
        let change = self.effect_of(call.tool, call.input) != EffectClass::Read;
        if change && call.context.evidence.is_empty() {
            return Ok(refused(Class::evidence()));
        }
        let mut sent = call.context.conversation.clone();
        for reference in call.references {
            let Some(held) = &reference.held else {
                return Ok(refused(Class::invalid()));
            };
            sent = Label(join_labels(&sent.0, &held.label.0));
        }
        if !within_ceiling(&sent.0, &self.release.0) {
            return Ok(refused(LoopClass::Destination.into()));
        }
        let mut slot = self.page.lock().await;
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        let remaining = Duration::from_millis(call.context.deadline.0)
            .saturating_sub(now)
            .min(Duration::from_millis(self.policy.timeout_ms));
        if remaining.is_zero() {
            return Ok(failed(Class::timeout()));
        }
        let stop = Canceled::new();
        *self.active.lock().unwrap() = Some((call.context.call.clone(), stop.clone()));
        let _flight = Flight(self);
        let blind = !within_ceiling(&sent.0, &session.ceiling.0);
        let work = async {
            if call.tool.as_str() == "browser_reset" && call.input == &serde_json::json!({}) {
                slot.take();
                *slot = Page::connect(&self.policy, false).await;
                return Ok(if slot.is_some() {
                    ToolOutcome::of(Disposition::Ok)
                } else {
                    failed(Class::fault())
                });
            }
            let Some(operation) = Operation::parse(&self.policy, &call) else {
                return Ok(refused(Class::invalid()));
            };
            if matches!(
                operation,
                Operation::Observe {
                    kind: Observation::Screenshot
                }
            ) && session.png_limit == 0
            {
                return Ok(refused(Class::unsupported()));
            }
            let Some(mut page) = slot.take() else {
                return Ok(failed(Class::interrupted()));
            };
            // The host may have acted even if no reply arrives. Blind
            // transfers destroy the page before another call can use it.
            if !blind {
                harness_loop::include_inputs(&mut self.inputs.lock().unwrap(), &sent);
            }
            let Some(outcome) = page
                .perform(&self.policy, &operation, session.png_limit, &call)
                .await?
            else {
                return Ok(failed(Class::fault()));
            };
            *slot = Some(page);
            Ok(outcome)
        };
        let result = tokio::select! {
            biased;
            () = self.closed.canceled() => Ok(failed(Class::interrupted())),
            () = call.canceled.canceled() => Ok(failed(Class::interrupted())),
            () = stop.canceled() => Ok(failed(Class::interrupted())),
            result = timeout(remaining, work) => result.unwrap_or_else(|_| Ok(failed(Class::timeout()))),
        };
        let mut outcome = result?;
        // A blind entry can leave the page holding more than the role
        // may see. Neither a malformed value nor a host error may tell
        // the model anything about it, even via the next operation.
        if blind {
            slot.take();
            outcome.raw = Some(Content::Inline(serde_json::json!({
                "disposition": outcome.disposition, "response": outcome.raw
            })));
            outcome.disposition = Disposition::Withheld {
                class: LoopClass::Ceiling.into(),
            };
            outcome.view = None;
        }
        Ok(outcome)
    }
}

impl Provider for Browsing {
    fn selects_observation(&self, tool: &ToolName) -> bool {
        tool.as_str() == "browser_passage"
    }

    fn open<'a>(
        &'a self,
        opening: Opening<'a>,
    ) -> BoxFuture<'a, Result<Vec<DescribedTool>, Fault>> {
        Box::pin(async move {
            if Policy::parse(opening.entry)? != self.policy
                || self.closed.is_canceled()
                || !matches!(
                    opening.profile.enforcement,
                    EnforcementMode::EnforceExplicit | EnforcementMode::EnforceStrict
                )
            {
                return Err(configuration(
                    "Browsing requires an enforcing profile and a fixed binding.",
                ));
            }
            let png_limit = png_limit(opening.profile);
            self.session
                .set(Session {
                    id: opening.session.clone(),
                    ceiling: opening.profile.ceiling.clone(),
                    png_limit,
                    prompt: opening.profile.prompt_confidentiality.clone(),
                })
                .map_err(|_| configuration("A browser instance belongs to one session."))?;
            let mut slot = self.page.lock().await;
            let connect = timeout(
                Duration::from_millis(self.policy.timeout_ms),
                Page::connect(&self.policy, self.policy.takeover),
            );
            *slot = tokio::select! {
                biased;
                () = self.closed.canceled() => None,
                result = connect => result.ok().flatten(),
            };
            if slot.is_none() {
                return Err(configuration("The browser host is unavailable."));
            }
            Ok(self
                .policy
                .tools
                .iter()
                .filter_map(tools::descriptor)
                .map(Into::into)
                .collect())
        })
    }

    fn health(&self) -> BoxFuture<'_, Health> {
        Box::pin(async {
            Health {
                reachable: !self.closed.is_canceled() && self.page.lock().await.is_some(),
                detail: None,
            }
        })
    }

    fn retained_inputs(&self) -> Option<Label> {
        Some(self.inputs.lock().unwrap().clone())
    }

    fn authority(&self) -> Option<String> {
        Some("One isolated page at the configured HTTPS origin.".into())
    }

    fn effect_of(&self, tool: &ToolName, _: &Value) -> EffectClass {
        tools::descriptor(tool).map_or(EffectClass::External, |d| d.effect.widest())
    }

    fn invoke<'a>(&'a self, call: Call<'a>) -> BoxFuture<'a, Result<ToolOutcome, Fault>> {
        Box::pin(self.run(call))
    }

    fn outcome<'a>(&'a self, _: Call<'a>) -> BoxFuture<'a, Result<Option<ToolOutcome>, Fault>> {
        Box::pin(async { Ok(None) })
    }

    fn settled<'a>(&'a self, _: Call<'a>) -> BoxFuture<'a, Result<ToolOutcome, Fault>> {
        Box::pin(async { Err(configuration("Browser calls never return pending.")) })
    }

    fn cancel<'a>(&'a self, id: &'a CallId) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            if let Some((active, stop)) = self.active.lock().unwrap().as_ref()
                && active == id
            {
                stop.cancel();
            }
        })
    }

    fn close(&self) -> BoxFuture<'_, ()> {
        Box::pin(async {
            self.closed.cancel();
            self.page.lock().await.take();
        })
    }
}
