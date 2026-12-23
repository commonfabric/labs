//! Limits the reads of instances that show each other, and keeps the values
//! of an instance that one read shows more than once.

use super::Frame;
use crate::{directory::application::ProviderExpiry, exec_core::diagnostics, resolve::Identifier};
use commonfabric_core_kernel::{LabelDictionary, TimedLabel};
use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, BTreeSet},
    iter::successors,
    rc::Rc,
};

/// The number of references that one path follows.
const REFERENCES: usize = 12;
/// The number of patterns that one path mounts inside each other. References
/// do not count here.
const MOUNTS: usize = 12;
/// How often a read that left nothing out composes instances again that it has
/// composed twice. Its other repetitions use the kept values.
const REPEATED: usize = 4096;
/// How often a read composes instances again once it has left a reference out.
/// The index is the number of references from a shown page to the instance that
/// refers, so what every page itself refers to comes first.
const REPEATED_IN_GROUP: [usize; 3] = [1024, 256, 128];
/// The rows that one read keeps in the values of repeated instances. An
/// instance counts as [`Shown::OWN_COST`] more.
const KEPT: usize = 32_768;

/// Why a path ends at an instance that is not on it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Limit {
    References,
    Mounts,
    Repeated,
}

impl Limit {
    fn name(self) -> &'static str {
        match self {
            Self::References => "references",
            Self::Mounts => "mounts",
            Self::Repeated => "repeated",
        }
    }
}

/// The finished values of an instance that a page refers to.
pub(crate) struct Shown {
    pub frame: Frame,
    /// Includes every instance that the read composed on the way.
    pub dependencies: BTreeSet<Identifier>,
    pub expiry: ProviderExpiry,
}

impl Shown {
    const OWN_COST: usize = 16;

    fn cost(&self) -> usize {
        Self::OWN_COST + self.frame.world.rows.len()
    }
}

struct Kept {
    shown: Rc<Shown>,
    /// The public label of the dictionary that holds the labels of `shown`.
    public: TimedLabel,
    /// The number of references that the longest path below the instance has.
    height: usize,
}

/// What the paths of one read have in common.
#[derive(Default)]
struct Read {
    /// How often the read composed each instance.
    composed: RefCell<BTreeMap<Identifier, usize>>,
    /// The repetitions that count against the limit in force.
    repeated: Cell<usize>,
    left_out: Cell<bool>,
    kept: RefCell<BTreeMap<Identifier, Kept>>,
    /// What `kept` holds, see [`KEPT`].
    cost: Cell<usize>,
    /// The limits that a diagnostic has named.
    reported: RefCell<BTreeSet<Limit>>,
}

/// The instances from the one that a session reads to the one that is being
/// composed.
#[derive(Clone)]
pub(crate) struct ReadPath<'a> {
    /// Empty at the start of [`ReadPath::arguments`].
    instance: Option<Identifier>,
    parent: Option<&'a ReadPath<'a>>,
    /// References since the start of the read.
    references: usize,
    /// Mounted patterns since the start of the read.
    mounts: usize,
    /// References since the start of the page. The instances that the session's
    /// own page refers to are pages here, because a list shows them as such.
    distance: usize,
    /// The largest number of `references` on a path through this instance.
    longest: Cell<usize>,
    /// Whether a path through this instance ended at a reference.
    left_out: Cell<bool>,
    read: Rc<Read>,
}

impl<'a> ReadPath<'a> {
    pub fn new(instance: Identifier) -> Self {
        Self {
            instance: Some(instance),
            ..Self::arguments()
        }
    }

    /// Starts at the instances that the arguments of an event refer to. They
    /// share the limits of one read. The instance that handles the event is
    /// not on the path, because the event does not read its values.
    pub fn arguments() -> Self {
        Self {
            instance: None,
            parent: None,
            references: 0,
            mounts: 0,
            distance: 0,
            longest: Cell::new(0),
            left_out: Cell::new(false),
            read: Default::default(),
        }
    }

    /// Follows a reference to another instance (XSPACE-59). The reader takes
    /// the instance as unavailable when it is already on the path, the path is
    /// too long or the read has repeated too much.
    ///
    /// Instances that show each other have far more paths than members, and
    /// the values that one path leaves out differ from those of another path.
    /// Such a read cannot use kept values, so it has a lower limit. The
    /// references of the page that the session reads are always followed.
    pub fn enter(&'a self, instance: Identifier) -> Option<Self> {
        if self.holds(|above| *above == instance) {
            self.leave_out();
            return None;
        }
        let references = self.references + 1;
        if references > REFERENCES {
            self.end(instance, Limit::References);
            return None;
        }
        let composed = {
            let composed = self.read.composed.borrow();
            composed.get(&instance).copied().unwrap_or_default()
        };
        let (counts, limit) = if self.read.left_out.get() {
            let near = self.distance < REPEATED_IN_GROUP.len();
            let limit = REPEATED_IN_GROUP[self.distance.min(REPEATED_IN_GROUP.len() - 1)];
            (composed > 0 || !near, limit)
        } else {
            (composed > 1, REPEATED)
        };
        if counts && self.references > 0 {
            if self.read.repeated.get() >= limit {
                self.end(instance, Limit::Repeated);
                return None;
            }
            self.read.repeated.set(self.read.repeated.get() + 1);
        }
        let mut all = self.read.composed.borrow_mut();
        all.insert(instance, composed + 1);
        self.reach(references);
        #[cfg(feature = "measure")]
        crate::directory::measurement::record(
            crate::directory::measurement::Observation::Composed(instance),
        );
        Some(Self {
            instance: Some(instance),
            parent: Some(self),
            references,
            mounts: self.mounts,
            distance: if self.references == 0 {
                0
            } else {
                self.distance + 1
            },
            longest: Cell::new(references),
            left_out: Cell::new(false),
            read: self.read.clone(),
        })
    }

    /// Returns the values of an instance that this read has composed before,
    /// if following the reference would give the same ones. That holds when
    /// none of the instances below it is on this path, the path stays within
    /// its limit, and `labels` is the dictionary of these values.
    pub fn kept(&self, instance: Identifier, labels: &LabelDictionary) -> Option<Rc<Shown>> {
        let kept = self.read.kept.borrow();
        let kept = kept.get(&instance)?;
        let longest = self.references + 1 + kept.height;
        let below = &kept.shown.dependencies;
        if kept.public != labels.public()
            || longest > REFERENCES
            || self.holds(|above| *above == instance || below.contains(above))
        {
            return None;
        }
        self.reach(longest);
        Some(kept.shown.clone())
    }

    /// Keeps the values of this instance for the rest of the read if they are
    /// complete. A list can show thousands of instances once each, so only the
    /// second composition of an instance is kept.
    pub fn finish(self, shown: Shown, labels: &LabelDictionary) -> Rc<Shown> {
        let shown = Rc::new(shown);
        let Some(instance) = self.instance else {
            return shown;
        };
        let read = &self.read;
        let cost = read.cost.get() + shown.cost();
        let again = read.composed.borrow()[&instance] > 1;
        if again && !self.left_out.get() && cost <= KEPT {
            let kept = Kept {
                shown: shown.clone(),
                public: labels.public(),
                height: self.longest.get() - self.references,
            };
            let replaced = read.kept.borrow_mut().insert(instance, kept);
            read.cost
                .set(cost - replaced.map_or(0, |kept| kept.shown.cost()));
        }
        shown
    }

    /// Continues in a pattern that is mounted inside the same instance.
    pub fn mount(&self) -> Option<Self> {
        if self.mounts >= MOUNTS {
            self.end(self.instance?, Limit::Mounts);
            return None;
        }
        Some(Self {
            mounts: self.mounts + 1,
            ..self.clone()
        })
    }

    /// Starts again at an instance whose own view is shown. Its view reads the
    /// same values inside another page as on its own, within the limits of the
    /// whole read.
    pub fn alone(&self) -> Self {
        Self {
            parent: None,
            distance: 0,
            ..self.clone()
        }
    }

    /// Whether this is the instance that a session reads, outside of every
    /// mounted pattern.
    pub fn is_start(&self) -> bool {
        self.references + self.mounts == 0
    }

    fn holds(&self, matches: impl Fn(&Identifier) -> bool) -> bool {
        let mut above = self.above().filter_map(|path| path.instance.as_ref());
        above.any(matches)
    }

    fn above(&self) -> impl Iterator<Item = &ReadPath<'a>> {
        successors(Some(self), |path| path.parent)
    }

    fn reach(&self, references: usize) {
        for path in self.above() {
            path.longest.set(path.longest.get().max(references));
        }
    }

    fn leave_out(&self) {
        for path in self.above() {
            path.left_out.set(true);
        }
        let read = &self.read;
        if !read.left_out.replace(true) && read.repeated.get() < REPEATED {
            read.repeated.set(0);
        }
    }

    /// Names the first instance that a limit leaves out of the read.
    fn end(&self, instance: Identifier, limit: Limit) {
        self.leave_out();
        if self.read.reported.borrow_mut().insert(limit) {
            diagnostics::left_out(&instance, limit.name());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use commonfabric_core_exec::{World, cfc::Session, client::BrowserSession};
    use commonfabric_core_ir::{identity::Id, plan::PlanHash};
    use commonfabric_core_kernel::{Clearance, make_principal};

    fn id(n: usize) -> Identifier {
        let mut id = [0; 32];
        id[..8].copy_from_slice(&n.to_le_bytes());
        id
    }

    fn shown(below: &[usize], labels: &LabelDictionary) -> Shown {
        let actor = BrowserSession {
            id: vec![],
            principal: "did:key:zReader".into(),
        };
        let session = Session::authenticated(
            actor.principal.as_str().into(),
            labels.public(),
            Clearance::new(&make_principal(0, &[]), &[], Default::default()),
            vec![],
            vec![],
            0,
        );
        let hash = PlanHash([0; 32]);
        let instance = Id::from_bytes([0; 32]);
        Shown {
            frame: Frame::directory(hash, instance, actor, session, World::default(), 0),
            dependencies: below.iter().map(|n| id(*n)).collect(),
            expiry: Default::default(),
        }
    }

    /// Composes `instance` and what it refers to like a reader does. Returns
    /// the instances that are inside it.
    fn show(
        path: &ReadPath<'_>,
        instance: usize,
        labels: &LabelDictionary,
        references: &dyn Fn(usize) -> Vec<usize>,
    ) -> Option<BTreeSet<Identifier>> {
        if let Some(kept) = path.kept(id(instance), labels) {
            return Some(kept.dependencies.clone());
        }
        let next = path.enter(id(instance))?;
        let mut composed = shown(&[], labels);
        for reference in references(instance) {
            composed.dependencies.insert(id(reference));
            let below = show(&next, reference, labels, references);
            composed.dependencies.extend(below.unwrap_or_default());
        }
        Some(next.finish(composed, labels).dependencies.clone())
    }

    fn total(path: &ReadPath<'_>) -> usize {
        path.read.composed.borrow().values().sum()
    }

    fn reported(path: &ReadPath<'_>) -> Vec<Limit> {
        path.read.reported.borrow().iter().copied().collect()
    }

    #[test]
    fn a_path_ends_at_an_instance_that_it_contains_and_at_its_limit() {
        let start = ReadPath::new(id(0));
        assert!(start.enter(id(0)).is_none());
        let first = start.enter(id(1)).unwrap();
        assert!(first.enter(id(0)).is_none());
        // An instance that two others refer to is on neither path.
        assert!(first.enter(id(2)).is_some());
        assert!(start.enter(id(2)).is_some());
        // A page inside another one can read the page around it.
        assert!(first.alone().enter(id(1)).is_none());
        assert!(first.alone().enter(id(0)).is_some());
        assert_eq!(reported(&start), []);

        fn length(path: &ReadPath<'_>, n: usize) -> usize {
            path.enter(id(n)).map_or(n - 1, |next| length(&next, n + 1))
        }
        assert_eq!(length(&start, 1), REFERENCES);
        assert_eq!(reported(&start), [Limit::References]);
    }

    #[test]
    fn the_arguments_of_an_event_share_one_read() {
        let labels = LabelDictionary::new();
        let start = ReadPath::arguments();
        // Both arguments refer to the third instance.
        let next = |n: usize| if n < 3 { vec![3] } else { vec![] };
        for n in [1, 2, 3, 1] {
            assert!(show(&start, n, &labels, &next).is_some());
        }
        assert_eq!(total(&start), 5);
    }

    #[test]
    fn mounted_patterns_and_references_have_limits_of_their_own() {
        fn depth(path: &ReadPath<'_>) -> usize {
            path.mount().map_or(0, |next| 1 + depth(&next))
        }
        fn length(path: &ReadPath<'_>, n: usize) -> usize {
            path.enter(id(n)).map_or(n - 1, |next| length(&next, n + 1))
        }
        let start = ReadPath::new(id(0));
        assert!(start.is_start());
        let mounted = start.mount().unwrap().mount().unwrap();
        assert!(!mounted.is_start());
        assert_eq!(length(&mounted, 1), REFERENCES);
        assert_eq!(depth(&start), MOUNTS);
        assert_eq!(depth(&start.enter(id(1)).unwrap()), MOUNTS);
        assert_eq!(reported(&start), [Limit::References, Limit::Mounts]);
    }

    #[test]
    fn a_list_of_different_instances_is_complete_and_keeps_none() {
        const ROWS: usize = 5000;
        let labels = LabelDictionary::new();
        let start = ReadPath::new(id(0));
        // Behind each row are a second and a third instance.
        let next = |n: usize| (n <= 2 * ROWS).then_some(n + ROWS).into_iter().collect();
        for row in 1..=ROWS {
            let below = show(&start, row, &labels, &next).unwrap();
            assert_eq!(below, [id(row + ROWS), id(row + 2 * ROWS)].into());
        }
        assert_eq!(total(&start), 3 * ROWS);
        assert!(start.read.kept.borrow().is_empty());
        assert_eq!(reported(&start), []);
    }

    #[test]
    fn a_list_that_repeats_a_few_instances_composes_each_of_them_twice() {
        const PEOPLE: usize = 20;
        let labels = LabelDictionary::new();
        let start = ReadPath::new(id(0));
        let person = |n: usize| match n {
            100.. => (0..3).map(|k| 1 + (7 * n + k) % PEOPLE).collect(),
            _ => vec![],
        };
        for card in 100..2100 {
            assert_eq!(show(&start, card, &labels, &person).unwrap().len(), 3);
        }
        assert_eq!(total(&start), 2000 + 2 * PEOPLE);
        assert_eq!(reported(&start), []);
    }

    /// Layers that each refer to all of the next one have far more paths than
    /// instances.
    #[test]
    fn a_read_of_many_layers_composes_each_instance_twice() {
        let labels = LabelDictionary::new();
        let start = ReadPath::new(id(0));
        let next = |n: usize| match n / 10 {
            1..12 => (0..3).map(|k| 10 * (n / 10 + 1) + k).collect(),
            _ => vec![],
        };
        for n in 0..3 {
            let below = show(&start, 10 + n, &labels, &next).unwrap();
            assert_eq!(below.len(), 3 * 11);
        }
        assert_eq!(total(&start), 3 + 2 * 3 * 11);
        assert_eq!(reported(&start), []);
    }

    #[test]
    fn kept_values_are_complete() {
        let labels = LabelDictionary::new();
        let start = ReadPath::new(id(0));
        // 1 leads back to the start, 2 does not.
        let next = |n: usize| if n == 1 { vec![0, 2] } else { vec![] };
        for _ in 0..3 {
            show(&start, 1, &labels, &next).unwrap();
            assert!(start.kept(id(1), &labels).is_none());
        }
        assert!(start.kept(id(2), &labels).is_some());
        assert_eq!(start.read.composed.borrow()[&id(1)], 3);
        assert_eq!(start.read.composed.borrow()[&id(2)], 2);
    }

    #[test]
    fn kept_values_belong_to_paths_that_none_of_their_instances_is_on() {
        let labels = LabelDictionary::new();
        let start = ReadPath::new(id(0));
        let next = |n: usize| if n < 3 { vec![n + 1] } else { vec![] };
        for _ in 0..2 {
            show(&start, 1, &labels, &next).unwrap();
        }
        assert!(start.enter(id(9)).unwrap().kept(id(1), &labels).is_some());
        for above in 1..=3 {
            let above = start.enter(id(above)).unwrap();
            assert!(above.kept(id(1), &labels).is_none());
            // Both the instance itself and a page further above count.
            assert!(above.enter(id(9)).unwrap().kept(id(1), &labels).is_none());
        }
    }

    #[test]
    fn kept_values_belong_to_one_label_dictionary() {
        let labels = LabelDictionary::new();
        let start = ReadPath::new(id(0));
        for _ in 0..2 {
            show(&start, 1, &labels, &|_| vec![]).unwrap();
        }
        let other = LabelDictionary::new();
        assert!(start.kept(id(1), &other).is_none());
        // The values of a second dictionary replace those of the first.
        show(&start, 1, &other, &|_| vec![]).unwrap();
        assert!(start.kept(id(1), &other).is_some());
        assert!(start.kept(id(1), &labels).is_none());
        assert_eq!(start.read.cost.get(), Shown::OWN_COST);
    }

    #[test]
    fn kept_values_do_not_make_a_path_longer_than_its_limit() {
        let labels = LabelDictionary::new();
        let start = ReadPath::new(id(0));
        let next = |n: usize| if n < 8 { vec![n + 1] } else { vec![] };
        for _ in 0..2 {
            show(&start, 1, &labels, &next).unwrap();
        }
        fn at(path: &ReadPath<'_>, n: usize, check: &dyn Fn(&ReadPath<'_>)) {
            match n {
                0 => check(path),
                _ => at(&path.enter(id(100 + n)).unwrap(), n - 1, check),
            }
        }
        // The kept path has 8 references.
        at(&start, REFERENCES - 8, &|path| {
            assert!(path.kept(id(1), &labels).is_some());
            // The longest path through an instance includes the kept ones.
            assert_eq!(path.longest.get(), REFERENCES);
        });
        at(&start, REFERENCES - 7, &|path| {
            assert!(path.kept(id(1), &labels).is_none());
        });
    }

    #[test]
    fn a_read_keeps_a_limited_number_of_rows() {
        let labels = LabelDictionary::new();
        let start = ReadPath::new(id(0));
        let count = KEPT / Shown::OWN_COST;
        for n in 1..=count + 10 {
            for _ in 0..2 {
                show(&start, n, &labels, &|_| vec![]).unwrap();
            }
        }
        assert_eq!(start.read.kept.borrow().len(), count);
    }

    #[test]
    fn a_read_without_a_cycle_has_a_limit_too() {
        let start = ReadPath::new(id(0));
        // A wish has a dictionary of its own, so its values are not kept.
        let wished = (1..=2 * REPEATED)
            .map(|page| start.enter(id(page)).unwrap())
            .take_while(|page| page.enter(id(100_000)).is_some())
            .count();
        assert_eq!(wished, REPEATED + 2);
        let last = start.enter(id(100_001)).unwrap();
        assert!(last.enter(id(100_000)).is_none());
        assert!(last.enter(id(100_002)).is_some());
        assert_eq!(reported(&start), [Limit::Repeated]);
    }

    /// Each of the pages shows all others, inside a list or mounted in it.
    #[test]
    fn a_group_that_shows_all_its_members_is_bounded() {
        const PAGES: usize = 25;
        let labels = LabelDictionary::new();
        let others = |n: usize| (1..=PAGES).filter(|other| *other != n).collect::<Vec<_>>();
        for mounted in [false, true] {
            let start = ReadPath::new(id(0));
            let list = start.mount().unwrap().mount().unwrap();
            for page in 1..=PAGES {
                let shown = list.enter(id(page)).unwrap();
                let shown = if mounted { shown.alone() } else { shown };
                for near in others(page) {
                    assert!(show(&shown, near, &labels, &others).is_some());
                }
            }
            let composed = total(&start);
            assert!(composed <= 3 * PAGES + REPEATED_IN_GROUP[0], "{composed}");
            assert!(reported(&start).contains(&Limit::Repeated));
        }
    }
}
