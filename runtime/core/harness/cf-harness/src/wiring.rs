//! What the binary gives the loop: the configuration's profiles and
//! destinations, the factory of tool providers, and the machine's clock.

use std::{
    collections::BTreeMap,
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use harness_external_tools::ExternalTools;
use harness_loop::{BoxFuture, Clock, Destinations, Fault, Profiles, Provider, Providers};
use harness_records::{
    Boundary, Class, Destination, Label, Profile, ProfileName, ProviderEntry, ProviderSource,
    Timestamp,
};

use crate::configuration::DestinationLabels;

/// The providers built into the binary, by the name a profile's entry
/// states, which the capability description lists (RUN-2).
pub(crate) const BUILT_IN_PROVIDERS: &[&str] = &[];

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
pub(crate) struct ConfiguredProviders;

impl Providers for ConfiguredProviders {
    fn provider(&self, entry: &ProviderEntry) -> Result<Arc<dyn Provider>, Fault> {
        match &entry.source {
            ProviderSource::ToolEndpoint(_) => Ok(Arc::new(ExternalTools::new(entry)?)),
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
        let left = Duration::from_millis(time.0.saturating_sub(self.now().0));
        Box::pin(tokio::time::sleep(left))
    }
}
