//! What the binary gives the loop: the configuration's profiles,
//! the factory of tool providers, and the machine's clock.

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
use harness_loop::{BoxFuture, Clock, Fault, Profiles, Provider, Providers};
use harness_records::{
    Boundary, Class, Digest, Profile, ProfileName, ProviderEntry, ProviderSource, SnapshotProfile,
    Timestamp,
};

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

/// Install pinned skills, and make the stores of acquired skills, before any
/// sandbox opens their mount sources.
/// Apply the same order to named and inline profiles before snapshotting.
pub(crate) fn order_providers(profile: &mut Profile) {
    if profile.providers.iter().any(|entry| {
        matches!(&entry.source,
        ProviderSource::BuiltIn { provider, .. } if provider == "sandbox")
    }) {
        profile.providers.sort_by_key(|entry| !matches!(&entry.source,
            ProviderSource::BuiltIn { provider, settings } if provider == "skills" && (settings.contains_key("pins") || settings.contains_key("acquired"))));
    }
}

/// The named profiles of the configuration (AGENT-44).
pub(crate) struct NamedProfiles(pub(crate) BTreeMap<ProfileName, Profile>);

impl Profiles for NamedProfiles {
    fn profile(&self, name: &ProfileName) -> Option<Profile> {
        self.0.get(name).cloned()
    }
}

/// Makes the provider of a profile's entry.
pub(crate) struct ConfiguredProviders {
    pub(crate) work: PathBuf,
    pub(crate) home: PathBuf,
    pub(crate) scripts: BTreeMap<String, Digest>,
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
        Knowledge::validate_child(child, &hidden)?;
        Browsing::validate_child(parent, child)
    }

    fn provider(&self, entry: &ProviderEntry) -> Result<Arc<dyn Provider>, Fault> {
        match &entry.source {
            ProviderSource::ToolEndpoint(_) => Ok(Arc::new(ExternalTools::new(entry)?)),
            ProviderSource::BuiltIn { provider, .. } if provider == "sandbox" => {
                Ok(Arc::new(harness_sandbox::Sandbox::new(entry, &self.work)?))
            }
            ProviderSource::BuiltIn { provider, settings } if provider == "fabric" => {
                Ok(Arc::new(Fabric::new(settings)?))
            }
            ProviderSource::BuiltIn { provider, .. } if provider == "knowledge" => {
                Ok(Arc::new(Knowledge::new(entry, &self.home, &self.work)?))
            }
            ProviderSource::BuiltIn { provider, .. } if provider == "browsing" => {
                Ok(Arc::new(Browsing::new(entry)?))
            }
            ProviderSource::BuiltIn { provider, .. } if provider == "web" => {
                Ok(Arc::new(harness_web::Web::new(entry)?))
            }
            ProviderSource::BuiltIn { provider, .. } if provider == "skills" => {
                harness_skills::provider(entry, &self.home, &self.work, self.scripts.clone())
            }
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

    #[test]
    fn a_misspelled_skills_provider_is_a_configuration_error() {
        use harness_kit::{scenario::kit_base_profile, temp::TempDir};
        use harness_records::ProfileChoice;
        let root = TempDir::new("skills").unwrap();
        let path = root.path().join("skills.json");
        assert!(crate::run::profile_file(&path).is_err());
        let mut profile = kit_base_profile().unwrap();
        profile.skills = vec!["bread".into()];
        profile.providers = vec![
            serde_json::from_value(serde_json::json!({
                "name": "skills",
                "source": {"built_in": {"provider": "misspelled-skills"}},
                "trust": "mediator",
                "tools": ["read_skill_resource"],
                "required": true
            }))
            .unwrap(),
        ];
        crate::private::write(&path, &serde_json::to_vec(&profile).unwrap()).unwrap();
        let ProfileChoice::Inline(profile) = crate::run::profile_file(&path).unwrap() else {
            panic!("expected an inline profile")
        };
        let providers = ConfiguredProviders {
            home: root.path().join("home"),
            work: root.path().join("work"),
            scripts: BTreeMap::new(),
        };
        let Err(problem) = providers.provider(&profile.providers[0]) else {
            panic!("accepted a misspelled provider")
        };
        assert_eq!(problem.class, Class::configuration());
        assert!(problem.message.contains("misspelled-skills"));
    }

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
