//! Keeps the identifiers with which a deployment stored answers under
//! `sinks`. Nothing in this index can send a request.

use super::{SinkId, service_id};
use crate::{
    HostResult,
    auth::{decode_hex, parse_did},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

#[derive(Deserialize)]
struct Sink {
    space: String,
    sink_id: String,
    connector: Connector,
    bindings: Vec<Binding>,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Connector {
    Http {
        response_headers: Option<Vec<String>>,
    },
    Model {},
}

#[derive(Deserialize)]
struct Binding {
    effect: u32,
    name: String,
    site: String,
}

/// The locked site includes the lineage and survives a change of plan.
#[derive(Deserialize, Serialize, Eq, PartialEq, Ord, PartialOrd)]
struct Site {
    space: [u8; 32],
    effect: u32,
    site: [u8; 32],
}

#[derive(Clone, Deserialize, Serialize, PartialEq)]
pub(crate) struct Destination {
    name: String,
    pub service: SinkId,
    pub sink: SinkId,
}

#[derive(Default, Deserialize, Serialize)]
pub(crate) struct Answers(BTreeMap<Site, Option<Destination>>);

impl Answers {
    /// Remember the first set of bindings across the switch to `services`.
    /// Keep no addresses, credentials or grants. A deployment can also
    /// have an incomplete or unused `sinks` entry.
    pub(crate) fn open(data: &Path, sinks: Option<serde_json::Value>) -> HostResult<Self> {
        let path = data.join("answer-sites.msgpack");
        match fs::read(&path) {
            Ok(bytes) => return Ok(rmp_serde::from_slice(&bytes)?),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
        let mut answers = Self::default();
        if let Some(serde_json::Value::Array(entries)) = sinks {
            for entry in entries {
                if let Ok(sink) = serde_json::from_value(entry) {
                    answers.add(sink);
                }
            }
        }
        if !answers.0.is_empty() {
            let mut file = tempfile::NamedTempFile::new_in(data)?;
            rmp_serde::encode::write(&mut file, &answers)?;
            file.as_file().sync_all()?;
            file.persist_noclobber(path)?;
        }
        Ok(answers)
    }

    fn add(&mut self, sink: Sink) {
        let (Some(space), Some(id)) = (parse_did(&sink.space), decode_hex(&sink.sink_id)) else {
            return;
        };
        let (kind, headers) = match sink.connector {
            Connector::Http { response_headers } => (
                "http",
                response_headers
                    .map(|names| names.into_iter().map(|n| n.to_ascii_lowercase()).collect()),
            ),
            Connector::Model {} => ("model", None),
        };
        for binding in sink.bindings {
            let Some(site) = decode_hex(&binding.site) else {
                continue;
            };
            let site = Site {
                space: space.digest(),
                effect: binding.effect,
                site,
            };
            let dest = Destination {
                service: service_id(&binding.name, kind, headers.as_ref()),
                name: binding.name,
                sink: id,
            };
            // Two destinations at one site leave no way to tell whose answer it is.
            self.0
                .entry(site)
                .and_modify(|entry| {
                    if entry.as_ref() != Some(&dest) {
                        *entry = None;
                    }
                })
                .or_insert(Some(dest));
        }
    }

    /// A page can ask again by name while its reservation stays with the
    /// sink. Each binding of that sink in the space needs its own service.
    pub(super) fn migrated(
        &self,
        configured: impl Fn(SinkId) -> bool,
    ) -> BTreeSet<([u8; 32], SinkId)> {
        let mut present = BTreeSet::new();
        let mut missing = BTreeSet::new();
        for (site, dest) in &self.0 {
            if let Some(dest) = dest {
                let key = (site.space, dest.sink);
                if configured(dest.service) {
                    present.insert(key);
                } else {
                    missing.insert(key);
                }
            }
        }
        present.retain(|key| !missing.contains(key));
        present
    }

    pub(crate) fn get(
        &self,
        space: [u8; 32],
        effect: u32,
        site: [u8; 32],
        name: &[u8],
        service: Option<SinkId>,
    ) -> Option<&Destination> {
        let dest = self
            .0
            .get(&Site {
                space,
                effect,
                site,
            })?
            .as_ref()?;
        if name != dest.name.as_bytes() {
            return None;
        }
        service.is_none_or(|id| id == dest.service).then_some(dest)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::did;
    use serde_json::json;

    #[test]
    fn only_the_same_service_at_the_bound_site_keeps_its_answers() -> HostResult<()> {
        let data = tempfile::tempdir()?;
        let sinks = json!([{
            "space": did(&[1; 32]),
            "sink_id": "07".repeat(32),
            "connector": {"http": {"methods": ["GET"], "response_headers": ["X-Count"]}},
            "bindings": [{
                "plan_hash": "02".repeat(32),
                "effect": 3,
                "site": "04".repeat(32),
                "name": "one"
            }]
        }]);
        let headers = ["x-count".into()].into();
        let service = service_id("one", "http", Some(&headers));
        let first = Answers::open(data.path(), Some(sinks))?;
        let lookup =
            |answers: &Answers, id| answers.get([1; 32], 3, [4; 32], b"one", id).map(|d| d.sink);
        assert_eq!(lookup(&first, None), Some([7; 32]));
        let mut next = Answers::open(data.path(), None)?;
        let migrated = |answers: &Answers| answers.migrated(|id| id == service);
        assert_eq!(migrated(&next), BTreeSet::from([([1; 32], [7; 32])]));
        assert!(next.migrated(|_| false).is_empty());
        assert_eq!(lookup(&next, Some(service)), Some([7; 32]));
        for other in [
            service_id("two", "http", Some(&headers)),
            service_id("one", "http", None),
            service_id("one", "model", None),
        ] {
            assert_eq!(lookup(&next, Some(other)), None);
        }
        assert!(next.get([1; 32], 3, [4; 32], b"two", None).is_none());
        for (space, effect, site) in [(0, 3, 4), (1, 0, 4), (1, 3, 0)] {
            assert!(
                next.get([space; 32], effect, [site; 32], b"one", Some(service))
                    .is_none()
            );
        }
        next.add(serde_json::from_value(json!({
            "space": did(&[1; 32]),
            "sink_id": "07".repeat(32),
            "connector": {"http": {}},
            "bindings": [{"effect": 5, "site": "06".repeat(32), "name": "other"}]
        }))?);
        assert!(migrated(&next).is_empty());
        Ok(())
    }
}
