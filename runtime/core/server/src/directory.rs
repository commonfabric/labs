//! A directory entry holds the path and can reopen the space on first use.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use crate::{Failure, Program, Result, Store, with_open_store};
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Manifest {
    pub spaces: Vec<String>,
    #[serde(default)]
    pub bindings: Vec<crate::binding::Spec>,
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

pub(crate) struct Space {
    path: PathBuf,
    programs: Arc<BTreeMap<String, Program>>,
    slot: Mutex<Slot>,
}

impl Space {
    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    pub(crate) fn parked(path: PathBuf, programs: Arc<BTreeMap<String, Program>>) -> Self {
        Self {
            path,
            programs,
            slot: Mutex::new(Slot {
                open: None,
                touched: Instant::now(),
            }),
        }
    }

    pub(crate) fn with<T>(&self, run: impl FnOnce(&mut Store) -> Result<T>) -> Result<T> {
        let mut slot = self.slot.lock().unwrap_or_else(|p| p.into_inner());
        if slot.open.is_none() {
            slot.open = Some(Store::open(&self.path, (*self.programs).clone())?);
        }
        let result = with_open_store(slot.open.as_mut().expect("opened the space"), run);
        slot.touched = Instant::now();
        result
    }

    fn park_if_idle(&self, idle: Duration) -> Result<()> {
        if let Ok(mut slot) = self.slot.try_lock()
            && slot.touched.elapsed() >= idle
            && let Some(store) = slot.open.as_ref()
        {
            store.checkpoint()?;
            slot.open.take();
        }
        Ok(())
    }
}

pub(crate) async fn sweep(spaces: Vec<Arc<Space>>, idle: Duration) {
    loop {
        tokio::time::sleep(idle.min(Duration::from_secs(5))).await;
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
