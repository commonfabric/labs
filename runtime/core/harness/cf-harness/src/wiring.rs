//! What the binary gives the loop: the configuration's profiles and
//! destinations, the factory of tool providers, and the machine's clock.

use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{Arc, OnceLock},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use harness_browsing::Browsing;
use harness_external_tools::ExternalTools;
use harness_fabric::Fabric;
use harness_knowledge::Knowledge;
use harness_loop::{BoxFuture, Clock, Destinations, Fault, Profiles, Provider, Providers};
use harness_records::{
    Boundary, Class, Destination, Digest, Label, Profile, ProfileName, ProviderEntry,
    ProviderSource, SnapshotProfile, Timestamp,
};

use crate::configuration::DestinationLabels;

/// The providers built into the binary, by the name a profile's entry
/// states, which the capability description lists (RUN-2).
pub(crate) const BUILT_IN_PROVIDERS: &[&str] = &[
    "browsing",
    "fabric",
    "knowledge",
    "sandbox",
    "web",
    "skills",
];

/// Install pinned skills before any sandbox opens their mount sources.
/// Apply the same order to named and inline profiles before snapshotting.
pub(crate) fn order_providers(profile: &mut Profile) {
    if profile.providers.iter().any(|entry| {
        matches!(&entry.source,
        ProviderSource::BuiltIn { provider, .. } if provider == "sandbox")
    }) {
        profile.providers.sort_by_key(|entry| !matches!(&entry.source,
            ProviderSource::BuiltIn { provider, settings } if provider == "skills" && settings.contains_key("pins")));
    }
}

/// The named profiles of the configuration (AGENT-44).
pub(crate) struct NamedProfiles(pub(crate) BTreeMap<ProfileName, Profile>);

impl Profiles for NamedProfiles {
    fn profile(&self, name: &ProfileName) -> Option<Profile> {
        self.0.get(name).cloned()
    }
}

/// The labels of destinations (AGENT-56).
pub(crate) struct LabeledDestinations(pub(crate) DestinationLabels);

impl Destinations for LabeledDestinations {
    fn label(&self, destination: &Destination) -> Option<Label> {
        self.0.label(destination)
    }
}

/// Makes the provider of a profile's entry.
pub(crate) struct ConfiguredProviders {
    pub(crate) work: PathBuf,
    pub(crate) destinations: DestinationLabels,
    pub(crate) home: PathBuf,
    pub(crate) scripts: BTreeMap<String, Digest>,
    /// What reading runs' agents answered, which every browsing provider of
    /// the harness shares.
    pub(crate) readings: Arc<harness_browsing::Readings>,
}

impl Providers for ConfiguredProviders {
    fn validate(&self, entry: &ProviderEntry) -> Result<(), Fault> {
        if matches!(&entry.source, ProviderSource::BuiltIn { provider, .. } if BUILT_IN_PROVIDERS.contains(&provider.as_str()))
        {
            self.provider(entry)?;
        }
        Ok(())
    }

    fn validate_child(
        &self,
        parent: &SnapshotProfile,
        child: &SnapshotProfile,
    ) -> Result<(), Fault> {
        let hidden = harness_sandbox::Sandbox::validate_child(parent, child)?;
        Knowledge::validate_child(child, &hidden)
    }

    fn provider(&self, entry: &ProviderEntry) -> Result<Arc<dyn Provider>, Fault> {
        let destination = || {
            entry
                .destination
                .as_ref()
                .and_then(|d| self.destinations.label(d))
        };
        match &entry.source {
            ProviderSource::ToolEndpoint(_) => Ok(Arc::new(ExternalTools::new(entry)?)),
            ProviderSource::BuiltIn { provider, .. } if provider == "sandbox" => Ok(Arc::new(
                harness_sandbox::Sandbox::new(entry, &self.work)?
                    .with_release(destination().unwrap_or_default()),
            )),
            ProviderSource::BuiltIn { provider, settings } if provider == "fabric" => {
                Ok(Arc::new(Fabric::new(settings)?))
            }
            ProviderSource::BuiltIn { provider, .. } if provider == "knowledge" => {
                Ok(Arc::new(Knowledge::new(entry, &self.home, &self.work)?))
            }
            ProviderSource::BuiltIn { provider, .. } if provider == "browsing" => Ok(Arc::new(
                Browsing::new(entry, None)?.with_readings(self.readings.clone()),
            )),
            ProviderSource::BuiltIn { provider, .. } if provider == "web" => {
                Ok(Arc::new(harness_web::Web::new(entry)?))
            }
            ProviderSource::BuiltIn { provider, .. } if provider == "skills" => Ok(Arc::new(
                harness_skills::Skills::new(entry, &self.home, &self.work, self.scripts.clone())?,
            )),
            ProviderSource::BuiltIn { provider, .. } => {
                let shown: String = provider.chars().take(80).collect();
                Err(Fault {
                    boundary: Boundary::Configuration,
                    class: Class::configuration(),
                    message: format!("This harness has no built-in provider {shown:?}."),
                    detail: None,
                })
            }
        }
    }
}

/// How long a wait on the machine's clock goes on before it reads the clock
/// again.
const LOOK_AGAIN: Duration = Duration::from_secs(1);

/// Process-wide monotonic origin for active runtime tracking.
/// `std::time::Instant` pauses during system sleep (`CLOCK_UPTIME_RAW` on
/// macOS, `CLOCK_MONOTONIC` on Linux), keeping run `elapsed_ms` budgets immune
/// to laptop sleep/wake jumps.
fn active_origin() -> Instant {
    static ORIGIN: OnceLock<Instant> = OnceLock::new();
    *ORIGIN.get_or_init(Instant::now)
}

/// The machine's clock.
#[derive(Clone, Copy, Debug)]
pub(crate) struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> Timestamp {
        Timestamp(
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |since| since.as_millis() as u64),
        )
    }

    fn at(&self, time: Timestamp) -> BoxFuture<'static, ()> {
        let clock = *self;
        Box::pin(async move {
            // The wait is on the clock of the machine and the sleep on a
            // timer that a change of that clock, or the machine's own sleep,
            // does not move. So the clock is read again after each.
            loop {
                let left = time.0.saturating_sub(clock.now().0);
                if left == 0 {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(left).min(LOOK_AGAIN)).await;
            }
        })
    }

    fn active_ms(&self) -> u64 {
        active_origin().elapsed().as_millis() as u64
    }

    fn at_active(&self, at_ms: u64) -> BoxFuture<'static, ()> {
        let target = active_origin()
            .checked_add(Duration::from_millis(at_ms))
            .map(tokio::time::Instant::from_std);
        Box::pin(async move {
            match target {
                Some(deadline) => tokio::time::sleep_until(deadline).await,
                None => std::future::pending().await,
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn system_clock_active_time_is_monotonic_and_wakes() {
        let clock = SystemClock;
        let start = clock.active_ms();
        clock.at_active(start.saturating_add(15)).await;
        let end = clock.active_ms();
        assert!(
            end >= start + 15,
            "expected active_ms >= {}, got {end}",
            start + 15
        );
    }
}
