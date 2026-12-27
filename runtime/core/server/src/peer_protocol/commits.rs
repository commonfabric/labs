//! Tells peer streams which spaces changed.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex},
};
use tokio::sync::Notify;

type SpaceId = [u8; 32];

/// The streams that read each space.
#[derive(Default)]
pub(crate) struct Commits(Mutex<BTreeMap<SpaceId, Vec<Arc<Notify>>>>);

/// The spaces one stream reads. Dropping it stops the notices.
pub(super) struct Subscription {
    commits: Arc<Commits>,
    changed: Arc<Notify>,
    spaces: BTreeSet<SpaceId>,
}

impl Commits {
    /// Wakes the streams that read `space`. A stream that is busy keeps one
    /// notice until it next waits.
    pub(crate) fn committed(&self, space: SpaceId) {
        for stream in self.0.lock().unwrap().get(&space).into_iter().flatten() {
            stream.notify_one();
        }
    }
}

impl Subscription {
    pub(super) fn new(commits: Arc<Commits>) -> Self {
        Self {
            commits,
            changed: Arc::default(),
            spaces: BTreeSet::new(),
        }
    }

    /// Replaces the spaces read. A commit to a new one before this call goes
    /// unnoticed, so the caller checks what it read there again.
    pub(super) fn read(&mut self, spaces: BTreeSet<SpaceId>) {
        let mut streams = self.commits.0.lock().unwrap();
        for space in self.spaces.difference(&spaces) {
            if let Some(entries) = streams.get_mut(space) {
                entries.retain(|entry| !Arc::ptr_eq(entry, &self.changed));
                if entries.is_empty() {
                    streams.remove(space);
                }
            }
        }
        for &space in spaces.difference(&self.spaces) {
            streams.entry(space).or_default().push(self.changed.clone());
        }
        drop(streams);
        self.spaces = spaces;
    }

    /// Makes the next [`Self::changed`] resolve.
    pub(super) fn again(&self) {
        self.changed.notify_one();
    }

    /// Resolves once a space read has committed since the last time it did.
    pub(super) async fn changed(&self) {
        self.changed.notified().await;
    }
}

impl Drop for Subscription {
    fn drop(&mut self) {
        self.read(BTreeSet::new());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_util::FutureExt;

    #[test]
    fn a_stream_hears_only_the_spaces_it_reads() {
        let commits = Arc::new(Commits::default());
        let mut stream = Subscription::new(commits.clone());
        stream.read([[1; 32], [2; 32]].into());
        commits.committed([3; 32]);
        assert!(stream.changed().now_or_never().is_none());

        // Notices that arrive while the stream is busy become one.
        commits.committed([1; 32]);
        commits.committed([2; 32]);
        assert!(stream.changed().now_or_never().is_some());
        assert!(stream.changed().now_or_never().is_none());

        stream.read([[2; 32]].into());
        commits.committed([1; 32]);
        assert!(stream.changed().now_or_never().is_none());

        let mut other = Subscription::new(commits.clone());
        other.read([[2; 32]].into());
        drop(stream);
        commits.committed([2; 32]);
        assert!(other.changed().now_or_never().is_some());
        drop(other);
        assert!(commits.0.lock().unwrap().is_empty());
    }
}
