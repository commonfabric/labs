//! Session tools for searching local documentation and a signed pattern index.
//!
//! Use two entries of the built-in `knowledge` to offer both sources.
//! Local search takes `roots` and trust `mediator`. The index takes an
//! `endpoint` URL, an `identity` seed file, trust `labeled-by-origin`
//! and a destination. Each entry requires a default label. Keeping these
//! separate lets the loop check egress only for calls that leave the host.

#![forbid(unsafe_code)]
#![cfg(not(target_arch = "wasm32"))]

mod corpus;
mod index;

use std::{
    path::{Component, Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use harness_loop::{BoxFuture, Call, Canceled, Fault, Opening, Provider};
use harness_records::*;
use serde::Deserialize;
use serde_json::{Value, json};

const DOCS: &str = "search_docs";
const SEARCH: &str = "search_patterns";
const SOURCE: &str = "read_pattern_source";
const FEEDBACK: &str = "record_pattern_feedback";
const PATTERN: &str = "indexed-pattern";
const RESULTS: usize = 10;
const VIEW_BYTES: u64 = 64 * 1024;
const TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Deserialize)]
#[serde(untagged, deny_unknown_fields)]
enum Settings {
    Docs { roots: Vec<PathBuf> },
    Index { endpoint: String, identity: PathBuf },
}

enum Source {
    Docs {
        roots: Vec<PathBuf>,
        excluded: [PathBuf; 2],
        label: Label,
    },
    Index {
        endpoint: index::Endpoint,
        identity: PathBuf,
    },
}

enum Opened {
    Docs(corpus::Corpus),
    Index(Box<index::Index>),
}

/// One session's documentation corpus or pattern index (TOOL-33).
pub struct Knowledge {
    source: Source,
    opened: Mutex<Option<Arc<Opened>>>,
}

fn config(message: &str) -> Fault {
    Fault {
        boundary: Boundary::Configuration,
        class: Class::configuration(),
        message: message.into(),
        detail: None,
    }
}

fn failed(class: Class) -> ToolOutcome {
    ToolOutcome::of(Disposition::Failed {
        correctable: class == Class::invalid(),
        class,
    })
}

fn success(fields: Value) -> ToolOutcome {
    let mut result = ToolOutcome::of(Disposition::Ok);
    result.raw = Some(Content::Inline(fields.clone()));
    result.view = Some(ModelView {
        fields: Some(fields),
        ..Default::default()
    });
    result
}

/// Describes a closed input object. Pattern references are resolved by the
/// loop before a call can reach the index.
fn describe(name: &str, title: &str, description: &str, properties: Value) -> DescribedTool {
    let required: Vec<_> = properties.as_object().unwrap().keys().collect();
    let references = if matches!(name, SOURCE | FEEDBACK) {
        vec![ReferencePosition {
            pointer: "/pattern".into(),
            kind: Some(PATTERN.into()),
        }]
    } else {
        vec![]
    };
    DescribedTool {
        sink: None,
        label: Some(Label::default()),
        descriptor: ToolDescriptor {
            name: ToolName::new(name).unwrap(),
            title: title.into(),
            description: description.into(),
            input_schema: json!({"type":"object", "properties":properties, "required":required, "additionalProperties":false}),
            references,
            effect: if name == FEEDBACK {
                ToolEffect::External
            } else {
                ToolEffect::Read
            },
            concurrent: false,
            repeatable_for_ms: None,
            runs_in: if name == DOCS {
                RunsIn::Process
            } else {
                RunsIn::Service
            },
            owes: vec![],
            view_bytes: Some(VIEW_BYTES),
        },
    }
}

fn tools(local: bool) -> Vec<DescribedTool> {
    let query = json!({"query":{"type":"string","minLength":1,"maxLength":256}});
    if local {
        return vec![describe(
            DOCS,
            "Search documentation",
            "Find quoted passages containing a phrase in the configured documentation.",
            query,
        )];
    }
    vec![
        describe(
            SEARCH,
            "Search patterns",
            "Find indexed patterns by query. Use a returned handle for source or feedback.",
            query,
        ),
        describe(
            SOURCE,
            "Read pattern source",
            "Read the quoted source of an indexed pattern by handle.",
            json!({"pattern":{"type":"string"}}),
        ),
        describe(
            FEEDBACK,
            "Record pattern feedback",
            "Send feedback on an indexed pattern by handle.",
            json!({"pattern":{"type":"string"},"feedback":{"type":"string","minLength":1,"maxLength":4096}}),
        ),
    ]
}

fn settings<S>(entry: &ProviderEntry<S>) -> Result<Settings, Fault> {
    let ProviderSource::BuiltIn { settings, .. } = &entry.source else {
        return Err(config("Expected a built-in knowledge provider."));
    };
    serde_json::from_value(Value::Object(settings.clone()))
        .map_err(|_| config("Expected documentation roots or an index endpoint and identity."))
}

fn absolute_path(path: &Path) -> bool {
    path.is_absolute()
        && path.parent().is_some()
        && !path.as_os_str().as_encoded_bytes().contains(&0)
        && !path.components().any(|c| c == Component::ParentDir)
}

impl Knowledge {
    /// Checks configuration without opening files or contacting the index.
    pub fn new(entry: &ProviderEntry, home: &Path, work_root: &Path) -> Result<Self, Fault> {
        let Some(label) = &entry.default_label else {
            return Err(config("Knowledge requires an explicit default label."));
        };
        if !label.0.integrity.is_empty() {
            return Err(config("Knowledge labels cannot assert integrity."));
        }
        let source = match settings(entry)? {
            Settings::Docs { roots } => {
                if entry.trust != TrustKind::Mediator {
                    return Err(config("Documentation requires mediator trust."));
                }
                corpus::validate(&roots)?;
                Source::Docs {
                    roots,
                    excluded: [home.into(), work_root.into()],
                    label: label.clone(),
                }
            }
            Settings::Index { endpoint, identity } => {
                if entry.trust != TrustKind::LabeledByOrigin || !absolute_path(&identity) {
                    return Err(config(
                        "The index requires origin labeling and an absolute identity path without parent traversal.",
                    ));
                }
                Source::Index {
                    endpoint: index::endpoint(&endpoint, entry.destination.as_ref())?,
                    identity,
                }
            }
        };
        Ok(Self {
            source,
            opened: Mutex::new(None),
        })
    }

    /// Rejects any documentation tree that would expose a parent sandbox mask.
    pub fn validate_child(child: &SnapshotProfile, hidden: &[PathBuf]) -> Result<(), Fault> {
        if !hidden.is_empty() {
            for entry in &child.providers {
                if matches!(&entry.source, ProviderSource::BuiltIn { provider, .. } if provider == "knowledge")
                    && let Settings::Docs { roots } = settings(entry)?
                {
                    corpus::disjoint(&roots, hidden)?;
                }
            }
        }
        Ok(())
    }

    async fn execute(&self, call: Call<'_>) -> Result<ToolOutcome, Class> {
        let opened = self
            .opened
            .lock()
            .unwrap()
            .clone()
            .ok_or_else(Class::fault)?;
        let name = call.tool.as_str();
        if matches!(name, DOCS | SEARCH)
            && call.input["query"]
                .as_str()
                .is_none_or(|q| q.trim().is_empty() || q.chars().count() > 256)
        {
            return Err(Class::invalid());
        }
        match opened.as_ref() {
            Opened::Docs(docs) if name == DOCS => {
                docs.search(call.input["query"].as_str().unwrap()).await
            }
            Opened::Index(index) if matches!(name, SEARCH | SOURCE | FEEDBACK) => {
                index.invoke(call).await
            }
            _ => Err(Class::invalid()),
        }
    }
}

/// Drops the active request or filesystem walk at the first bound.
async fn bounded(
    canceled: &Canceled,
    left: Duration,
    work: impl Future<Output = Result<ToolOutcome, Class>>,
) -> ToolOutcome {
    if left.is_zero() {
        return failed(Class::timeout());
    }
    tokio::select! {
        biased;
        () = canceled.canceled() => failed(Class::interrupted()),
        () = tokio::time::sleep(left) => failed(Class::timeout()),
        result = work => result.unwrap_or_else(failed),
    }
}

impl Provider for Knowledge {
    fn open<'a>(
        &'a self,
        _opening: Opening<'a>,
    ) -> BoxFuture<'a, Result<Vec<DescribedTool>, Fault>> {
        Box::pin(async move {
            let opened = match &self.source {
                Source::Docs {
                    roots,
                    excluded,
                    label,
                } => Opened::Docs(corpus::Corpus::open(roots, label.clone(), excluded)?),
                Source::Index { endpoint, identity } => {
                    Opened::Index(Box::new(index::Index::open(endpoint, identity)?))
                }
            };
            let descriptors = tools(matches!(opened, Opened::Docs(_)));
            *self.opened.lock().unwrap() = Some(Arc::new(opened));
            Ok(descriptors)
        })
    }

    fn health(&self) -> BoxFuture<'_, Health> {
        Box::pin(async move {
            let opened = self.opened.lock().unwrap().clone();
            let reachable = match opened.as_deref() {
                None => false,
                Some(Opened::Docs(_)) => true,
                Some(Opened::Index(index)) => matches!(
                    tokio::time::timeout(TIMEOUT, index.connect()).await,
                    Ok(Ok(_))
                ),
            };
            Health {
                reachable,
                detail: None,
            }
        })
    }

    fn authority(&self) -> Option<String> {
        Some(match &self.source {
            Source::Docs { .. } => "Read access to configured documentation roots".into(),
            Source::Index { endpoint, .. } => format!("Agent signature at {}", endpoint.url),
        })
    }

    fn effect_of(&self, tool: &ToolName, _: &Value) -> EffectClass {
        if tool.as_str() == FEEDBACK {
            EffectClass::External
        } else {
            EffectClass::Read
        }
    }

    fn invoke<'a>(&'a self, call: Call<'a>) -> BoxFuture<'a, Result<ToolOutcome, Fault>> {
        Box::pin(async move {
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default();
            let left = Duration::from_millis(call.context.deadline.0)
                .saturating_sub(now)
                .min(TIMEOUT);
            Ok(bounded(call.canceled, left, self.execute(call)).await)
        })
    }

    fn outcome<'a>(&'a self, _: Call<'a>) -> BoxFuture<'a, Result<Option<ToolOutcome>, Fault>> {
        Box::pin(async { Ok(None) })
    }

    fn settled<'a>(&'a self, _: Call<'a>) -> BoxFuture<'a, Result<ToolOutcome, Fault>> {
        Box::pin(async { Ok(failed(Class::unsupported())) })
    }

    fn cancel<'a>(&'a self, _: &'a CallId) -> BoxFuture<'a, ()> {
        Box::pin(async {})
    }

    fn close(&self) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            *self.opened.lock().unwrap() = None;
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::future::{pending, ready};

    #[tokio::test]
    async fn a_canceled_or_expired_call_never_starts_and_a_stalled_call_times_out() {
        let canceled = Canceled::new();
        canceled.cancel();
        let never_start = async { panic!("work started after cancellation") };
        let outcome = bounded(&canceled, TIMEOUT, never_start).await;
        assert_eq!(outcome, failed(Class::interrupted()));
        let live = Canceled::new();
        let expired = bounded(&live, Duration::ZERO, ready(Ok(success(json!({}))))).await;
        assert_eq!(expired, failed(Class::timeout()));
        let late = bounded(&live, Duration::from_millis(1), pending()).await;
        assert_eq!(late, failed(Class::timeout()));
    }

    fn configured(entry: &ProviderEntry) -> Result<Knowledge, Fault> {
        Knowledge::new(entry, Path::new("/home"), Path::new("/store"))
    }

    fn index_entry(url: &str) -> ProviderEntry {
        serde_json::from_value(json!({
            "name":"index","required":false,"tools":["search_patterns"],
            "source":{"built_in":{"provider":"knowledge","settings":{
                "endpoint":url,"identity":"/keys/agent"}}},
            "default_label":{"confidentiality":[],"integrity":[]},"trust":"labeled-by-origin"
        }))
        .unwrap()
    }

    #[test]
    fn open_internet_requires_https_and_a_public_host() {
        let mut entry = index_entry("https://example.org/index");
        entry.destination = Some(Destination::OpenInternet {});
        assert!(configured(&entry).is_ok());
        for url in [
            "http://127.0.0.1:8080/index",
            "http://[::1]:8080/index",
            "https://127.0.0.1/index",
            "https://169.254.169.254/index",
            "https://10.0.0.1/index",
            "https://localhost/index",
            "https://[::ffff:127.0.0.1]/index",
        ] {
            let mut entry = index_entry(url);
            entry.destination = Some(Destination::OpenInternet {});
            assert!(configured(&entry).is_err(), "{url}");
        }
    }

    #[test]
    fn tool_endpoints_allow_literal_loopback_on_both_families() {
        for url in ["http://127.0.0.1:8080/index", "http://[::1]:8080/index"] {
            let mut entry = index_entry(url);
            entry.destination = Some(Destination::ToolEndpoint {});
            assert!(configured(&entry).is_ok(), "{url}");
        }
    }

    #[test]
    fn index_settings_forbid_parent_traversal_nuls_and_integrity_claims() {
        let mut entry = index_entry("https://example.org/index");
        entry.destination = Some(Destination::ToolEndpoint {});
        for path in ["/keys/../agent", "/keys/agent\0"] {
            let mut invalid = entry.clone();
            let ProviderSource::BuiltIn { settings, .. } = &mut invalid.source else {
                unreachable!()
            };
            settings.insert("identity".into(), json!(path));
            assert!(configured(&invalid).is_err(), "{path}");
        }
        entry.default_label = Some(
            serde_json::from_value(json!({
                "confidentiality":[], "integrity":[{"authored_by":{"sender":"test"}}]
            }))
            .unwrap(),
        );
        assert!(configured(&entry).is_err());
    }

    #[test]
    fn an_index_requires_a_destination_and_origin_labeling() {
        let mut entry = index_entry("https://example.org/index");
        assert!(configured(&entry).is_err());
        entry.destination = Some(Destination::ToolEndpoint {});
        assert!(configured(&entry).is_ok());
        entry.trust = TrustKind::Mediator;
        assert!(configured(&entry).is_err());
    }
}
