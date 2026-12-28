//! Configuration binds a browser to one exact HTTPS origin. The host can
//! narrow the destinations further, but cannot supply a label or a grant.

use std::net::SocketAddr;

use commonfabric_core_kernel::{valid_fetch_url, within_ceiling};
use harness_loop::Fault;
use harness_records::{
    Destination, Label, ProviderEntry, ProviderSource, SnapshotProfile, ToolName, TrustKind,
};
use serde::Deserialize;
use serde_json::Value;

use crate::{Browsing, configuration, png_limit, tools};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Settings {
    person: Option<String>,
    #[serde(default)]
    locked_down: bool,
    #[serde(default)]
    takeover: bool,
    host: SocketAddr,
    site: String,
    timeout_ms: Option<u64>,
}

#[derive(PartialEq, Eq)]
pub(crate) struct Policy {
    pub person: Option<String>,
    pub locked_down: bool,
    pub takeover: bool,
    pub host: SocketAddr,
    pub site: String,
    pub timeout_ms: u64,
    pub tools: Vec<ToolName>,
    pub page: Label,
    destination: Destination,
}

fn valid_site(site: &str) -> bool {
    let Some(domain) = site.strip_prefix("https://") else {
        return false;
    };
    let suffix = domain.rsplit('.').next().unwrap_or_default();
    valid_fetch_url(site)
        && domain.contains('.')
        && domain
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'.')
        && suffix.bytes().all(|b| b.is_ascii_lowercase())
        && !matches!(
            suffix,
            "localhost" | "local" | "internal" | "lan" | "home" | "arpa" | "onion"
        )
}

impl Policy {
    pub fn parse<S>(entry: &ProviderEntry<S>) -> Result<Self, Fault> {
        let ProviderSource::BuiltIn { provider, settings } = &entry.source else {
            return Err(configuration("Expected a built-in browser."));
        };
        let Settings {
            person,
            locked_down,
            takeover,
            host,
            site,
            timeout_ms,
        } = serde_json::from_value(Value::Object(settings.clone()))
            .map_err(|_| configuration("Invalid browser host settings."))?;
        let timeout_ms = timeout_ms.unwrap_or(15_000);
        if provider != "browsing"
            || takeover && !locked_down
            || locked_down && !matches!(entry.destination, Some(Destination::Site { .. }))
            || entry
                .tools
                .iter()
                .any(|name| name.as_str() == "browser_passage")
                && person.as_ref().is_none_or(|p| p.trim().is_empty())
            || !host.ip().is_loopback()
            || host.port() == 0
            || !(1..=60_000).contains(&timeout_ms)
            || !valid_site(&site)
        {
            return Err(configuration(
                "Browsing requires a loopback host, an HTTPS site and a bounded timeout.",
            ));
        }
        let destination = entry
            .destination
            .clone()
            .ok_or_else(|| configuration("Missing browser destination."))?;
        let offline = site.ends_with(".test");
        let matches_site = match &destination {
            Destination::Site { site: target } => target == &site,
            Destination::OpenInternet {} => !offline,
            Destination::ToolEndpoint {} => offline,
        };
        let page = entry
            .default_label
            .clone()
            .ok_or_else(|| configuration("Missing browser page label."))?;
        if !matches_site
            || entry.trust != TrustKind::LabeledByOrigin
            || !page.0.integrity.is_empty()
            || entry
                .tools
                .iter()
                .any(|name| tools::descriptor(name).is_none())
        {
            return Err(configuration(
                "Browsing requires matching destinations, origin labeling and known page operations.",
            ));
        }
        Ok(Self {
            person,
            locked_down,
            takeover,
            host,
            site,
            timeout_ms,
            tools: entry.tools.clone(),
            page,
            destination,
        })
    }

    pub fn allows(&self, url: &str) -> bool {
        url.len() <= 8192
            && valid_fetch_url(url)
            && url
                .strip_prefix(&self.site)
                .is_some_and(|tail| tail.is_empty() || tail.starts_with('/'))
    }

    /// A reserved test origin has no network route. Every live page uses
    /// the same public-address checks as an anonymous web read.
    pub async fn pin(&self) -> Result<Option<SocketAddr>, ()> {
        if self.site.ends_with(".test") {
            return Ok(None);
        }
        commonfabric_core_fetch::public_address(&self.site["https://".len()..], 443)
            .await
            .map(Some)
            .ok_or(())
    }

    pub fn permits(&self, label: &Label) -> bool {
        !matches!(self.destination, Destination::OpenInternet {})
            || within_ceiling(&label.0, &Label::default().0)
    }
}

impl Browsing {
    /// A parent may delegate to a browsing task without having its tools.
    /// Roles within that task can narrow its binding and tools. They
    /// always get a fresh page, even when they use the same host.
    pub fn validate_child(parent: &SnapshotProfile, child: &SnapshotProfile) -> Result<(), Fault> {
        fn bindings(profile: &SnapshotProfile) -> Result<Vec<Policy>, Fault> {
            profile.providers.iter().filter(|entry| {
                matches!(&entry.source, ProviderSource::BuiltIn { provider, .. } if provider == "browsing")
            }).map(Policy::parse).collect()
        }
        let parents = bindings(parent)?;
        for role in bindings(child)? {
            if !parents.is_empty()
                && !parents.iter().any(|task| {
                    role.site == task.site
                        && role.person == task.person
                        && role.locked_down == task.locked_down
                        && role.takeover == task.takeover
                        && role.host == task.host
                        && role.destination == task.destination
                        && role.timeout_ms <= task.timeout_ms
                        && role.tools.iter().all(|tool| task.tools.contains(tool))
                        && within_ceiling(&task.page.0, &role.page.0)
                        && (!role.tools.iter().any(|t| t.as_str() == "browser_observe")
                            || png_limit(child) <= png_limit(parent))
                })
            {
                return Err(configuration("A browser role exceeds its task's binding."));
            }
        }
        Ok(())
    }
}
