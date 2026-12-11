//! A directory entry holds the path and can reopen the space on first use.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, Mutex},
    time::{Duration, Instant},
};

use crate::{
    Failure, Program, Result, Store, ViewQuery, authenticated, session_role::Session,
    store::ImageCandidate, with_open_store,
};
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Manifest {
    pub spaces: Vec<String>,
    #[serde(default)]
    pub bindings: Vec<crate::binding::Spec>,
    #[serde(default)]
    pub rules: Vec<crate::rules::Rule>,
    #[serde(default = "default_idle_seconds")]
    pub idle_seconds: u64,
}

fn default_idle_seconds() -> u64 {
    60
}

impl Manifest {
    pub(crate) fn lock(path: &Path) -> std::io::Result<std::fs::File> {
        let file = std::fs::File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path.join(".directory.lock"))?;
        file.try_lock().map_err(std::io::Error::from)?;
        Ok(file)
    }

    pub(crate) fn load(path: &Path) -> std::result::Result<Self, Box<dyn std::error::Error>> {
        let manifest: Self = serde_json::from_slice(&std::fs::read(path.join("spaces.json"))?)?;
        let mut seen = std::collections::BTreeSet::new();
        if manifest.spaces.is_empty() || manifest.idle_seconds == 0 {
            return Err("The directory needs named spaces and a positive idle time".into());
        }
        for name in &manifest.spaces {
            if !valid_name(name) || !seen.insert(name) {
                return Err("Directory space names must be unique lowercase slugs".into());
            }
        }
        let mut rules = std::collections::BTreeSet::new();
        if manifest.rules.len() > 256
            || !manifest.rules.iter().all(|rule| {
                rule.validate(&manifest.spaces)
                    && rule.digest().is_ok_and(|digest| rules.insert(digest))
            })
        {
            return Err("Invalid or duplicate public rule".into());
        }
        Ok(manifest)
    }
}

pub(super) fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
}

struct Slot {
    open: Option<Store>,
    touched: Instant,
}

enum ViewStart<T, F> {
    Ready(T),
    Cold(ViewQuery, Option<String>, F),
}

pub(crate) struct Space {
    path: PathBuf,
    programs: Arc<BTreeMap<String, Program>>,
    effect_fixture: Option<Arc<crate::effects::Fixture>>,
    rules: Arc<[crate::rules::Rule]>,
    public_changes: tokio::sync::broadcast::Sender<()>,
    changes: Mutex<BTreeMap<String, tokio::sync::broadcast::Sender<()>>>,
    slot: Mutex<Slot>,
    image_demand: Arc<tokio::sync::Mutex<()>>,
}

impl Space {
    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    pub(crate) fn parked(path: PathBuf, programs: Arc<BTreeMap<String, Program>>) -> Self {
        Self::parked_with_effects(path, programs, None)
    }

    pub(crate) fn parked_with_effects(
        path: PathBuf,
        programs: Arc<BTreeMap<String, Program>>,
        effect_fixture: Option<Arc<crate::effects::Fixture>>,
    ) -> Self {
        Self {
            path,
            programs,
            effect_fixture,
            rules: Arc::new([]),
            public_changes: tokio::sync::broadcast::channel(64).0,
            changes: Mutex::new(BTreeMap::new()),
            image_demand: Arc::new(tokio::sync::Mutex::new(())),
            slot: Mutex::new(Slot {
                open: None,
                touched: Instant::now(),
            }),
        }
    }

    pub(crate) fn with_rules(mut self, rules: Vec<crate::rules::Rule>) -> Self {
        self.rules = rules.into();
        self
    }

    pub(crate) fn observe_public_commits(&self) -> tokio::sync::broadcast::Receiver<()> {
        self.public_changes.subscribe()
    }

    pub(crate) fn observe_commits(&self, workload: &str) -> tokio::sync::broadcast::Receiver<()> {
        let mut sources = self.changes.lock().unwrap_or_else(|p| p.into_inner());
        sources.retain(|_, channel| channel.receiver_count() != 0);
        sources
            .entry(workload.to_owned())
            .or_insert_with(|| tokio::sync::broadcast::channel(64).0)
            .subscribe()
    }

    pub(crate) fn publish_durable_change(&self, change: &crate::store::Change) {
        if !change.scope.is_empty() {
            return;
        }
        let _ = self.public_changes.send(());
        if let Some(channel) = self
            .changes
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(&change.workload)
        {
            let _ = channel.send(());
        }
    }

    pub(crate) fn with<T>(&self, run: impl FnOnce(&mut Store) -> Result<T>) -> Result<T> {
        let mut slot = self.slot.lock().unwrap_or_else(|p| p.into_inner());
        if slot.open.is_none() {
            let mut store = Store::open(&self.path, (*self.programs).clone())?;
            store.configure_effects(self.effect_fixture.clone());
            store.configure_rules(self.rules.clone());
            slot.open = Some(store);
        }
        let result = with_open_store(slot.open.as_mut().expect("opened the space"), run);
        slot.touched = Instant::now();
        result
    }

    /// Warm reads use one task. On a cold established partition, release the
    /// writer before loading column arrays under a read-only SQLite snapshot.
    pub(crate) async fn with_view<T, F>(
        self: &Arc<Self>,
        query: ViewQuery,
        token: Option<String>,
        read: F,
    ) -> Result<T>
    where
        T: Send + 'static,
        F: FnOnce(&mut Store, &Session, Option<ImageCandidate>) -> Result<T> + Send + 'static,
    {
        static READERS: LazyLock<Arc<tokio::sync::Semaphore>> =
            LazyLock::new(|| Arc::new(tokio::sync::Semaphore::new(4)));
        let space = self.clone();
        let initial = tokio::task::spawn_blocking(move || {
            space.with(|store| {
                let actor = authenticated(store, token.as_deref())?;
                if store
                    .demand_view_image(&query.workload, &actor, query.instance)?
                    .is_some()
                {
                    Ok(ViewStart::Cold(query, token, read))
                } else {
                    Ok(ViewStart::Ready(read(store, &actor, None)?))
                }
            })
        })
        .await
        .map_err(Failure::internal)??;
        let (query, token, read) = match initial {
            ViewStart::Ready(output) => return Ok(output),
            ViewStart::Cold(query, token, read) => (query, token, read),
        };
        let gate = self.image_demand.clone().lock_owned().await;
        let permit = READERS
            .clone()
            .acquire_owned()
            .await
            .map_err(Failure::internal)?;
        let space = self.clone();
        tokio::task::spawn_blocking(move || {
            let _gate = gate;
            let demand = space.with(|store| {
                let actor = authenticated(store, token.as_deref())?;
                store.demand_view_image(&query.workload, &actor, query.instance)
            })?;
            let candidate = demand.and_then(|demand| demand.load(&space.path).ok().flatten());
            drop(permit);
            space.with(|store| {
                let actor = authenticated(store, token.as_deref())?;
                read(store, &actor, candidate)
            })
        })
        .await
        .map_err(Failure::internal)?
    }

    pub(crate) fn view_cache_metrics(&self) -> Result<Option<serde_json::Value>> {
        let slot = self.slot.lock().map_err(Failure::internal)?;
        Ok(slot.open.as_ref().map(Store::view_cache_metrics))
    }

    fn park_if_idle(&self, idle: Option<Duration>) -> Result<()> {
        if let Ok(_image) = self.image_demand.try_lock()
            && let Ok(mut slot) = self.slot.try_lock()
            && let Some(store) = slot.open.as_ref()
        {
            store.expire_parked_views();
            if idle.is_some_and(|limit| slot.touched.elapsed() >= limit)
                && !store.has_shared_view_consumers()
            {
                store.checkpoint()?;
                slot.open.take();
            }
        }
        Ok(())
    }
}

pub(crate) async fn sweep(spaces: Vec<Arc<Space>>, idle: Option<Duration>) {
    loop {
        tokio::time::sleep(
            idle.unwrap_or(Duration::from_secs(5))
                .min(Duration::from_secs(5)),
        )
        .await;
        let spaces = spaces.clone();
        let result = tokio::task::spawn_blocking(move || {
            for entry in spaces {
                if let Err(e) = entry.park_if_idle(idle) {
                    eprintln!("Unable to park compiled row space: {}", e.message);
                }
            }
        })
        .await;
        if let Err(e) = result {
            Failure::internal(e);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Change;
    use tokio::sync::broadcast::error::TryRecvError;

    #[test]
    fn lag_is_specific_to_the_public_workload() {
        let space = Space::parked(PathBuf::from("unused"), Arc::new(BTreeMap::new()));
        let mut first = space.observe_commits("first");
        let mut second = space.observe_commits("second");
        for _ in 0..65 {
            space.publish_durable_change(&Change {
                workload: "first".into(),
                scope: "".into(),
            });
            space.publish_durable_change(&Change {
                workload: "second".into(),
                scope: "private".into(),
            });
        }
        assert_eq!(first.try_recv(), Err(TryRecvError::Lagged(1)));
        assert_eq!(second.try_recv(), Err(TryRecvError::Empty));
        space.publish_durable_change(&Change {
            workload: "second".into(),
            scope: "".into(),
        });
        assert_eq!(second.try_recv(), Ok(()));
    }
}
