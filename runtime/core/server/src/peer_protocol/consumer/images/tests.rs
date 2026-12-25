//! Checks what the cache shows, and for how long, without a network.

use super::*;
use crate::directory::remote::tests::profile;
use commonfabric_core_abi::peer::Binding;
use commonfabric_core_ir::identity::Id;
use std::sync::LazyLock;

const SPACE: SpaceId = [0x77; 32];
const HERE: SpaceId = [0x11; 32];
const ADA: Viewer = (PrincipalId([1; 32]), [2; 32]);

/// A cache, the session that admits its viewer, and a clock.
struct Held {
    cache: Cache,
    session: Option<Arc<ForwardedSession>>,
    now: Instant,
}

fn session() -> Arc<ForwardedSession> {
    Arc::new(ForwardedSession {
        principal: ADA.0.0,
        binding: Binding {
            slot: 0,
            anchor: [0; 32],
            render_validity_ms: 0,
            public_key: vec![],
        },
        binding_proof: vec![],
        delegation: None,
        authority: "host.test".into(),
    })
}

fn key(instance: u8) -> ImageKey {
    ImageKey {
        space: SPACE,
        instance: Id::from_bytes([instance; 32]),
        viewer: ADA.0,
        authority: ADA.1,
        exports: Arc::new(["name".to_owned()].into()),
        path: [HERE].into(),
        open_levels: 1,
    }
}

fn image() -> ExportImage {
    static IMAGE: LazyLock<ExportImage> = LazyLock::new(|| profile("Ada", 1));
    IMAGE.clone()
}

const fn at(epoch: u64, generation: u64, position: u64) -> Cut {
    Cut {
        epoch,
        generation,
        position,
    }
}

fn seconds(n: u64) -> Duration {
    Duration::from_secs(n)
}

impl Held {
    fn new() -> Self {
        Self::with(Limits::default())
    }

    fn with(limits: Limits) -> Self {
        let mut cache = Cache::new(limits);
        let session = session();
        cache.admit(ADA, &session);
        Self {
            cache,
            session: Some(session),
            now: Instant::now(),
        }
    }

    /// Asks for `key` and returns the stream that serves it.
    fn need(&mut self, key: &ImageKey) -> StreamKey {
        let started = self.cache.need(key, self.now).map(|start| start.stream);
        started.unwrap_or_else(|| self.cache.entries[key].stream.clone().unwrap())
    }

    /// Shows one image of 100 bytes for each of `keys`, confirmed by a renewal
    /// sent now.
    fn show(&mut self, stream: &StreamKey, keys: &[&ImageKey], cut: Cut) -> bool {
        let arrived = keys.iter().map(|&key| (key.clone(), (image(), 100)));
        let until = self.now + LEASE;
        self.cache
            .publish(stream, cut, until, arrived.collect(), [], self.now)
            .unwrap()
    }

    /// Confirms images that did not change.
    fn renew(&mut self, stream: &StreamKey, keys: &[&ImageKey], cut: Cut) -> bool {
        let kept = keys.iter().map(|&key| key.clone());
        let until = self.now + LEASE;
        self.cache
            .publish(stream, cut, until, BTreeMap::new(), kept, self.now)
            .unwrap()
    }

    fn get(&mut self, key: &ImageKey) -> RemoteLookup {
        self.cache.get(key, self.now).0
    }

    /// The cut of the image shown for `key`.
    fn cut(&mut self, key: &ImageKey) -> Option<Cut> {
        match self.get(key) {
            RemoteLookup::Ready(image) => Some(image.cut),
            _ => None,
        }
    }

    fn pending(&mut self, key: &ImageKey) -> bool {
        matches!(self.get(key), RemoteLookup::Pending)
    }

    fn refused(&mut self, key: &ImageKey) -> bool {
        matches!(self.get(key), RemoteLookup::Refused)
    }

    fn unavailable(&mut self, key: &ImageKey) -> bool {
        matches!(self.get(key), RemoteLookup::Unavailable)
    }
}

/// XSPACE-24, XSPACE-25. Only a renewal extends an image, and time alone ends
/// it.
#[test]
fn an_image_is_shown_for_one_lease_after_its_renewal_was_sent() {
    let (mut held, key) = (Held::new(), key(1));
    assert!(held.pending(&key));
    let stream = held.need(&key);
    assert!(held.show(&stream, &[&key], at(1, 0, 5)));
    assert_eq!(held.cache.lapse, Some(held.now + LEASE));

    held.now += LEASE - seconds(1);
    assert_eq!(held.cut(&key), Some(at(1, 0, 5)));
    assert!(!held.renew(&stream, &[&key], at(1, 0, 5)));
    held.now += seconds(2);
    assert_eq!(held.cut(&key), Some(at(1, 0, 5)));

    // The image is gone at its deadline, whether or not it was removed yet.
    held.now += LEASE - seconds(2);
    assert!(held.pending(&key));
    let (changed, next) = held.cache.expire(held.now);
    assert_eq!((changed, next), ([SPACE].into(), None));
    assert_eq!(held.cache.bytes, 0);
    assert!(held.pending(&key));
}

#[test]
fn an_answer_later_than_its_own_lease_shows_nothing() {
    let (mut held, key) = (Held::new(), key(1));
    let stream = held.need(&key);
    let arrived = [(key.clone(), (image(), 100))].into();
    let late = held
        .cache
        .publish(&stream, at(1, 0, 5), held.now, arrived, [], held.now);
    assert_eq!(late, Err(Outdated));
    assert!(held.pending(&key));
}

/// XSPACE-49, ADDR-15. A refusal takes effect at once, for its own image.
#[test]
fn a_refused_image_is_gone_at_once_and_asked_for_again_a_lease_later() {
    let (mut held, one, two) = (Held::new(), key(1), key(2));
    let stream = held.need(&one);
    held.need(&two);
    held.show(&stream, &[&one, &two], at(1, 0, 5));

    held.cache.refuse(&one, held.now);
    assert!(held.refused(&one));
    assert_eq!(held.cut(&two), Some(at(1, 0, 5)));
    // An image that was on its way cannot bring it back.
    held.show(&stream, &[&one], at(1, 0, 6));
    held.renew(&stream, &[&one], at(1, 0, 6));
    assert!(held.refused(&one));
    assert!(held.cache.need(&one, held.now).is_none());
    assert!(held.refused(&one));

    held.now += LEASE;
    // The reaper may not have run yet.
    assert!(held.pending(&one));
    held.need(&one);
    assert!(held.pending(&one));
    held.show(&stream, &[&one], at(1, 0, 7));
    assert_eq!(held.cut(&one), Some(at(1, 0, 7)));

    held.cache.refuse_stream(&stream, held.now);
    assert!(held.refused(&one) && held.refused(&two));
    assert!(held.cache.wanted(&stream, true, held.now).is_none());
    held.now += LEASE;
    let (changed, _) = held.cache.expire(held.now);
    assert_eq!(changed, [SPACE].into());
    assert!(held.cache.entries.is_empty() && held.cache.counts.is_empty());
}

/// XSPACE-19. A viewer's images of a space never mix two epochs or
/// generations.
#[test]
fn a_newer_epoch_or_generation_replaces_every_older_image_of_its_viewer() {
    let (mut held, one) = (Held::new(), key(1));
    // Another path leads to a stream of its own.
    let two = ImageKey {
        path: [HERE, [0x12; 32]].into(),
        ..key(2)
    };
    let (first, second) = (held.need(&one), held.need(&two));
    assert_ne!(first, second);
    held.show(&first, &[&one], at(1, 0, 9));
    held.show(&second, &[&two], at(1, 0, 9));
    // Someone else's stream has not met the new server yet.
    let bob = session();
    let theirs = ImageKey {
        viewer: PrincipalId([3; 32]),
        ..key(1)
    };
    held.cache.admit(viewer(&theirs), &bob);
    let third = held.need(&theirs);
    held.show(&third, &[&theirs], at(1, 0, 9));

    // The position may go back, because a restore loses commits.
    assert!(held.show(&first, &[&one], at(2, 1, 3)));
    assert_eq!(held.cut(&one), Some(at(2, 1, 3)));
    assert!(held.pending(&two));
    assert_eq!(held.cut(&theirs), Some(at(1, 0, 9)));

    // The server that had the space before still answers.
    let old = [(two.clone(), (image(), 100))].into();
    let until = held.now + LEASE;
    let answer = held
        .cache
        .publish(&second, at(1, 0, 10), until, old, [], held.now);
    assert_eq!(answer, Err(Outdated));
    assert!(held.pending(&two));
    assert_eq!(held.cut(&one), Some(at(2, 1, 3)));

    // An older image that no stream renews goes too.
    held.now += HOLD;
    assert!(held.cache.wanted(&first, false, held.now).is_none());
    held.show(&second, &[&two], at(2, 2, 1));
    assert!(!held.cache.entries.contains_key(&one));
}

#[test]
fn an_answer_that_shows_nothing_rules_out_no_other() {
    let (mut held, one) = (Held::new(), key(1));
    let stream = held.need(&one);
    let answer = |held: &mut Held, until| {
        let newer = at(2, 0, 1);
        held.cache
            .publish(&stream, newer, until, BTreeMap::new(), [], held.now)
    };
    // One that came too late, and one for an image that is not wanted now.
    let now = held.now;
    assert_eq!(answer(&mut held, now), Err(Outdated));
    held.cache.refuse(&one, now);
    // An image given up while its refusal was on the way stays away.
    held.cache.refuse(&key(2), now);
    assert!(held.pending(&key(2)));
    assert_eq!(answer(&mut held, now + LEASE), Ok(false));

    held.now += LEASE;
    held.cache.wanted(&stream, false, held.now);
    let stream = held.need(&one);
    assert!(held.show(&stream, &[&one], at(1, 0, 5)));
}

#[test]
fn a_renewal_moves_unchanged_images_to_its_cut_without_waking_their_readers() {
    let (mut held, one, two) = (Held::new(), key(1), key(2));
    let stream = held.need(&one);
    held.need(&two);
    held.show(&stream, &[&one, &two], at(1, 0, 5));
    assert!(!held.renew(&stream, &[&one, &two], at(1, 0, 6)));
    assert_eq!(held.cut(&one), Some(at(1, 0, 6)));
    assert_eq!(held.cut(&two), Some(at(1, 0, 6)));

    // A turn that needs a later cut hears of it, and only of a later one.
    assert!(held.cache.need(&one, held.now).is_none());
    assert!(held.cache.wanted(&stream, false, held.now).unwrap().renew);
    assert!(!held.cache.wanted(&stream, false, held.now).unwrap().renew);
    assert!(held.renew(&stream, &[&one, &two], at(1, 0, 7)));
    held.cache.need(&one, held.now);
    assert!(!held.renew(&stream, &[&one], at(1, 0, 7)));
    assert!(held.renew(&stream, &[&one], at(1, 0, 8)));
    assert!(!held.renew(&stream, &[&one], at(1, 0, 9)));
}

/// XSPACE-26. An image that nobody reads stops being renewed.
#[test]
fn an_unread_image_leaves_its_stream_and_lives_out_its_lease() {
    let (mut held, one, two) = (Held::new(), key(1), key(2));
    let stream = held.need(&one);
    held.need(&two);
    held.show(&stream, &[&one], at(1, 0, 5));

    // An open view keeps both, however long ago they were read.
    held.now += HOLD;
    let wanted = held.cache.wanted(&stream, true, held.now).unwrap();
    assert_eq!(wanted.keys, [one.clone(), two.clone()].into());
    held.need(&two);
    let wanted = held.cache.wanted(&stream, false, held.now).unwrap();
    assert_eq!(wanted.keys, [two.clone()].into());

    held.now += seconds(1);
    let (lookup, start) = held.cache.get(&one, held.now);
    assert!(matches!(lookup, RemoteLookup::Ready(_)) && start.is_none());
    // Reading it put it back on the stream that still runs.
    assert_eq!(held.cache.entries[&one].stream.as_ref(), Some(&stream));

    held.now += HOLD;
    assert!(held.cache.wanted(&stream, false, held.now).is_none());
    assert!(held.cache.wanted(&stream, false, held.now).is_none());
    assert!(!held.cache.entries.contains_key(&two));
    held.cache.expire(held.now);
    assert!(held.cache.entries.is_empty() && held.cache.newest.is_empty());
}

#[test]
fn reading_a_held_image_whose_stream_ended_starts_another() {
    let (mut held, key) = (Held::new(), key(1));
    let stream = held.need(&key);
    held.now += seconds(8);
    held.show(&stream, &[&key], at(1, 0, 5));
    held.now += seconds(2);
    assert!(held.cache.wanted(&stream, false, held.now).is_none());
    let (lookup, start) = held.cache.get(&key, held.now);
    assert!(matches!(lookup, RemoteLookup::Ready(_)));
    assert_eq!(start.unwrap().stream, stream);

    // After the viewer's last session, the image is shown but not renewed.
    held.session = None;
    assert!(held.cache.wanted(&stream, true, held.now).is_none());
    let (lookup, start) = held.cache.get(&key, held.now);
    assert!(matches!(lookup, RemoteLookup::Ready(_)) && start.is_none());
}

/// XSPACE-17. Nothing is asked for a viewer who has no session here.
#[test]
fn only_a_viewer_with_an_open_session_can_ask() {
    let (mut held, key) = (Held::new(), key(1));
    held.session = None;
    assert!(held.unavailable(&key));
    assert!(held.cache.need(&key, held.now).is_none());
    assert!(held.cache.entries.is_empty());

    let (first, second) = (session(), session());
    held.cache.admit(ADA, &first);
    held.cache.admit(ADA, &second);
    assert!(held.pending(&key));
    assert!(Arc::ptr_eq(&held.cache.evidence(&ADA).unwrap(), &second));
    drop(second);
    assert!(Arc::ptr_eq(&held.cache.evidence(&ADA).unwrap(), &first));

    // The table forgets viewers who left.
    for n in 0..200_u8 {
        held.cache
            .admit((PrincipalId([n; 32]), [3; 32]), &session());
    }
    assert!(held.cache.viewers.len() < 65);
    assert!(held.cache.evidence(&ADA).is_some());
}

/// XSPACE-59, XSPACE-62. A derivation that would return to a space it crossed,
/// or cross more than sixteen, is unavailable at once.
#[test]
fn a_cycle_or_a_path_that_is_too_long_is_unavailable_at_once() {
    let mut held = Held::new();
    let path = |spaces: Vec<SpaceId>| ImageKey {
        path: spaces.into(),
        ..key(1)
    };
    let named = |names: Vec<String>| ImageKey {
        exports: Arc::new(names.into_iter().collect()),
        ..key(1)
    };
    let long = |n: u8| (1..=n).map(|n| [n; 32]).collect::<Vec<_>>();
    for unaskable in [
        path(vec![HERE, SPACE]),
        path(vec![HERE, [2; 32], HERE]),
        path(long(17)),
        named(vec![String::new()]),
        named(vec!["x".repeat(257)]),
        named((0..257).map(|n| n.to_string()).collect()),
    ] {
        assert!(held.unavailable(&unaskable));
        assert!(held.cache.need(&unaskable, held.now).is_none());
    }
    assert!(held.cache.entries.is_empty());
    for askable in [path(long(16)), named(vec![])] {
        assert!(held.pending(&askable));
        held.need(&askable);
    }
}

#[test]
fn an_unreachable_server_is_reported_once_and_still_shows_a_live_image() {
    let (mut held, one, two) = (Held::new(), key(1), key(2));
    let stream = held.need(&one);
    held.show(&stream, &[&one], at(1, 0, 5));
    held.need(&two);
    assert!(held.cache.unreachable(&stream));
    assert!(!held.cache.unreachable(&stream));
    assert_eq!(held.cut(&one), Some(at(1, 0, 5)));
    assert!(held.unavailable(&two));

    held.show(&stream, &[&two], at(1, 0, 6));
    held.cache.withdraw(&stream);
    assert!(held.pending(&one) && held.pending(&two));

    held.cache.refuse_stream(&stream, held.now);
    assert!(!held.cache.unreachable(&stream));
    held.cache.withdraw(&stream);
    assert!(held.refused(&one));
}

#[test]
fn a_full_stream_leaves_further_images_to_another() {
    let mut held = Held::new();
    let first = held.need(&key(0));
    for instance in 1..MAX_WATCHES {
        assert_eq!(held.need(&key(instance.try_into().unwrap())), first);
    }
    let next = key(MAX_WATCHES.try_into().unwrap());
    let second = held.need(&next);
    assert_ne!(second, first);
    held.cache.fail(&key(0), held.now);
    assert_eq!(held.need(&key(200)), first);
}

#[test]
fn a_full_cache_gives_up_what_nobody_reads_and_never_a_refusal() {
    let mut held = Held::with(Limits {
        images: 3,
        ..Limits::default()
    });
    let stream = held.need(&key(1));
    for instance in 2..=3 {
        held.need(&key(instance));
    }
    held.cache.refuse(&key(1), held.now);
    // Two are in use, and forgetting the third would let its viewer ask again.
    assert!(held.cache.need(&key(4), held.now).is_none());
    assert!(!held.cache.entries.contains_key(&key(4)));
    assert_eq!(held.cache.starved, [SPACE].into());

    // An image with a stream goes once it has lain unread for long enough.
    held.now += LEASE;
    let (changed, _) = held.cache.expire(held.now);
    assert_eq!(changed, [SPACE].into());
    assert!(held.cache.starved.is_empty());
    held.need(&key(4));
    held.now += IDLE;
    held.get(&key(2));
    held.need(&key(5));
    assert!(!held.cache.entries.contains_key(&key(3)));
    assert!(held.cache.entries.contains_key(&key(2)));
    let wanted = held.cache.wanted(&stream, true, held.now).unwrap();
    assert_eq!(wanted.keys, [key(2), key(4), key(5)].into());
}

#[test]
fn one_viewer_cannot_take_the_room_of_another() {
    let mut held = Held::with(Limits {
        viewer_images: 1,
        ..Limits::default()
    });
    let grace = (PrincipalId([9; 32]), [2; 32]);
    let other = session();
    held.cache.admit(grace, &other);
    held.need(&key(1));
    let theirs = ImageKey {
        viewer: grace.0,
        ..key(1)
    };
    held.need(&theirs);
    held.now += IDLE;
    held.need(&key(2));
    assert!(held.cache.entries.contains_key(&theirs));
    assert!(!held.cache.entries.contains_key(&key(1)));

    // Freed room wakes the views that found none.
    held.cache.need(&key(3), held.now);
    held.cache.lapsing = Arc::default();
    held.cache.remove(&key(2));
    assert_eq!(held.cache.expire(held.now).0, [SPACE].into());
}

#[test]
fn images_past_the_byte_limit_are_unavailable() {
    let mut held = Held::with(Limits {
        bytes: 150,
        ..Limits::default()
    });
    let stream = held.need(&key(1));
    held.need(&key(2));
    held.show(&stream, &[&key(1), &key(2)], at(1, 0, 5));
    assert_eq!(held.cache.bytes, 100);
    assert_eq!(held.cut(&key(1)), Some(at(1, 0, 5)));
    assert!(held.unavailable(&key(2)));
    // A newer image takes the place of the one it follows.
    held.show(&stream, &[&key(1)], at(1, 0, 6));
    assert_eq!(held.cache.bytes, 100);
    held.now += RETRY;
    held.cache.expire(held.now);
    assert!(held.pending(&key(2)));
}

impl Held {
    /// Shows an image for `key` that has `levels` levels.
    fn show_levels(&mut self, stream: &StreamKey, key: &ImageKey, levels: usize, cut: Cut) {
        let image = ExportImage { levels, ..image() };
        let until = self.now + LEASE;
        let arrived = [(key.clone(), (image, 100))].into();
        let shown = self
            .cache
            .publish(stream, cut, until, arrived, [], self.now);
        shown.unwrap();
    }

    /// Asks for an image at each depth, and returns the depths that are watched.
    fn asks(&mut self, depths: std::ops::RangeInclusive<u8>) -> Vec<u8> {
        for depth in depths {
            let _ = self.cache.need(&key(1).below(depth), self.now);
        }
        let keys = self.cache.entries.keys();
        keys.map(|key| key.open_levels).collect()
    }
}

/// XSPACE-59. A new image replaces the old one for all depths together.
#[test]
fn one_image_serves_every_depth_that_has_room_for_it() {
    for first in [1, 4] {
        let (mut held, asked) = (Held::new(), key(1).below(first));
        let stream = held.need(&asked);
        assert_eq!(held.asks(1..=16), [first]);
        assert!((1..=16).all(|depth| held.pending(&key(1).below(depth))));

        // The image has two levels, so it needs room for them.
        held.show_levels(&stream, &asked, 2, at(1, 0, 5));
        for position in [5, 6] {
            held.show_levels(&stream, &asked, 2, at(1, 0, position));
            for depth in 1..=16 {
                let shown = held.cut(&key(1).below(depth));
                let expected = (depth <= 14).then_some(at(1, 0, position));
                assert_eq!(shown, expected, "{depth}");
            }
        }
        assert_eq!(held.asks(1..=16), [first, 15, 16]);
        assert_eq!(held.cache.streams.len(), 1);
    }
}

/// XSPACE-59. An image that used all the levels that it had can lack an instance.
/// Which depth asked first makes no difference for what the others show.
#[test]
fn an_image_that_was_cut_short_serves_its_own_depth() {
    for first in 1..=4 {
        let (mut held, asked) = (Held::new(), key(1).below(first));
        let stream = held.need(&asked);
        assert_eq!(held.asks(1..=4), [first]);
        held.show_levels(&stream, &asked, 16 - usize::from(first), at(1, 0, 5));
        for depth in 1..=4 {
            let shown = held.cut(&key(1).below(depth));
            assert_eq!(shown.is_some(), depth == first, "{first}, {depth}");
        }
        // The others now ask together.
        assert_eq!(held.asks(1..=4), [1, 2, 3, 4]);
    }
}

/// XSPACE-49. A refusal concerns the viewer and not the depth. Everything else that
/// names an image keeps images apart.
#[test]
fn only_the_depth_of_a_read_is_shared() {
    let (mut held, asked) = (Held::new(), key(1).below(2));
    let grace = (PrincipalId([9; 32]), ADA.1);
    let bounded = (ADA.0, [3; 32]);
    let sessions = [session(), session()];
    held.cache.admit(grace, &sessions[0]);
    held.cache.admit(bounded, &sessions[1]);
    let stream = held.need(&asked);
    held.show_levels(&stream, &asked, 0, at(1, 0, 5));
    assert_eq!(held.cut(&asked.below(1)), Some(at(1, 0, 5)));
    let apart = [
        ImageKey {
            viewer: grace.0,
            ..asked.below(1)
        },
        ImageKey {
            authority: bounded.1,
            ..asked.below(1)
        },
        ImageKey {
            exports: Arc::new(["title".to_owned()].into()),
            ..asked.below(1)
        },
        ImageKey {
            path: [HERE, [0x22; 32]].into(),
            ..asked.below(1)
        },
        key(2),
    ];
    for other in &apart {
        assert!(held.pending(other), "{other:?}");
        let _ = held.cache.need(other, held.now);
    }
    assert_eq!(held.cache.entries.len(), 1 + apart.len());

    held.cache.refuse(&asked, held.now);
    assert!((1..=16).all(|depth| held.refused(&key(1).below(depth))));
    assert!(apart.iter().all(|other| held.pending(other)));
}

#[test]
fn a_plan_is_kept_for_as_long_as_an_image_uses_it() {
    let mut held = Held::new();
    let shown = image().plan;
    let (executable, hash) = (
        shown.verified().executable().clone(),
        shown.verified().hash(),
    );
    let plan = Arc::new(InstalledPlan::from_executable(executable, hash).unwrap());
    assert!(held.cache.plan(hash).is_none());
    held.cache.install(hash, &plan);
    assert!(Arc::ptr_eq(&held.cache.plan(hash).unwrap(), &plan));
    drop(plan);
    assert!(held.cache.plan(hash).is_none());
    held.cache.expire(held.now);
    assert!(held.cache.plans.is_empty());
}
