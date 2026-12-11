//! Shared public view state is live while subscribed and compact while parked.

use super::view_positions::Stamp;
use crate::session_role::Role;

use commonfabric_core_engine::{ParkedView, PreparedView};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, MutexGuard, Weak},
    time::{Duration, Instant},
};

enum Saved {
    Active(Arc<PreparedView>),
    Parked { view: ParkedView, since: Instant },
}

struct Entry {
    stamp: Stamp,
    read_at: Instant,
    saved: Saved,
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
struct ViewKey {
    workload: String,
    role: Role,
}

impl ViewKey {
    fn new(workload: &str, role: Role) -> Self {
        Self {
            workload: workload.to_owned(),
            role,
        }
    }
}

struct State {
    views: BTreeMap<ViewKey, Entry>,
    nearest: super::nearest::Cache,
    consumers: BTreeMap<ViewKey, usize>,
    budget: usize,
    grace: Duration,
    preparations: u64,
    parked_restores: u64,
    history_floor_drops: u64,
}

impl State {
    fn release_empty_maps(&mut self) {
        if self.views.is_empty() {
            self.views = BTreeMap::new();
        }
        if self.consumers.is_empty() {
            self.consumers = BTreeMap::new();
        }
    }

    fn prune(&mut self, now: Instant) {
        let mut bytes = 0usize;
        self.views.retain(|name, entry| match &entry.saved {
            Saved::Active(_) => true,
            Saved::Parked { view, since } if now.duration_since(*since) < self.grace => {
                bytes = bytes.saturating_add(weight(name, &entry.stamp, view));
                true
            }
            _ => false,
        });
        while bytes > self.budget {
            let oldest = self
                .views
                .iter()
                .filter(|(_, entry)| matches!(entry.saved, Saved::Parked { .. }))
                .min_by_key(|(_, entry)| entry.read_at)
                .map(|(name, _)| name.clone());
            let Some((name, entry)) = oldest.and_then(|key| self.views.remove_entry(&key)) else {
                break;
            };
            let Saved::Parked { view, .. } = entry.saved else {
                unreachable!()
            };
            let charge = weight(&name, &entry.stamp, &view);
            bytes -= charge;
        }
        self.release_empty_maps();
    }

    fn expire_key(&mut self, name: &ViewKey, now: Instant, current: &Stamp) {
        let Some(Entry {
            stamp,
            saved: Saved::Parked { since, .. },
            ..
        }) = self.views.get(name)
        else {
            return;
        };
        let trimmed = stamp.below_history_floor(current);
        if trimmed || now.duration_since(*since) >= self.grace {
            self.views.remove(name);
            if trimmed {
                self.history_floor_drops = self.history_floor_drops.saturating_add(1);
            }
            self.release_empty_maps();
        }
    }

    fn park(
        &mut self,
        name: &ViewKey,
        stamp: Stamp,
        view: &PreparedView,
        read_at: Instant,
        now: Instant,
    ) {
        // Release the old state even when the replacement exceeds the entire budget.
        self.views.remove(name);
        let limit = self.budget.saturating_sub(
            name.workload.len() + size_of::<Entry>() + size_of::<ViewKey>() + stamp.heap_bytes(),
        );
        if let Some(view) = view.park(limit) {
            self.views.insert(
                name.clone(),
                Entry {
                    stamp,
                    read_at,
                    saved: Saved::Parked { view, since: now },
                },
            );
            self.prune(now);
        }
    }
}

fn weight(name: &ViewKey, stamp: &Stamp, view: &ParkedView) -> usize {
    name.workload.len()
        + size_of::<Entry>()
        + size_of::<ViewKey>()
        + stamp.heap_bytes()
        + view.byte_len()
}

pub(super) struct SharedViews(Arc<Mutex<State>>);

impl SharedViews {
    pub(super) fn new() -> Self {
        Self::bounded(8 * 1024 * 1024, Duration::from_secs(30))
    }

    pub(super) fn bounded(budget: usize, grace: Duration) -> Self {
        Self(Arc::new(Mutex::new(State {
            views: BTreeMap::new(),
            nearest: super::nearest::Cache::default(),
            consumers: BTreeMap::new(),
            budget,
            grace,
            preparations: 0,
            parked_restores: 0,
            history_floor_drops: 0,
        })))
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(super) fn retain(&self, name: &str, role: Role) -> ViewConsumer {
        let key = ViewKey::new(name, role);
        *self.state().consumers.entry(key.clone()).or_default() += 1;
        ViewConsumer {
            state: Arc::downgrade(&self.0),
            name: key,
        }
    }

    pub(super) fn read_nearest(
        &self,
        tx: &rusqlite::Transaction<'_>,
        workload: &str,
        scope: &str,
        program: &super::Program,
        viewer: &str,
    ) -> crate::Result<serde_json::Value> {
        super::nearest::read(
            tx,
            workload,
            scope,
            program,
            viewer,
            &mut self.state().nearest,
        )
    }

    pub(super) fn read_embedding(
        &self,
        tx: &rusqlite::Transaction<'_>,
        name: &str,
        program: &super::Program,
        binding: &super::embedding::Declaration,
        actor: &super::Session,
        profile: Option<&crate::effects::embedding::Profile>,
    ) -> crate::Result<(super::Change, super::Turn)> {
        super::embedding::read(
            tx,
            name,
            program,
            binding,
            actor,
            profile,
            &mut self.state().nearest,
        )
    }

    #[cfg(test)]
    pub(super) fn bound_nearest_for_test(&self, capacity: usize, bytes: usize) {
        self.state().nearest = super::nearest::Cache::bounded(capacity, bytes);
    }

    pub(super) fn has_consumers(&self) -> bool {
        !self.state().consumers.is_empty()
    }

    pub(super) fn metrics(&self) -> serde_json::Value {
        let state = self.state();
        let mut active = 0;
        let mut parked = 0;
        let mut bytes = 0;
        for (name, entry) in &state.views {
            match &entry.saved {
                Saved::Active(_) => active += 1,
                Saved::Parked { view, .. } => {
                    parked += 1;
                    bytes += weight(name, &entry.stamp, view);
                }
            }
        }
        serde_json::json!({"consumers": state.consumers.values().sum::<usize>(),
            "activeViews": active, "parkedViews": parked, "parkedBytes": bytes,
            "byteBudget": state.budget, "graceSeconds": state.grace.as_secs(),
            "preparations": state.preparations, "parkedRestores": state.parked_restores,
            "historyFloorDrops": state.history_floor_drops})
    }

    pub(super) fn covers(&self, name: &str, role: Role, stamp: &Stamp) -> bool {
        let key = ViewKey::new(name, role);
        let mut state = self.state();
        state.expire_key(&key, Instant::now(), stamp);
        state
            .views
            .get(&key)
            .is_some_and(|entry| entry.stamp.same_inputs(stamp))
    }

    pub(super) fn get(&self, name: &str, role: Role, stamp: &Stamp) -> Option<Arc<PreparedView>> {
        let key = ViewKey::new(name, role);
        let now = Instant::now();
        let mut state = self.state();
        state.expire_key(&key, now, stamp);
        let active = state.consumers.contains_key(&key);
        let entry = state.views.get_mut(&key)?;
        if !entry.stamp.same_inputs(stamp) {
            return None;
        }
        entry.read_at = now;
        match &mut entry.saved {
            Saved::Active(view) => Some(view.clone()),
            Saved::Parked { view, .. } => {
                let restored = Arc::new(view.wake()?);
                if active {
                    entry.saved = Saved::Active(restored.clone());
                }
                state.parked_restores = state.parked_restores.saturating_add(1);
                Some(restored)
            }
        }
    }

    pub(super) fn insert(&self, name: &str, role: Role, stamp: Stamp, view: PreparedView) {
        let key = ViewKey::new(name, role);
        let now = Instant::now();
        let mut state = self.state();
        state.preparations = state.preparations.saturating_add(1);
        if state.consumers.contains_key(&key) {
            state.views.insert(
                key,
                Entry {
                    stamp,
                    read_at: now,
                    saved: Saved::Active(Arc::new(view)),
                },
            );
        } else {
            state.park(&key, stamp, &view, now, now);
        }
    }

    pub(super) fn remove(&self, name: &str) {
        let mut state = self.state();
        state.views.retain(|key, _| key.workload != name);
        state.release_empty_maps();
    }
    pub(super) fn discard_nearest(&self) {
        self.state().nearest = super::nearest::Cache::default();
    }

    pub(super) fn clear(&self) {
        let mut state = self.state();
        state.views = BTreeMap::new();
        state.nearest = super::nearest::Cache::default();
    }
    pub(super) fn expire(&self) {
        self.state().prune(Instant::now());
    }
}

pub(crate) struct ViewConsumer {
    state: Weak<Mutex<State>>,
    name: ViewKey,
}

impl Drop for ViewConsumer {
    fn drop(&mut self) {
        let Some(state) = self.state.upgrade() else {
            return;
        };
        let mut state = state.lock().unwrap_or_else(|e| e.into_inner());
        let Some(count) = state.consumers.get_mut(&self.name) else {
            return;
        };
        *count -= 1;
        if *count != 0 {
            return;
        }
        state.consumers.remove(&self.name);
        if let Some(entry) = state.views.remove(&self.name) {
            let now = Instant::now();
            match entry.saved {
                Saved::Active(view) => {
                    state.park(&self.name, entry.stamp, &view, entry.read_at, now)
                }
                Saved::Parked { view, .. } => {
                    state.views.insert(
                        self.name.clone(),
                        Entry {
                            saved: Saved::Parked { view, since: now },
                            ..entry
                        },
                    );
                }
            }
        }
        state.release_empty_maps();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use commonfabric_core_engine::CompiledPlan;
    use serde_json::json;

    fn plan() -> Arc<CompiledPlan> {
        Arc::new(
            CompiledPlan::compile(json!({
                "tables": {"members":{"write":"writer","fields":{"name":"string"}}},
                "events": {}, "initial": {},
                "view":{"joined":{"$":"exists","table":"members","key":{"$":"actor"}},
                        "labels":{"$":"rows","table":"members","project":["name"]}}
            }))
            .unwrap(),
        )
    }

    fn prepare(plan: &Arc<CompiledPlan>) -> PreparedView {
        plan.prepare_view(json!({"members":{"ada":{"name":"Ada"}}}), "writer")
            .unwrap()
    }

    #[test]
    fn last_consumer_parks_once_and_wake_restores_each_viewers_projection() {
        let plan = plan();
        let cache = SharedViews::new();
        let ada = cache.retain("people", Role::Writer);
        let bea = cache.retain("people", Role::Writer);
        cache.insert(
            "people",
            Role::Writer,
            Stamp::WholeSpace(2, None),
            prepare(&plan),
        );
        assert!(
            cache
                .get("people", Role::Reader, &Stamp::WholeSpace(2, None))
                .is_none()
        );
        let shared = cache
            .get("people", Role::Writer, &Stamp::WholeSpace(2, None))
            .unwrap();
        let before = shared.read("ada", "writer", true);
        assert_eq!(before["view"]["joined"], true);
        let weak = Arc::downgrade(&shared);
        drop(shared);
        drop(ada);
        assert!(weak.upgrade().is_some());
        drop(bea);
        assert!(weak.upgrade().is_none());
        assert!(!cache.has_consumers());
        assert!(
            cache
                .get("people", Role::Writer, &Stamp::WholeSpace(1, None))
                .is_none()
        );
        let session = cache.retain("people", Role::Writer);
        let restored = cache
            .get("people", Role::Writer, &Stamp::WholeSpace(2, None))
            .unwrap();
        assert_eq!(restored.read("ada", "writer", true), before);
        assert_eq!(
            restored.read("bea", "writer", false)["view"]["joined"],
            false
        );
        assert!(
            !restored.read("bea", "reader", false)["ok"]
                .as_bool()
                .unwrap()
        );
        assert!(Arc::ptr_eq(
            &restored,
            &cache
                .get("people", Role::Writer, &Stamp::WholeSpace(2, None))
                .unwrap()
        ));
        drop(session);
        cache
            .state()
            .prune(Instant::now() + Duration::from_secs(31));
        assert!(cache.state().views.is_empty());
    }

    #[test]
    fn parked_budget_evicts_least_recently_read_and_oversized_views_stay_cold() {
        let plan = plan();
        let charge = weight(
            &ViewKey::new("abc", Role::Writer),
            &Stamp::WholeSpace(1, None),
            &prepare(&plan).park(4096).unwrap(),
        );
        let cache = SharedViews::bounded(2 * charge, Duration::from_secs(30));
        cache.insert(
            "one",
            Role::Writer,
            Stamp::WholeSpace(1, None),
            prepare(&plan),
        );
        cache.insert(
            "two",
            Role::Writer,
            Stamp::WholeSpace(1, None),
            prepare(&plan),
        );
        assert!(
            cache
                .get("one", Role::Writer, &Stamp::WholeSpace(1, None))
                .is_some()
        );
        cache.insert(
            "new",
            Role::Writer,
            Stamp::WholeSpace(1, None),
            prepare(&plan),
        );
        assert!(cache.covers("one", Role::Writer, &Stamp::WholeSpace(1, None)));
        assert!(!cache.covers("two", Role::Writer, &Stamp::WholeSpace(1, None)));
        assert!(cache.covers("new", Role::Writer, &Stamp::WholeSpace(1, None)));
        cache.remove("one");
        assert!(!cache.covers("one", Role::Writer, &Stamp::WholeSpace(1, None)));
        let large = plan
            .prepare_view(
                json!({"members":{"ada":{"name":"a".repeat(8192)}}}),
                "writer",
            )
            .unwrap();
        cache.insert("new", Role::Writer, Stamp::WholeSpace(2, None), large);
        assert!(!cache.covers("new", Role::Writer, &Stamp::WholeSpace(1, None)));
        assert!(!cache.covers("new", Role::Writer, &Stamp::WholeSpace(2, None)));
        assert!(cache.state().views.is_empty());
    }
}
