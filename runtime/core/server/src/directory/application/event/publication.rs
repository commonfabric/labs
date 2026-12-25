//! One publication for the commits that follow each other in a turn.
use super::*;
use std::collections::BTreeSet;
use std::time::{Duration, Instant};

/// The instances whose pages wait for the publication of several commits.
pub(in crate::directory) struct Unpublished {
    instances: BTreeSet<SpaceId>,
    /// The time of the first commit that waits.
    since: Option<Instant>,
    /// How long a commit waits at most. A commit that ends later publishes too.
    limit: Duration,
}

impl Live {
    /// Shows the commits that `work` makes in this space in one publication, or
    /// in several if they take longer than the limit (EFFECT-83). The pages of an
    /// instance are then computed once for all of its commits. An error reopens
    /// the space, and its pages load what was stored.
    pub(super) fn publish_together<T>(
        mut self,
        settings: &CreationPolicy,
        work: impl FnOnce(Self) -> HostResult<(Self, T)>,
    ) -> HostResult<(Self, T)> {
        if self.application.unpublished.is_some() || self.has_rules_downstream()? {
            return work(self);
        }
        self.application.unpublished = Some(Unpublished {
            instances: BTreeSet::new(),
            since: None,
            limit: settings.publication_limit(),
        });
        let (mut live, value) = work(self)?;
        let waiting = live.application.unpublished.take();
        for instance in waiting.into_iter().flat_map(|w| w.instances) {
            live.publish_now(instance)?;
        }
        Ok((live, value))
    }

    /// Whether a rule of another space reads this one. Each publication then
    /// names the person who caused it.
    pub(super) fn has_rules_downstream(&self) -> HostResult<bool> {
        let Some(directory) = self.application.directory.upgrade() else {
            return Ok(false);
        };
        let spaces = directory.catalog.rule_wakes(self.core.space_id(), true)?;
        Ok(!spaces.is_empty())
    }

    /// Counts a commit in `instance` that an evaluation makes. Where publications
    /// are not collected, the caller publishes after the evaluation.
    pub(super) fn publish_commit(&mut self, instance: SpaceId) -> HostResult<()> {
        match self.application.unpublished {
            Some(_) => self.publish_response(instance),
            None => Ok(()),
        }
    }

    /// Shows the commits in `instance` that an evaluation made, unless
    /// [`Self::publish_commit`] has counted them.
    pub(super) fn publish_evaluation(&mut self, instance: SpaceId) -> HostResult<()> {
        match self.application.unpublished {
            Some(_) => self.publish_due(),
            None => self.publish_now(instance),
        }
    }

    /// Publishes the commits that have waited for the limit.
    pub(super) fn publish_due(&mut self) -> HostResult<()> {
        let Some(waiting) = &mut self.application.unpublished else {
            return Ok(());
        };
        if (waiting.since).is_none_or(|since| since.elapsed() < waiting.limit) {
            return Ok(());
        }
        waiting.since = None;
        for instance in std::mem::take(&mut waiting.instances) {
            self.publish_now(instance)?;
        }
        Ok(())
    }

    /// Shows a commit in `instance` to the pages that read it.
    pub(in crate::directory) fn publish_response(&mut self, instance: SpaceId) -> HostResult<()> {
        let Some(waiting) = &mut self.application.unpublished else {
            return self.publish_now(instance);
        };
        waiting.instances.insert(instance);
        waiting.since.get_or_insert_with(Instant::now);
        self.publish_due()
    }
}
