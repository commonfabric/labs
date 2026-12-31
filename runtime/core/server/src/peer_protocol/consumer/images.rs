//! What this server holds of spaces on other servers.
//!
//! [`Cache`] makes every decision that needs no network, from the messages and
//! the times its streams hand it. It keeps these rules:
//!
//! - An image is shown for at most [`LEASE`] after this server sent the
//!   renewal that confirmed it. A late answer shortens that time.
//! - A refusal removes an image at once, and only a later answer to a new
//!   request brings one back.
//! - The images one viewer has of a space all come from the newest epoch and
//!   generation that viewer was shown.
//! - An instance that a viewer reads at several depths has one image, as long as
//!   the levels that are left at each depth do not change it (XSPACE-59).

use super::super::stream::MAX_WATCHES;
use crate::directory::remote::{Cut, ExportImage, ImageKey, RemoteLookup};
use commonfabric_core_abi::peer::{
    ForwardedSession, MAX_EXPORT_NAME_BYTES, MAX_VISITED_SPACES, MAX_WATCHED_EXPORTS,
};
use commonfabric_core_exec::space_instance::PrincipalId;
use commonfabric_core_ir::plan::PlanHash;
use commonfabric_core_verify::InstalledPlan;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Weak},
    time::Duration,
};
use tokio::{sync::Notify, time::Instant};

type SpaceId = [u8; 32];

/// A principal, and the digest of the authority it reads under.
pub(super) type Viewer = (PrincipalId, [u8; 32]);

/// How long an image may be shown after the renewal that confirmed it was
/// sent. It bounds what a viewer sees after losing access when no message
/// arrives (XSPACE-50).
///
/// RULING-PENDING(XSPACE-21) The consumer measures this interval from its
/// own request on the authenticated stream. The source supplies no signed
/// expiry that would require comparing the two servers' clocks.
pub const LEASE: Duration = Duration::from_secs(15);

/// How often a stream renews its images.
pub(super) const RENEW: Duration = Duration::from_secs(5);

/// How long an image stays wanted after a turn last read it, if no open view
/// needs its space. An event waits less than this for its images.
const HOLD: Duration = Duration::from_secs(10);

/// How long an image nobody read has to have lain there before a full cache
/// gives its place to another, although a view of its space is open.
const IDLE: Duration = Duration::from_secs(60);

/// How long an image that cannot be held or understood is not asked for again.
const RETRY: Duration = Duration::from_secs(60);

/// Bounds what a [`super::RemoteExports`] holds.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub images: usize,
    /// The images one viewer may hold under one authority.
    pub viewer_images: usize,
    /// The encoded size of all images.
    pub bytes: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            images: 8192,
            viewer_images: 1024,
            bytes: 256 * 1024 * 1024,
        }
    }
}

/// Names one stream. A source evaluates a stream for one viewer at the end of
/// one path, and bounds its watches, so further images take another `shard`.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(super) struct StreamKey {
    pub space: SpaceId,
    pub viewer: Viewer,
    pub path: Arc<[SpaceId]>,
    shard: usize,
}

/// A stream that has no task yet, and what wakes that task.
#[must_use]
pub(super) struct Start {
    pub stream: StreamKey,
    pub wake: Arc<Notify>,
}

enum Answer {
    Waiting,
    Ready {
        image: Arc<ExportImage>,
        bytes: usize,
        until: Instant,
    },
    Refused {
        until: Instant,
    },
    Unavailable {
        until: Instant,
    },
}

impl Answer {
    fn until(&self) -> Option<Instant> {
        match self {
            Self::Waiting => None,
            Self::Ready { until, .. } | Self::Refused { until } | Self::Unavailable { until } => {
                Some(*until)
            }
        }
    }

    fn bytes(&self) -> usize {
        match self {
            Self::Ready { bytes, .. } => *bytes,
            _ => 0,
        }
    }
}

struct Entry {
    answer: Answer,
    /// The stream that keeps the answer current, if one does.
    stream: Option<StreamKey>,
    read: Instant,
    /// Whether a turn asked for something newer than `answer`.
    awaited: bool,
}

struct Stream {
    keys: BTreeSet<ImageKey>,
    /// Whether a turn asked for a renewal ahead of the next one due.
    renew: bool,
    /// Whether the space's server could not be reached.
    unreachable: bool,
    wake: Arc<Notify>,
}

/// What a stream should watch.
pub(super) struct Wanted {
    pub keys: BTreeSet<ImageKey>,
    pub renew: bool,
}

/// An image that arrived, with its encoded size.
pub(super) type Arrived = (ExportImage, usize);

/// A confirmation that came after its own lease, or from an epoch or
/// generation that a newer one has replaced.
#[derive(Debug, Eq, PartialEq)]
pub(super) struct Outdated;

pub(super) struct Cache {
    limits: Limits,
    entries: BTreeMap<ImageKey, Entry>,
    streams: BTreeMap<StreamKey, Stream>,
    viewers: BTreeMap<Viewer, Vec<Weak<ForwardedSession>>>,
    /// The number of `viewers` at which the ones that left are dropped.
    sweep: usize,
    /// How many `entries` each viewer has.
    counts: BTreeMap<Viewer, usize>,
    bytes: usize,
    /// The newest epoch and generation confirmed of each space, for each
    /// viewer who has an image of it.
    newest: BTreeMap<(SpaceId, Viewer), (u64, u64)>,
    /// Spaces whose images found no room.
    starved: BTreeSet<SpaceId>,
    plans: BTreeMap<PlanHash, Weak<InstalledPlan>>,
    /// No answer lapses before this.
    lapse: Option<Instant>,
    /// Notified when [`Self::expire`] has something to do before the time it
    /// last returned.
    pub lapsing: Arc<Notify>,
}

/// Whether a source could answer for `key`. A derivation neither returns to a
/// space it crossed nor crosses too many (XSPACE-59).
fn askable(key: &ImageKey) -> bool {
    key.path.len() <= MAX_VISITED_SPACES
        && !key.path.contains(&key.space)
        && key.path.iter().collect::<BTreeSet<_>>().len() == key.path.len()
        && key.exports.len() <= MAX_WATCHED_EXPORTS
        && key
            .exports
            .iter()
            .all(|name| (1..=MAX_EXPORT_NAME_BYTES).contains(&name.len()))
}

const fn viewer(key: &ImageKey) -> Viewer {
    (key.viewer, key.authority)
}

impl Cache {
    pub fn new(limits: Limits) -> Self {
        Self {
            limits,
            entries: BTreeMap::new(),
            streams: BTreeMap::new(),
            viewers: BTreeMap::new(),
            sweep: 64,
            counts: BTreeMap::new(),
            bytes: 0,
            newest: BTreeMap::new(),
            starved: BTreeSet::new(),
            plans: BTreeMap::new(),
            lapse: None,
            lapsing: Arc::default(),
        }
    }

    /// The key whose answer counts for `key`. A viewer who reads an instance at
    /// several depths has one image of it. A depth has an image of its own if the
    /// levels that are left there change what the image holds. A refusal does not
    /// depend on the depth.
    fn shared(&self, key: &ImageKey, now: Instant) -> ImageKey {
        if self.entries.contains_key(key) {
            return key.clone();
        }
        let (mut fit, mut arriving) = (None, None);
        let mut unfit = false;
        for (other, entry) in self.entries.range(key.below(0)..=key.below(u8::MAX)) {
            match &entry.answer {
                Answer::Ready { image, until, .. } if now < *until => {
                    match image.answers(other.open_levels, key.open_levels) {
                        true => fit = Some(other),
                        false => unfit = true,
                    }
                }
                Answer::Refused { until } if now < *until => return other.clone(),
                _ if entry.stream.is_some() => arriving = Some(other),
                _ => (),
            }
        }
        // After one image that does not fit, the next one is less likely to.
        let arriving = arriving.filter(|_| !unfit);
        fit.or(arriving).unwrap_or(key).clone()
    }

    /// Returns what is held for `key`. Showing an image whose stream has ended
    /// starts another, so that the image does not lapse while it is shown.
    pub fn get(&mut self, key: &ImageKey, now: Instant) -> (RemoteLookup, Option<Start>) {
        if !askable(key) {
            return (RemoteLookup::Unavailable, None);
        }
        let key = &self.shared(key, now);
        let Some(entry) = self.entries.get_mut(key) else {
            // Nothing can be asked for a viewer without evidence (XSPACE-17).
            let known = self.evidence(&viewer(key)).is_some();
            let lookup = if known {
                RemoteLookup::Pending
            } else {
                RemoteLookup::Unavailable
            };
            return (lookup, None);
        };
        entry.read = now;
        let unwatched = entry.stream.is_none();
        let unreachable = entry
            .stream
            .as_ref()
            .and_then(|name| self.streams.get(name))
            .is_some_and(|stream| stream.unreachable);
        let lookup = match &entry.answer {
            Answer::Ready { image, until, .. } if now < *until => {
                let lookup = RemoteLookup::Ready(image.clone());
                let renewable = unwatched && self.evidence(&viewer(key)).is_some();
                return (lookup, renewable.then(|| self.join(key)).flatten());
            }
            Answer::Refused { until } if now < *until => RemoteLookup::Refused,
            Answer::Unavailable { until } if now < *until => RemoteLookup::Unavailable,
            _ if unreachable => RemoteLookup::Unavailable,
            _ => RemoteLookup::Pending,
        };
        (lookup, None)
    }

    /// Asks for an image newer than the one held.
    pub fn need(&mut self, key: &ImageKey, now: Instant) -> Option<Start> {
        if !askable(key) || self.evidence(&viewer(key)).is_none() {
            return None;
        }
        let key = &self.shared(key, now);
        if !self.entries.contains_key(key) {
            if !self.make_room(viewer(key), now) {
                // The bound only limits which views hear of free room.
                if self.starved.len() < self.limits.images {
                    self.starved.insert(key.space);
                }
                return None;
            }
            *self.counts.entry(viewer(key)).or_default() += 1;
            self.entries.insert(
                key.clone(),
                Entry {
                    answer: Answer::Waiting,
                    stream: None,
                    read: now,
                    awaited: true,
                },
            );
        }
        let entry = self.entries.get_mut(key).expect("An entry");
        entry.read = now;
        entry.awaited = true;
        match entry.answer {
            Answer::Refused { until } | Answer::Unavailable { until } => {
                if now < until {
                    return None;
                }
                entry.answer = Answer::Waiting;
            }
            Answer::Ready { .. } => {
                if let Some(name) = &entry.stream {
                    let stream = self.streams.get_mut(name).expect("A stream");
                    stream.renew = true;
                    stream.wake.notify_one();
                }
            }
            Answer::Waiting => (),
        }
        if entry.stream.is_some() {
            return None;
        }
        self.join(key)
    }

    /// Adds `key` to the first stream with room for it.
    fn join(&mut self, key: &ImageKey) -> Option<Start> {
        let mut name = StreamKey {
            space: key.space,
            viewer: viewer(key),
            path: key.path.clone(),
            shard: 0,
        };
        while self
            .streams
            .get(&name)
            .is_some_and(|stream| stream.keys.len() >= MAX_WATCHES)
        {
            name.shard += 1;
        }
        let entry = self.entries.get_mut(key).expect("An entry");
        entry.stream = Some(name.clone());
        if let Some(stream) = self.streams.get_mut(&name) {
            stream.keys.insert(key.clone());
            stream.wake.notify_one();
            return None;
        }
        let wake = Arc::new(Notify::new());
        let stream = Stream {
            keys: [key.clone()].into(),
            renew: false,
            unreachable: false,
            wake: wake.clone(),
        };
        self.streams.insert(name.clone(), stream);
        Some(Start { stream: name, wake })
    }

    /// Makes room for one more image of `of`. Images without a stream go first,
    /// then the ones read longest ago.
    fn make_room(&mut self, of: Viewer, now: Instant) -> bool {
        let crowded = self.counts.get(&of).copied().unwrap_or(0) >= self.limits.viewer_images;
        if !crowded && self.entries.len() < self.limits.images {
            return true;
        }
        let oldest = self
            .entries
            .iter()
            .filter(|(key, _)| !crowded || viewer(key) == of)
            .filter(|(_, entry)| entry.stream.is_none() || entry.read + IDLE <= now)
            // Dropping a refusal would let its viewer ask again at once.
            .filter(|(_, entry)| !matches!(entry.answer, Answer::Refused { until } if now < until))
            .min_by_key(|(_, entry)| (entry.stream.is_some(), entry.read))
            .map(|(key, _)| key.clone());
        match oldest {
            Some(key) => {
                self.remove(&key);
                true
            }
            None => false,
        }
    }

    /// Takes `key` off its stream, whose task then stops watching it.
    fn leave(&mut self, key: &ImageKey) {
        let entry = self.entries.get_mut(key);
        if let Some(name) = entry.and_then(|entry| entry.stream.take())
            && let Some(stream) = self.streams.get_mut(&name)
        {
            stream.keys.remove(key);
            stream.wake.notify_one();
        }
    }

    fn remove(&mut self, key: &ImageKey) {
        self.leave(key);
        let entry = self.entries.remove(key).expect("An entry");
        self.bytes -= entry.answer.bytes();
        let count = self.counts.get_mut(&viewer(key)).expect("A count");
        *count -= 1;
        if *count == 0 {
            self.counts.remove(&viewer(key));
        }
        if !self.starved.is_empty() {
            self.lapsing.notify_one();
        }
    }

    /// Replaces the answer for `key`, and expects the reaper at its end.
    fn answer(&mut self, key: &ImageKey, answer: Answer) {
        let Some(entry) = self.entries.get_mut(key) else {
            return;
        };
        if let Some(until) = answer.until()
            && self.lapse.is_none_or(|lapse| until < lapse)
        {
            self.lapse = Some(until);
            self.lapsing.notify_one();
        }
        self.bytes = self.bytes - entry.answer.bytes() + answer.bytes();
        entry.answer = answer;
        entry.awaited = false;
    }

    /// Returns what `name`'s task should watch, or removes the stream if nobody
    /// reads it. `watched` says whether an open view reads its space.
    pub fn wanted(&mut self, name: &StreamKey, watched: bool, now: Instant) -> Option<Wanted> {
        let admitted = self.evidence(&name.viewer).is_some();
        let unused: Vec<_> = self
            .streams
            .get(name)?
            .keys
            .iter()
            .filter(|key| !admitted || !watched && self.entries[*key].read + HOLD <= now)
            .cloned()
            .collect();
        for key in unused {
            // An image without a stream lives out its lease.
            if matches!(self.entries[&key].answer, Answer::Waiting) {
                self.remove(&key);
            } else {
                self.leave(&key);
            }
        }
        let stream = self.streams.get_mut(name)?;
        if stream.keys.is_empty() {
            self.streams.remove(name);
            return None;
        }
        Some(Wanted {
            keys: stream.keys.clone(),
            renew: std::mem::take(&mut stream.renew),
        })
    }

    /// Shows what one renewal of `name` confirmed at `cut`: the images that
    /// arrived, and the `kept` ones that did not change. They may be shown
    /// until `until`. Returns whether a lookup now has another answer.
    pub fn publish(
        &mut self,
        name: &StreamKey,
        cut: Cut,
        until: Instant,
        arrived: BTreeMap<ImageKey, Arrived>,
        kept: impl IntoIterator<Item = ImageKey>,
        now: Instant,
    ) -> Result<bool, Outdated> {
        let tenure = (cut.epoch, cut.generation);
        let of = (name.space, name.viewer);
        let newest = self.newest.get(&of).copied();
        if newest > Some(tenure) || until <= now {
            return Err(Outdated);
        }
        let stream = self.streams.get_mut(name);
        let Some(stream) = stream.filter(|stream| !stream.keys.is_empty()) else {
            return Ok(false);
        };
        stream.unreachable = false;
        self.newest.insert(of, tenure);
        let mut changed =
            newest.is_some_and(|newest| newest < tenure) && self.forget_older(name, tenure);
        let on_stream = |cache: &Self, key: &ImageKey| {
            let entry = cache.entries.get(key);
            entry.is_some_and(|entry| entry.stream.as_ref() == Some(name))
        };
        for (key, (image, bytes)) in arrived {
            if !on_stream(self, &key) {
                continue;
            }
            changed = true;
            let held = self.entries[&key].answer.bytes();
            if self.bytes - held + bytes > self.limits.bytes {
                self.fail(&key, now);
                continue;
            }
            let image = Arc::new(ExportImage { cut, ..image });
            self.answer(
                &key,
                Answer::Ready {
                    image,
                    bytes,
                    until,
                },
            );
        }
        for key in kept {
            if !on_stream(self, &key) {
                continue;
            }
            let entry = &self.entries[&key];
            let Answer::Ready { image, bytes, .. } = &entry.answer else {
                continue;
            };
            let moved = image.cut != cut;
            changed |= moved && entry.awaited;
            // The same cut is not the newer one that a turn asked for.
            let awaited = !moved && entry.awaited;
            let image = if moved {
                Arc::new(ExportImage {
                    cut,
                    ..ExportImage::clone(image)
                })
            } else {
                image.clone()
            };
            let bytes = *bytes;
            self.answer(
                &key,
                Answer::Ready {
                    image,
                    bytes,
                    until,
                },
            );
            self.entries.get_mut(&key).expect("An entry").awaited = awaited;
        }
        Ok(changed)
    }

    /// Drops the images that `name`'s viewer has of its space from before
    /// `tenure`.
    fn forget_older(&mut self, name: &StreamKey, tenure: (u64, u64)) -> bool {
        let older: Vec<_> = self
            .entries
            .iter()
            .filter(|(key, entry)| {
                (key.space, viewer(key)) == (name.space, name.viewer)
                    && matches!(&entry.answer, Answer::Ready { image, .. }
                        if (image.cut.epoch, image.cut.generation) < tenure)
            })
            .map(|(key, _)| key.clone())
            .collect();
        for key in &older {
            if self.entries[key].stream.is_some() {
                self.answer(key, Answer::Waiting);
            } else {
                self.remove(key);
            }
        }
        !older.is_empty()
    }

    /// Removes the image of `key` and answers that it is refused, for as long
    /// as a lease lasts.
    pub fn refuse(&mut self, key: &ImageKey, now: Instant) {
        self.leave(key);
        self.answer(key, Answer::Refused { until: now + LEASE });
    }

    /// Answers that `key` is unavailable, for a reason that asking again does
    /// not soon change.
    pub fn fail(&mut self, key: &ImageKey, now: Instant) {
        self.leave(key);
        self.answer(key, Answer::Unavailable { until: now + RETRY });
    }

    /// Refuses everything on `name` and removes it.
    pub fn refuse_stream(&mut self, name: &StreamKey, now: Instant) {
        let keys = self.streams.remove(name).map(|stream| stream.keys);
        for key in keys.into_iter().flatten() {
            self.refuse(&key, now);
        }
    }

    /// Stops showing the images of `name` until they are confirmed again.
    pub fn withdraw(&mut self, name: &StreamKey) {
        let keys = self.streams.get(name).map(|stream| stream.keys.clone());
        for key in keys.into_iter().flatten() {
            self.answer(&key, Answer::Waiting);
        }
    }

    /// Records that the server of `name`'s space cannot be reached. Returns
    /// whether that is news.
    pub fn unreachable(&mut self, name: &StreamKey) -> bool {
        self.streams
            .get_mut(name)
            .is_some_and(|stream| !std::mem::replace(&mut stream.unreachable, true))
    }

    /// Removes every answer that has lapsed. Returns the spaces whose lookups
    /// may now differ, and when to call this next.
    pub fn expire(&mut self, now: Instant) -> (BTreeSet<SpaceId>, Option<Instant>) {
        let lapsed: Vec<_> = self
            .entries
            .iter()
            .filter(|(_, entry)| entry.answer.until().is_some_and(|until| until <= now))
            .map(|(key, _)| key.clone())
            .collect();
        let mut changed = BTreeSet::new();
        for key in &lapsed {
            changed.insert(key.space);
            if self.entries[key].stream.is_some() {
                self.answer(key, Answer::Waiting);
            } else {
                self.remove(key);
            }
        }
        if self.entries.len() < self.limits.images {
            changed.append(&mut self.starved);
        }
        let held = self.entries.keys().map(|key| (key.space, viewer(key)));
        let held: BTreeSet<_> = held.collect();
        self.newest.retain(|of, _| held.contains(of));
        self.plans.retain(|_, plan| plan.strong_count() > 0);
        self.lapse = self
            .entries
            .values()
            .filter_map(|entry| entry.answer.until())
            .min();
        (changed, self.lapse)
    }

    /// Accepts the evidence of a session that has opened.
    pub fn admit(&mut self, viewer: Viewer, evidence: &Arc<ForwardedSession>) {
        let live = |sessions: &mut Vec<Weak<ForwardedSession>>| {
            sessions.retain(|session| session.strong_count() > 0);
            !sessions.is_empty()
        };
        let sessions = self.viewers.entry(viewer).or_default();
        live(sessions);
        sessions.push(Arc::downgrade(evidence));
        if self.viewers.len() >= self.sweep {
            self.viewers.retain(|_, sessions| live(sessions));
            self.sweep = 64.max(2 * self.viewers.len());
        }
    }

    /// The evidence of a session `viewer` has open.
    pub fn evidence(&self, viewer: &Viewer) -> Option<Arc<ForwardedSession>> {
        let sessions = self.viewers.get(viewer)?;
        sessions.iter().rev().find_map(Weak::upgrade)
    }

    /// The plan `hash` if an image holds it. The caller has learned the hash
    /// from a source that shows it to the caller's viewer.
    pub fn plan(&self, hash: PlanHash) -> Option<Arc<InstalledPlan>> {
        self.plans.get(&hash)?.upgrade()
    }

    pub fn install(&mut self, hash: PlanHash, plan: &Arc<InstalledPlan>) {
        self.plans.insert(hash, Arc::downgrade(plan));
    }
}

#[cfg(test)]
mod tests;
