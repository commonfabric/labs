//! Lists every difference between two plans of one lineage, by kind.
//!
//! `verify_upgrade` decides whether a space can install a plan and stops at
//! the first refusal. This comparison shows what a change of the compiler does
//! to a plan whose source stayed the same. It refuses nothing itself. A host uses
//! `loosened` where a source or an owner forbids such a change to loosen anything.
//!
//! A compiler is free to number types, constants, functions, parameters, holes,
//! query nodes and the columns of a projection differently, so what refers to
//! them is compared without the number. Everything else has a permanent number
//! from the lock. Structures are taken apart field by field, so that a new
//! field of the plan does not compile until this comparison handles it.

use std::cmp::Ordering;

use super::*;

/// Every kind of difference. A report names kinds only from this list.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Kind {
    /// More readers, or a confidentiality requirement that is gone.
    ConfidentialityRelaxed,

    /// Less evidence is required of a value, a writer or a caller.
    IntegrityRelaxed,

    ConfidentialityTightened,
    IntegrityTightened,

    /// Who may write a field, what a handler, an event of the page or an
    /// embedded pattern can write, or which handler a rule runs and as whom.
    Writers,

    /// Someone can no longer write a field, and nobody else can write more.
    WritersRemoved,

    /// What the plan can send: requests, events, rules and page sinks.
    Sends,

    /// The type, scope, default or index of a stored relation or field.
    Stored,

    /// A verb, an exported view or query, an input, or a minimum interface.
    Interface,

    /// What a query or a handler reads. Labels computed at run time follow it.
    Reads,

    /// A permanent number that no declaration uses any more.
    IdentifierRetired,

    /// A permanent number that the earlier lock does not hold.
    IdentifierAdded,

    /// Only one side has a plan, so nothing was compared with it.
    Unpaired,

    /// The bytes differ in a part whose content was not compared: what a
    /// function computes, and which value a page shows, sends or passes on. It
    /// can be a difference in numbering only.
    Code,
}

impl Kind {
    /// The name of the kind in a report.
    pub fn name(self) -> &'static str {
        match self {
            Self::ConfidentialityRelaxed => "confidentiality relaxed",
            Self::IntegrityRelaxed => "integrity relaxed",
            Self::ConfidentialityTightened => "confidentiality tightened",
            Self::IntegrityTightened => "integrity tightened",
            Self::Writers => "writers",
            Self::WritersRemoved => "writers removed",
            Self::Sends => "sends",
            Self::Stored => "stored data",
            Self::Interface => "interface",
            Self::Reads => "reads",
            Self::IdentifierRetired => "identifier retired",
            Self::IdentifierAdded => "identifier added",
            Self::Unpaired => "only on one side",
            Self::Code => "code",
        }
    }

    /// Whether a reviewer has to look at it first. A label that became looser
    /// by accident, or a field with other writers, is a security fault, and
    /// stored data under a retired number is lost to the pattern.
    pub fn urgent(self) -> bool {
        matches!(
            self,
            Self::ConfidentialityRelaxed
                | Self::IntegrityRelaxed
                | Self::Writers
                | Self::WritersRemoved
                | Self::IdentifierRetired
                | Self::Unpaired
        )
    }

    /// Whether it can make a plan less strict, as LIFE-91 means it. A change of
    /// writers counts unless it only removes some.
    pub fn loosens(self) -> bool {
        matches!(
            self,
            Self::ConfidentialityRelaxed | Self::IntegrityRelaxed | Self::Writers | Self::Unpaired
        )
    }
}

/// One difference. `part` is a fixed phrase, and `at` is a number of the lock,
/// which `LockSnapshot::describe` resolves. A report about private source
/// leaves `at` out.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct Difference {
    pub kind: Kind,
    pub part: &'static str,
    pub at: Option<u32>,
}

impl LockSnapshot<'_> {
    /// Returns the scope of a number and its name, which a retired number lacks.
    pub fn describe(&self, id: u32) -> Option<(LockScope, Option<&str>)> {
        self.entries.get(&id).copied()
    }
}

/// Lists the numbers that one lock uses and the other does not.
pub fn identifiers(old: &LockSnapshot<'_>, new: &LockSnapshot<'_>) -> BTreeSet<Difference> {
    let active = |lock: &LockSnapshot<'_>| -> BTreeSet<u32> {
        let entries = lock.entries.iter();
        entries
            .filter_map(|(&id, (_, name))| name.map(|_| id))
            .collect()
    };
    let (before, after) = (active(old), active(new));
    let list = |kind, ids: &BTreeSet<u32>, others: &BTreeSet<u32>| {
        let ids = ids.difference(others).copied();
        ids.map(|id| Difference {
            kind,
            part: "number",
            at: Some(id),
        })
        .collect::<Vec<_>>()
    };
    list(Kind::IdentifierRetired, &before, &after)
        .into_iter()
        .chain(list(Kind::IdentifierAdded, &after, &before))
        .collect()
}

/// Lists what differs between two plans compiled from one bundle. The build
/// that compiled a plan has to have verified it. This build may refuse it.
pub fn differences(old: &ExecutablePlan, new: &ExecutablePlan) -> BTreeSet<Difference> {
    // A plan names its sub-plans by hash. A child is compared on its own, and
    // its new hash is no difference of the plan that uses it.
    let mut old = old.clone();
    for (id, sub) in &mut old.sub_plans {
        if let SubPlanTarget::Plan { hash } = &mut sub.target
            && let Some(SubPlanTarget::Plan { hash: next }) =
                new.sub_plans.get(id).map(|sub| &sub.target)
        {
            *hash = *next;
        }
    }
    if old == *new {
        return BTreeSet::new();
    }
    let mut pair = Pair {
        old: &old,
        new,
        found: BTreeSet::new(),
    };
    pair.stored();
    pair.inputs();
    pair.handlers();
    pair.requests();
    pair.queries();
    pair.interface();
    pair.page();

    // What the comparison above does not look into is listed beside the rest.
    let ExecutablePlan {
        header,
        constants,
        functions,
        policies,
        queries,
        templates,
        labels,
        interface,
        types: _,
        relations: _,
        inputs: _,
        views: _,
        handlers: _,
        rules: _,
        effects: _,
        sub_plans: _,
    } = &old;
    let same_functions = *functions == new.functions && *constants == new.constants;
    for (part, same) in [
        ("header", *header == new.header),
        ("functions", same_functions),
        ("interface", *interface == new.interface),
        ("labels", *labels == new.labels),
        ("policies", *policies == new.policies),
        ("queries", *queries == new.queries),
        ("page", *templates == new.templates),
    ] {
        if !same {
            pair.note(Kind::Code, part, None);
        }
    }
    if pair.found.is_empty() {
        pair.note(Kind::Code, "plan", None);
    }
    pair.found
}

/// A plan with the plans that it links, directly or through another one.
#[derive(Clone, Copy)]
pub struct Linked<'p> {
    pub root: &'p ExecutablePlan,
    pub plans: &'p BTreeMap<PlanHash, ExecutablePlan>,
}

/// Lists what `new` can loosen although `old` forbids it (LIFE-91). `stated` says
/// that an owner forbids it for the whole pattern. A plan that states it in its
/// source forbids it for itself and for each plan that it links.
///
/// Each difference comes with the hash of the earlier plan that it is in, or
/// without one for the root. So the results for two later plans can be compared.
pub fn loosened(
    old: Linked<'_>,
    new: Linked<'_>,
    stated: bool,
) -> BTreeSet<(Option<PlanHash>, Difference)> {
    let mut found = BTreeSet::new();
    let mut seen = BTreeSet::new();
    let mut pending = vec![(None, old.root, new.root, stated)];
    while let Some((plan, before, after, stated)) = pending.pop() {
        let stated = stated || before.interface.never_relax;
        if stated {
            let all = differences(before, after).into_iter();
            found.extend(all.filter(|d| d.kind.loosens()).map(|d| (plan, d)));
        }
        for (id, (used, later)) in zip(&before.sub_plans, &after.sub_plans) {
            // What a new use can write is a difference of the plan that has it.
            let Some(used) = used else { continue };
            // The hash of a plan covers the plans that it links.
            if later.is_some_and(|later| later.target == used.target) {
                continue;
            }
            let child = match &used.target {
                SubPlanTarget::Plan { hash } => old.plans.get_key_value(hash),
                SubPlanTarget::Reference { .. } => None,
            };
            let after: Vec<_> = match later.map(|later| &later.target) {
                Some(SubPlanTarget::Plan { hash }) => {
                    new.plans.get_key_value(hash).into_iter().collect()
                }
                Some(SubPlanTarget::Reference { .. }) => vec![],
                // The source can use the same pattern in another place.
                None => {
                    let same = |plan| child.is_some_and(|(_, child)| same_pattern(child, plan));
                    new.plans.iter().filter(|(_, plan)| same(plan)).collect()
                }
            };
            match child {
                Some((&x, before)) if !after.is_empty() => {
                    for (&y, after) in after {
                        if x != y && seen.insert((x, y, stated)) {
                            pending.push((Some(x), before, after, stated));
                        }
                    }
                }
                _ if stated && later.is_some() => {
                    found.insert((plan, unpaired(Some(id.0))));
                }
                _ => {}
            }
        }
    }
    found
}

/// Whether two plans were compiled from one declaration. The lock numbers what a
/// pattern exports by the pattern's name, and not by where it is used.
fn same_pattern(one: &ExecutablePlan, other: &ExecutablePlan) -> bool {
    let verbs = &other.interface.verbs;
    one.views.keys().any(|id| other.views.contains_key(id))
        || one.interface.verbs.keys().any(|id| verbs.contains_key(id))
}

/// A linked plan without a counterpart in the other compile.
pub fn unpaired(at: Option<u32>) -> Difference {
    Difference {
        kind: Kind::Unpaired,
        part: "linked plan",
        at,
    }
}

struct Pair<'a> {
    old: &'a ExecutablePlan,
    new: &'a ExecutablePlan,
    found: BTreeSet<Difference>,
}

/// Pairs the entries of two tables by key, with `None` for a missing one.
fn zip<'a, K: Clone + Ord + 'a, V: 'a>(
    old: impl IntoIterator<Item = (&'a K, &'a V)>,
    new: impl IntoIterator<Item = (&'a K, &'a V)>,
) -> BTreeMap<K, (Option<&'a V>, Option<&'a V>)> {
    let mut all: BTreeMap<K, (Option<&'a V>, Option<&'a V>)> = BTreeMap::new();
    for (key, value) in old {
        all.entry(key.clone()).or_default().0 = Some(value);
    }
    for (key, value) in new {
        all.entry(key.clone()).or_default().1 = Some(value);
    }
    all
}

type Seen = BTreeSet<(TypeId, TypeId)>;
type Checks = BTreeMap<Option<PolicyId>, usize>;

impl<'a> Pair<'a> {
    fn note(&mut self, kind: Kind, part: &'static str, at: Option<u32>) {
        self.found.insert(Difference { kind, part, at });
    }

    fn same<T: PartialEq>(&mut self, kind: Kind, part: &'static str, at: u32, old: T, new: T) {
        if old != new {
            self.note(kind, part, Some(at));
        }
    }

    // Returns the entries that both tables hold, and notes each other one.
    fn both<'b, K: Clone + Ord + 'b, V: 'b>(
        &mut self,
        kind: Kind,
        part: &'static str,
        at: impl Fn(&K) -> u32,
        old: impl IntoIterator<Item = (&'b K, &'b V)>,
        new: impl IntoIterator<Item = (&'b K, &'b V)>,
    ) -> Vec<(u32, &'b V, &'b V)> {
        let mut found = Vec::new();
        for (key, pair) in zip(old, new) {
            match pair {
                (Some(old), Some(new)) => found.push((at(&key), old, new)),
                _ => self.note(kind, part, Some(at(&key))),
            }
        }
        found
    }

    // Notes each entry that differs or that only one table holds.
    fn each<'b, K: Clone + Ord + 'b, V: PartialEq + 'b>(
        &mut self,
        kind: Kind,
        part: &'static str,
        at: impl Fn(&K) -> u32,
        old: impl IntoIterator<Item = (&'b K, &'b V)>,
        new: impl IntoIterator<Item = (&'b K, &'b V)>,
    ) {
        for (key, (old, new)) in zip(old, new) {
            self.same(kind, part, at(&key), old, new);
        }
    }

    // Compares both axes in both directions. Two sets that do not contain each
    // other are relaxed and tightened at once.
    fn policy(
        &mut self,
        part: &'static str,
        at: u32,
        old: Option<&PolicyDef>,
        new: Option<&PolicyDef>,
    ) {
        let a = old.map(|p| &p.confidentiality);
        let b = new.map(|p| &p.confidentiality);
        for (kind, holds) in [
            (Kind::ConfidentialityRelaxed, restricts(a, b)),
            (Kind::ConfidentialityTightened, restricts(b, a)),
        ] {
            if !holds {
                self.note(kind, part, Some(at));
            }
        }
        self.integrity(part, at, old, new);
    }

    fn integrity(
        &mut self,
        part: &'static str,
        at: u32,
        old: Option<&PolicyDef>,
        new: Option<&PolicyDef>,
    ) {
        for (kind, holds) in [
            (Kind::IntegrityRelaxed, requires(new, old)),
            (Kind::IntegrityTightened, requires(old, new)),
        ] {
            if !holds {
                self.note(kind, part, Some(at));
            }
        }
        let [before, after] = [old, new].map(|p| p.and_then(|p| p.authorized_writers.as_ref()));
        if before != after {
            let narrower = requires_writers(new, before);
            self.writers(part, at, narrower);
        }
    }

    fn writers(&mut self, part: &'static str, at: u32, narrower: bool) {
        let kind = if narrower {
            Kind::WritersRemoved
        } else {
            Kind::Writers
        };
        self.note(kind, part, Some(at));
    }

    // Notes each entry that differs. An entry that is gone writes nothing more,
    // and `within` says whether a new one writes only what the old one does.
    fn writing<K: Clone + Ord, V: PartialEq>(
        &mut self,
        part: &'static str,
        at: impl Fn(&K) -> u32,
        old: &BTreeMap<K, V>,
        new: &BTreeMap<K, V>,
        within: impl Fn(&V, &V) -> bool,
    ) {
        for (key, (old, new)) in zip(old, new) {
            if old != new {
                let narrower = new.is_none_or(|new| old.is_some_and(|old| within(new, old)));
                self.writers(part, at(&key), narrower);
            }
        }
    }

    fn policies(
        &mut self,
        part: &'static str,
        at: u32,
        old: Option<PolicyId>,
        new: Option<PolicyId>,
    ) {
        let (a, b) = (policy(self.old, old), policy(self.new, new));
        self.policy(part, at, a, b);
    }

    // The floor of a relation holds for each field too. So where a restriction only
    // moved between the two, the readers of the field stay the same.
    fn field_floor(
        &mut self,
        at: u32,
        old: (&RelationPolicies, &FieldDef),
        new: (&RelationPolicies, &FieldDef),
    ) {
        let readers = |plan: &'a ExecutablePlan,
                       (relation, def): (&RelationPolicies, &FieldDef)| {
            let field = def.floor;
            let own = policy(plan, field).map(|p| &p.confidentiality);
            let floors = [policy(plan, relation.declared_floor), policy(plan, field)];
            let floors = floors.into_iter().flatten();
            let clauses = floors.flat_map(|p| p.confidentiality.clauses.iter().cloned());
            let clauses = clauses.collect();
            (own, Confidentiality { clauses })
        };
        let ((a, x), (b, y)) = (readers(self.old, old), readers(self.new, new));
        for (kind, holds) in [
            (
                Kind::ConfidentialityRelaxed,
                restricts(a, b) || restricts(Some(&x), Some(&y)),
            ),
            (
                Kind::ConfidentialityTightened,
                restricts(b, a) || restricts(Some(&y), Some(&x)),
            ),
        ] {
            if !holds {
                self.note(kind, "floor", Some(at));
            }
        }
        // Type requirements and ceilings have their own comparisons. When
        // neither overrides the floors, a field can inherit the relation's.
        let inherited = [old, new].iter().all(|(relation, field)| {
            field.ty.requires_integrity.is_none()
                && field.write_ceiling.is_none()
                && relation.write_ceiling.is_none()
        });
        let floor = |(relation, field): (&RelationPolicies, &FieldDef)| {
            if inherited {
                field.write_policy(relation)
            } else {
                field.floor
            }
        };
        let a = policy(self.old, floor(old));
        let b = policy(self.new, floor(new));
        self.integrity("floor", at, a, b);
    }

    // What a ceiling bounds has to flow to it, so a higher one lets more pass.
    fn ceiling(
        &mut self,
        part: &'static str,
        at: u32,
        old: &Confidentiality,
        new: &Confidentiality,
    ) {
        if !restricts(Some(new), Some(old)) {
            self.note(Kind::ConfidentialityRelaxed, part, Some(at));
        }
        if !restricts(Some(old), Some(new)) {
            self.note(Kind::ConfidentialityTightened, part, Some(at));
        }
    }

    // Compares what a write has to satisfy, once either plan states a ceiling.
    // Without one it follows from the floors, which are compared themselves.
    fn write_ceiling(
        &mut self,
        at: u32,
        old: (&RelationPolicies, Option<&FieldDef>),
        new: (&RelationPolicies, Option<&FieldDef>),
    ) {
        let stated = |(relation, field): (&RelationPolicies, Option<&FieldDef>)| {
            relation.write_ceiling.is_some() || field.is_some_and(|f| f.write_ceiling.is_some())
        };
        if !stated(old) && !stated(new) {
            return;
        }
        let rule = |plan: &'a ExecutablePlan, at: (&RelationPolicies, Option<&FieldDef>)| {
            let (relation, field) = at;
            let id = field.map_or(relation.write_ceiling, |f| f.write_policy(relation));
            let stated = stated(at);
            let mut bound = Confidentiality {
                clauses: Default::default(),
            };
            let floors = match field {
                _ if stated => [id, None],
                Some(field) => [relation.declared_floor, field.floor],
                // Without a ceiling a new row is bounded by the floor of the
                // relation only where its existence has the same label.
                None if relation.existence == relation.declared_floor => [relation.existence, None],
                None => [None, None],
            };
            for floor in floors.into_iter().filter_map(|id| policy(plan, id)) {
                bound
                    .clauses
                    .extend(floor.confidentiality.clauses.iter().cloned());
            }
            (bound, policy(plan, id))
        };
        let ((a, x), (b, y)) = (rule(self.old, old), rule(self.new, new));
        self.ceiling("write ceiling", at, &a, &b);
        self.integrity("write ceiling", at, x, y);
    }

    // A narrower scope has fewer readers. An input that names no scope reads
    // what its parent hands over.
    fn scope(&mut self, kind: Kind, at: u32, old: Option<Scope>, new: Option<Scope>) {
        let readers = |scope| match scope {
            Some(Scope::PerSession) => 0,
            Some(Scope::PerUser) => 1,
            Some(Scope::PerSpace) | None => 2,
        };
        self.same(kind, "scope", at, old, new);
        let kind = match readers(new).cmp(&readers(old)) {
            Ordering::Greater => Kind::ConfidentialityRelaxed,
            Ordering::Less => Kind::ConfidentialityTightened,
            Ordering::Equal => return,
        };
        self.note(kind, "scope", Some(at));
    }

    // Compares how often values are checked against each policy. `None` stands
    // for a check that refuses the value.
    fn required(&mut self, part: &'static str, at: u32, old: &Checks, new: &Checks) {
        for (id, (old, new)) in zip(old, new) {
            if old > new {
                self.note(Kind::IntegrityRelaxed, part, Some(at));
            }
            if new > old {
                self.note(Kind::IntegrityTightened, part, Some(at));
            }
            if old.is_some() && new.is_some() {
                self.policies(part, at, id, id);
            }
        }
    }

    // A read that leaves out the rows withheld from its reader succeeds where a
    // strict one is refused.
    fn skipped(&mut self, at: u32, old: bool, new: bool) {
        let kind = match (old, new) {
            (false, true) => Kind::ConfidentialityRelaxed,
            (true, false) => Kind::ConfidentialityTightened,
            _ => return,
        };
        self.note(kind, "skipped rows", Some(at));
    }

    // A handler that a set holds is checked more strictly, or less.
    fn members<K: Copy + Ord>(
        &mut self,
        part: &'static str,
        old: &PlanKeys<K>,
        new: &PlanKeys<K>,
        number: impl Fn(K) -> u32,
        [added, removed]: [Kind; 2],
    ) {
        for &id in new.iter().filter(|id| !old.contains(id)) {
            self.note(added, part, Some(number(id)));
        }
        for &id in old.iter().filter(|id| !new.contains(id)) {
            self.note(removed, part, Some(number(id)));
        }
    }

    /// Compares the shapes of two types and notes integrity requirements in them.
    fn same_type(&mut self, part: &'static str, at: u32, old: TypeId, new: TypeId) -> bool {
        self.shape(part, at, old, new, &mut Seen::new())
    }

    // A pair that is already being compared is assumed equal. Any difference
    // inside it is found where the comparison first reached it.
    fn shape(
        &mut self,
        part: &'static str,
        at: u32,
        old: TypeId,
        new: TypeId,
        seen: &mut Seen,
    ) -> bool {
        use TypeDef::*;
        if !seen.insert((old, new)) {
            return true;
        }
        let (Some(a), Some(b)) = (
            self.old.types.get(old.0 as usize),
            self.new.types.get(new.0 as usize),
        ) else {
            return false;
        };
        let mut all = |pairs: &mut dyn Iterator<Item = (TypeId, TypeId)>| {
            // Every pair is visited, so that no requirement is passed over.
            pairs.fold(true, |same, (x, y)| {
                self.shape(part, at, x, y, seen) && same
            })
        };
        match (a, b) {
            (Record { fields: x }, Record { fields: y }) => {
                // Stored records and code find a field by its slot. Another
                // name at a slot is a difference, whatever its type is.
                let names = self.old.interface.record_names.get(&old);
                let others = self.new.interface.record_names.get(&new);
                let named = names.zip(others).is_none_or(|(x, y)| x == y);
                self.fields(part, at, x, y, seen) && named
            }
            (Row { fields: x }, Row { fields: y }) => self.fields(part, at, x, y, seen),
            (Union { cases: x }, Union { cases: y }) => {
                let mut both = zip(x, y)
                    .into_values()
                    .filter_map(|(x, y)| Some((*x?, *y?)));
                all(&mut both) && x.keys().eq(y.keys())
            }
            (Array { element: x }, Array { element: y })
            | (Set { element: x }, Set { element: y })
            | (Optional { value: x }, Optional { value: y })
            | (Available { value: x }, Available { value: y }) => {
                all(&mut std::iter::once((*x, *y)))
            }
            (Map { key: k, value: x }, Map { key: l, value: y }) => {
                all(&mut [(*k, *l), (*x, *y)].into_iter())
            }
            (
                Signature {
                    parameters: p,
                    result: x,
                },
                Signature {
                    parameters: q,
                    result: y,
                },
            ) => {
                let both = p.iter().copied().zip(q.iter().copied());
                all(&mut both.chain([(*x, *y)])) && p.len() == q.len()
            }
            (Reference { kind: x }, Reference { kind: y }) => {
                let (x, inner) = reference(x);
                let (y, other) = reference(y);
                all(&mut inner.zip(other).into_iter()) && x == y
            }
            _ => a == b,
        }
    }

    fn fields<K: Clone + Ord>(
        &mut self,
        part: &'static str,
        at: u32,
        old: &PlanTable<K, FieldType>,
        new: &PlanTable<K, FieldType>,
        seen: &mut Seen,
    ) -> bool {
        // Here too, also where one side has another field.
        zip(old, new)
            .into_values()
            .fold(true, |same, pair| match pair {
                (Some(x), Some(y)) => self.field(part, at, x, y, seen) && same,
                _ => false,
            })
    }

    fn field(
        &mut self,
        part: &'static str,
        at: u32,
        old: &FieldType,
        new: &FieldType,
        seen: &mut Seen,
    ) -> bool {
        self.policies(part, at, old.requires_integrity, new.requires_integrity);
        self.shape(part, at, old.ty, new.ty, seen) && old.optional == new.optional
    }

    fn typed(&mut self, kind: Kind, part: &'static str, at: u32, old: &FieldType, new: &FieldType) {
        if !self.field(part, at, old, new, &mut Seen::new()) {
            self.note(kind, part, Some(at));
        }
    }

    fn types(&mut self, kind: Kind, part: &'static str, at: u32, old: TypeId, new: TypeId) {
        if !self.same_type(part, at, old, new) {
            self.note(kind, part, Some(at));
        }
    }

    fn constant(&mut self, part: &'static str, at: u32, old: ConstantId, new: ConstantId) -> bool {
        let (a, b) = (
            self.old.constants.get(old.0 as usize),
            self.new.constants.get(new.0 as usize),
        );
        match (a, b) {
            (
                Some(Constant::Value { ty: x, value: v }),
                Some(Constant::Value { ty: y, value: w }),
            ) => v == w && self.same_type(part, at, *x, *y),
            _ => a == b,
        }
    }

    fn default(&mut self, kind: Kind, at: u32, old: Option<ConstantId>, new: Option<ConstantId>) {
        let same = match (old, new) {
            (Some(a), Some(b)) => self.constant("default", at, a, b),
            _ => old == new,
        };
        if !same {
            self.note(kind, "default", Some(at));
        }
    }

    fn stored(&mut self) {
        let (old, new) = (&self.old.relations, &self.new.relations);
        for (at, a, b) in self.both(Kind::Stored, "relation", |id| id.0, old, new) {
            let RelationDef {
                row_type: _, // The types of the fields.
                kind,
                scope,
                fields,
                owner_column,
                policies: p,
                allow_skip,
                indexes,
                source,
            } = a;
            // Only the person that the owner column names can change a statement.
            if *kind != b.kind {
                self.writers("statement", at, *kind == RowKind::Record);
            }
            if *owner_column != b.owner_column {
                self.writers("owner", at, owner_column.is_none());
            }
            self.scope(Kind::Stored, at, Some(*scope), Some(b.scope));
            self.same(Kind::Stored, "source", at, source, &b.source);
            let RelationPolicies {
                existence,
                declared_floor,
                write_ceiling: _, // Compared as what it and the floors allow.
                authorship,
                represented_principal,
                authorized_writers,
            } = *p;
            let q = &b.policies;
            for (part, x, y) in [
                ("existence", existence, q.existence),
                ("floor", declared_floor, q.declared_floor),
                ("authorship", authorship, q.authorship),
                (
                    "represented principal",
                    represented_principal,
                    q.represented_principal,
                ),
                (
                    "authorized writers",
                    authorized_writers,
                    q.authorized_writers,
                ),
            ] {
                self.policies(part, at, x, y);
            }
            self.write_ceiling(at, (p, None), (q, None));
            self.skipped(at, *allow_skip, b.allow_skip);
            // The marker of a request numbers its fields within the relation.
            let fixed = fixed_response(self.old, RelationId(at));
            let number = |id: &FieldId| if fixed { at } else { id.0 };
            for (at, x, y) in self.both(Kind::Stored, "field", number, fields, &b.fields) {
                let FieldDef {
                    ty,
                    nested_path,
                    storage,
                    default,
                    floor: _,
                    write_ceiling: _,
                } = x;
                self.typed(Kind::Stored, "field type", at, ty, &y.ty);
                self.same(Kind::Stored, "nested path", at, nested_path, &y.nested_path);
                self.same(Kind::Stored, "storage", at, storage, &y.storage);
                self.default(Kind::Stored, at, *default, y.default);
                self.field_floor(at, (p, x), (q, y));
                self.write_ceiling(at, (p, Some(x)), (q, Some(y)));
            }
            // An ordered index is numbered by position too.
            let described = |indexes: &PlanTable<SearchIndexId, IndexDef>| -> BTreeSet<String> {
                let indexes = indexes.values();
                indexes.map(|def| format!("{:?}", index(def))).collect()
            };
            let (x, y) = (described(indexes), described(&b.indexes));
            self.same(Kind::Stored, "index", at, x, y);
        }
        let (a, b) = (&self.old.interface, &self.new.interface);
        let scope = |plan: &ExecutablePlan, used: &FieldUse| {
            let stated = plan.interface.field_scopes.get(used).copied();
            stated.or_else(|| Some(plan.relations.get(&used.relation)?.scope))
        };
        for used in zip(a.field_scopes.iter(), b.field_scopes.iter()).keys() {
            if let (Some(x), Some(y)) = (scope(self.old, used), scope(self.new, used)) {
                self.scope(Kind::Stored, used.field.0, Some(x), Some(y));
            }
        }
        let (x, y) = (a.collection_defaults.iter(), b.collection_defaults.iter());
        self.each(Kind::Stored, "first rows", |id| id.0, x, y);
    }

    fn inputs(&mut self) {
        let (old, new) = (&self.old.inputs, &self.new.inputs);
        for (at, a, b) in self.both(Kind::Interface, "input", |id| id.0, old, new) {
            let InputDef {
                ty,
                kind,
                default,
                requires_integrity,
                wish,
                scope,
            } = a;
            self.types(Kind::Interface, "input", at, *ty, b.ty);
            // Whatever writes through the input then writes another field.
            let field = |plan: &ExecutablePlan, ty: TypeId| match plan.types.get(ty.0 as usize) {
                Some(TypeDef::Reference {
                    kind: RefKind::Writable { field, .. },
                }) => Some(*field),
                _ => None,
            };
            let (x, y) = (field(self.old, *ty), field(self.new, b.ty));
            if x != y {
                self.writers("input", at, y.is_none());
            }
            let same = match (kind, &b.kind) {
                (InputKind::Query { parameters: x }, InputKind::Query { parameters: y }) => {
                    self.parameters(at, x, y)
                }
                (x, y) => x == y,
            };
            if !same || *wish != b.wish {
                self.note(Kind::Interface, "input", Some(at));
            }
            self.scope(Kind::Interface, at, *scope, b.scope);
            self.default(Kind::Interface, at, *default, b.default);
            self.policies("input", at, *requires_integrity, b.requires_integrity);
        }
    }

    // What a query captures has no order. What a caller passes has one.
    fn parameters(&mut self, at: u32, old: &[Parameter], new: &[Parameter]) -> bool {
        let passed = |all: &[Parameter]| -> Vec<TypeId> {
            let all = all.iter().filter(|p| p.source == ParameterSource::Caller);
            all.map(|p| p.ty).collect()
        };
        let captured = |all: &[Parameter]| -> BTreeSet<String> {
            all.iter().map(|p| format!("{:?}", p.source)).collect()
        };
        let (x, y) = (passed(old), passed(new));
        let both = x.iter().zip(&y);
        let same = both.fold(true, |same, (&x, &y)| {
            self.same_type("parameter", at, x, y) && same
        });
        same && x.len() == y.len() && captured(old) == captured(new)
    }

    fn handlers(&mut self) {
        let (old, new) = (&self.old.handlers, &self.new.handlers);
        for (id, (x, y)) in zip(old, new) {
            let [x, y] = [x, y].map(|handler| handler.map(written).unwrap_or_default());
            if x != y {
                self.writers("handler", id.0, writes_within(&y, &x));
            }
        }
        for (at, a, b) in self.both(Kind::Interface, "handler", |id| id.0, old, new) {
            let HandlerDef {
                function,
                argument_row_type,
                result,
                state,
                exported_verb,
                bound,
                effects: _, // Compared by the inputs of the parameters.
            } = a;
            let (x, y) = (*argument_row_type, b.argument_row_type);
            self.types(Kind::Interface, "event", at, x, y);
            self.types(Kind::Interface, "result", at, *result, b.result);
            self.same(Kind::Interface, "verb", at, exported_verb, &b.exported_verb);
            self.same(Kind::Interface, "bound to the page", at, *bound, b.bound);
            for (old, new) in [
                (exported_verb.is_some(), b.exported_verb.is_some()),
                (*bound, b.bound),
            ] {
                match (old, new) {
                    (false, true) => self.note(Kind::IntegrityRelaxed, "callers", Some(at)),
                    (true, false) => self.note(Kind::IntegrityTightened, "callers", Some(at)),
                    _ => {}
                }
            }
            let checked = checks(self.new, vec![b.function]);
            self.required(
                "checked value",
                at,
                &checks(self.old, vec![*function]),
                &checked,
            );
            let inputs = |state: &PlanTable<ParameterId, InputId>| -> BTreeSet<InputId> {
                state.values().copied().collect()
            };
            let (p, q) = (inputs(state), inputs(&b.state));
            let (x, y) = (effects(a), effects(b));
            if p != q || x.reads != y.reads || x.context != y.context {
                self.note(Kind::Reads, "handler", Some(at));
            }
            if x.sends != y.sends
                || x.effects != y.effects
                || x.creates_instances != y.creates_instances
            {
                self.note(Kind::Sends, "handler", Some(at));
            }
        }
        let (a, b) = (&self.old.interface, &self.new.interface);
        for (id, (x, y)) in zip(a.event_floors.iter(), b.event_floors.iter()) {
            let none = PlanMap::new();
            for (_, (x, y)) in zip(x.unwrap_or(&none).iter(), y.unwrap_or(&none).iter()) {
                self.policies("event", id.0, x.copied(), y.copied());
            }
        }
        for (id, (x, y)) in zip(a.trusted_actions.iter(), b.trusted_actions.iter()) {
            self.policies("gesture", id.0, x.copied(), y.copied());
        }
        for (id, (x, y)) in zip(a.member_requirements.iter(), b.member_requirements.iter()) {
            let none = PlanMap::new();
            for (_, (x, y)) in zip(x.unwrap_or(&none).iter(), y.unwrap_or(&none).iter()) {
                let part = "referenced data";
                self.policies(part, id.0, x.map(|r| r.policy), y.map(|r| r.policy));
                let place = |requirement: &MemberRequirement| {
                    let MemberRequirement {
                        via,
                        interface,
                        export,
                        policy: _,
                    } = *requirement;
                    (via, interface, export)
                };
                // The check is on another field.
                if x.zip(y).is_some_and(|(x, y)| place(x) != place(y)) {
                    self.note(Kind::IntegrityRelaxed, part, Some(id.0));
                    self.note(Kind::IntegrityTightened, part, Some(id.0));
                }
            }
        }
        let stricter = [Kind::IntegrityTightened, Kind::IntegrityRelaxed];
        let looser = [Kind::IntegrityRelaxed, Kind::IntegrityTightened];
        let opened = [Kind::Interface; 2];
        for (part, x, y, kinds) in [
            (
                "gesture",
                &a.reviewed_writers,
                &b.reviewed_writers,
                stricter,
            ),
            ("owner only", &a.owner_handlers, &b.owner_handlers, stricter),
            (
                "sender role",
                &a.sender_handlers,
                &b.sender_handlers,
                looser,
            ),
            ("result", &a.opened_handlers, &b.opened_handlers, opened),
        ] {
            self.members(part, x, y, |id| id.0, kinds);
        }
        // The texts that keep the evidence of a press.
        for (control, (x, y)) in zip(a.commands.iter(), b.commands.iter()) {
            if x != y {
                self.note(Kind::Sends, "command", Some(control.handler.0));
            }
        }
    }

    fn requests(&mut self) {
        let (old, new) = (&self.old.effects, &self.new.effects);
        for (at, a, b) in self.both(Kind::Sends, "request", |id| id.0, old, new) {
            let EffectDef {
                sink,
                request,
                response,
                repeatable,
                receiver,
                request_label: _, // One of the stated labels below.
            } = a;
            self.same(Kind::Sends, "sink", at, sink, &b.sink);
            self.same(Kind::Sends, "repeatable", at, *repeatable, b.repeatable);
            self.same(Kind::Sends, "receiver", at, *receiver, b.receiver);
            self.types(Kind::Sends, "response", at, *response, b.response);
            let checked = checks(self.new, vec![b.request]);
            self.required(
                "checked value",
                at,
                &checks(self.old, vec![*request]),
                &checked,
            );
            let result = |plan: &ExecutablePlan, id: FunctionId| {
                let function = plan.functions.get(id.0 as usize)?;
                match plan.types.get(function.signature.0 as usize)? {
                    TypeDef::Signature { result, .. } => Some(*result),
                    _ => None,
                }
            };
            match (result(self.old, *request), result(self.new, b.request)) {
                (Some(x), Some(y)) => self.types(Kind::Sends, "request type", at, x, y),
                (x, y) => self.same(Kind::Sends, "request type", at, x, y),
            }
        }
        let (old, new) = (&self.old.rules, &self.new.rules);
        let run = |plan: &ExecutablePlan| -> BTreeMap<RuleId, HandlerId> {
            let rules = plan.rules.iter();
            rules.map(|(&id, rule)| (id, rule.handler)).collect()
        };
        let (x, y) = (run(self.old), run(self.new));
        self.writing("rule", |id| id.0, &x, &y, |_, _| false);
        for (at, a, b) in self.both(Kind::Sends, "rule", |id| id.0, old, new) {
            let RuleDef {
                query,
                trigger,
                handler,
                principal,
                mode,
                budget,
            } = a;
            let x = (query, trigger, handler, mode, budget);
            let y = (&b.query, &b.trigger, &b.handler, &b.mode, &b.budget);
            self.same(Kind::Sends, "rule", at, x, y);
            use RulePrincipal::Writer;
            if let (
                Writer {
                    site: s,
                    scope: c,
                    output: x,
                    agent: g,
                    ceiling: m,
                },
                Writer {
                    site: t,
                    scope: d,
                    output: y,
                    agent: h,
                    ceiling: n,
                },
            ) = (principal, &b.principal)
            {
                self.same(Kind::Writers, "rule", at, (s, c, g), (t, d, h));
                self.types(Kind::Sends, "response", at, *x, *y);
                // A request with no ceiling is not bounded.
                match (policy(self.old, *m), policy(self.new, *n)) {
                    (Some(x), Some(y)) => {
                        self.ceiling("ceiling", at, &x.confidentiality, &y.confidentiality);
                        self.integrity("ceiling", at, Some(x), Some(y));
                    }
                    (Some(_), None) => {
                        self.note(Kind::ConfidentialityRelaxed, "ceiling", Some(at));
                    }
                    (None, Some(_)) => {
                        self.note(Kind::ConfidentialityTightened, "ceiling", Some(at));
                    }
                    (None, None) => {}
                }
            } else {
                self.same(Kind::Writers, "rule", at, principal, &b.principal);
            }
        }
        // Both forms of the instruction name the service that receives the text.
        let sinks = |plan: &'a ExecutablePlan| {
            let mut sinks = BTreeSet::new();
            for function in &plan.functions {
                function.body.operations(&mut |op| match op {
                    Operation::Embedding { sink, .. } => {
                        sinks.insert(sink.clone());
                    }
                    Operation::Request { rule, .. } => {
                        if let Some(name) = plan.embedding_sink(*rule) {
                            sinks.insert(name.to_owned());
                        }
                    }
                    _ => {}
                });
            }
            sinks
        };
        if sinks(self.old) != sinks(self.new) {
            self.note(Kind::Sends, "embedding", None);
        }
        let (a, b) = (&self.old.interface, &self.new.interface);
        // A rule of a module policy, or a transformation that one names, can
        // only release more. The hash of its code covers numbers by position,
        // so another body counts as code.
        let policies = zip(a.module_policies.iter(), b.module_policies.iter());
        let mut pairs: Vec<_> = policies
            .into_values()
            .filter(|(x, y)| x != y)
            .map(|(x, y)| (x.is_some(), y.is_some()))
            .collect();
        let exports = |interface: &'a InterfaceDef| -> BTreeSet<(&'a [u8; 32], &'a Text)> {
            let all = interface.transformations.values();
            all.map(|t| (&t.module, &t.symbol)).collect()
        };
        let (x, y) = (exports(a), exports(b));
        pairs.push((!x.is_subset(&y), !y.is_subset(&x)));
        for (gone, added) in pairs {
            if added {
                self.note(Kind::ConfidentialityRelaxed, "exchange rule", None);
            }
            if gone {
                self.note(Kind::ConfidentialityTightened, "exchange rule", None);
            }
        }
        // The runtime takes a stated label in place of the one it computes
        // only where all of it is declared. Outside of views, the compiler
        // states none.
        let stated = |plan: &'a ExecutablePlan| -> BTreeSet<PolicyId> {
            let functions = plan.functions.iter().map(|f| &f.result_label);
            let requests = plan.effects.values().map(|e| &e.request_label);
            let labels = plan.labels.values().chain(functions).chain(requests);
            labels.flat_map(|label| terms(label).0).collect()
        };
        let (x, y) = (stated(self.old), stated(self.new));
        if x != y {
            self.note(Kind::ConfidentialityRelaxed, "stated label", None);
        }
        // A policy can keep its number and name other readers.
        for &id in x.intersection(&y) {
            let floor = |plan| policy(plan, Some(id)).map(|p| &p.confidentiality);
            let (x, y) = (floor(self.old), floor(self.new));
            if !restricts(x, y) {
                self.note(Kind::ConfidentialityRelaxed, "stated label", None);
            }
            if !restricts(y, x) {
                self.note(Kind::ConfidentialityTightened, "stated label", None);
            }
        }
    }

    fn queries(&mut self) {
        let (old, new) = (&self.old.queries, &self.new.queries);
        for (at, a, b) in self.both(Kind::Reads, "query", |id| id.0, old, new) {
            let QueryDef {
                parameters,
                viewer_dependent,
                inputs,
                row_set_mode: _, // One of the two ways to skip rows.
                // How the rows are computed.
                nodes: _,
                output: _,
                identity: _,
                evaluation: _,
                guards: _,
            } = a;
            let ((x, p), (y, q)) = (reads(self.old, a), reads(self.new, b));
            if !self.parameters(at, parameters, &b.parameters) || *inputs != b.inputs || x != y {
                self.note(Kind::Reads, "query", Some(at));
            }
            self.required("checked value", at, &p, &q);
            let (x, y) = (*viewer_dependent, b.viewer_dependent);
            self.same(Kind::Reads, "viewer", at, x, y);
            let skips = |plan: &ExecutablePlan, query: &QueryDef| {
                query.row_set_mode == RowSetMode::Skip
                    || plan.interface.listing_reads.contains_key(&QueryId(at))
            };
            self.skipped(at, skips(self.old, a), skips(self.new, b));
        }
        let (old, new) = (&self.old.sub_plans, &self.new.sub_plans);
        self.embedded();
        for (at, a, b) in self.both(Kind::Reads, "embedded pattern", |id| id.0, old, new) {
            let SubPlanUse {
                site: _, // The number of the use stands for it.
                target,
                bindings: x,
                mode,
            } = a;
            if *target != b.target || *mode != b.mode || bindings(x) != bindings(&b.bindings) {
                self.note(Kind::Reads, "embedded pattern", Some(at));
            }
        }
        let (old, new) = (&self.old.views, &self.new.views);
        for (at, a, b) in self.both(Kind::Reads, "view", |id| id.0, old, new) {
            let ViewDef {
                query,
                template,
                kept,
                label,
                row_type: _, // The outputs compare it by the names of its fields.
                demand: _,   // When the server computes the view.
                inputs: _,   // Those of the query.
            } = a;
            let (x, y) = ((query, template), (&b.query, &b.template));
            self.same(Kind::Reads, "view", at, x, y);
            self.same(Kind::Stored, "kept rows", at, kept, &b.kept);
            self.floor(at, label, &b.label);
        }
    }

    // Compares what embedded patterns can write of their parent. A child
    // receives what its use binds and what the page binds where it is mounted.
    // Its plan is not known here, so a collection counts also where the child
    // only reads it.
    fn embedded(&mut self) {
        let given = |plan: &ExecutablePlan| {
            let uses = plan.sub_plans.iter();
            let uses = uses.map(|(&id, used)| (id, bindings(&used.bindings)));
            let pages = plan.templates.values();
            let pages = pages.flat_map(|page| Page::new(plan, Some(page)).embedded);
            let mut all = BTreeMap::new();
            for (id, bindings) in uses.chain(pages) {
                all.extend(
                    bindings
                        .into_iter()
                        .map(|(input, value)| ((id, input), value)),
                );
            }
            all.retain(|_, value| writable(plan, value));
            all
        };
        let (x, y) = (given(self.old), given(self.new));
        let part = "embedded pattern";
        self.writing(part, |(id, _)| id.0, &x, &y, |_, _| false);
    }

    // A view's label is a floor that the core joins to what the view reads.
    // `Dynamic` declares none, and the verifier refuses one with integrity.
    fn floor(&mut self, at: u32, old: &LabelExpr, new: &LabelExpr) {
        let declared = |plan: &ExecutablePlan, ids: Vec<PolicyId>| {
            let mut all = Confidentiality {
                clauses: Default::default(),
            };
            for id in ids {
                let clauses = &plan.policies[&id].confidentiality.clauses;
                all.clauses.extend(clauses.iter().cloned());
            }
            all
        };
        let ((x, a), (y, b)) = (terms(old), terms(new));
        let (x, y) = (declared(self.old, x), declared(self.new, y));
        if !restricts(Some(&x), Some(&y)) || a.iter().any(|term| !b.contains(term)) {
            self.note(Kind::ConfidentialityRelaxed, "view", Some(at));
        }
        if !restricts(Some(&y), Some(&x)) || b.iter().any(|term| !a.contains(term)) {
            self.note(Kind::ConfidentialityTightened, "view", Some(at));
        }
    }

    fn interface(&mut self) {
        let (a, b) = (&self.old.interface, &self.new.interface);
        let InterfaceDef {
            delegate,
            delegate_mount,
            presentations,
            record_names,
            verb_arguments,
            member_arguments,
            sequences,
            outputs,
            queries,
            verbs,
            text_exports,
            verb_captures,
            member_inputs,
            ref_sites,
            ref_outputs,
            ref_inputs,
            member_setters,
            listing_relations,
            listing_exports,
            region_editors,
            text_editors,
            text_contracts,
            provides,
            requires,
            // Compared with the declarations that they are about.
            module_policies: _,
            transformations: _,
            owner_handlers: _,
            opened_handlers: _,
            collection_defaults: _,
            sender_handlers: _,
            member_requirements: _,
            trusted_actions: _,
            reviewed_writers: _,
            commands: _,
            listing_reads: _,
            event_floors: _,
            field_scopes: _,
            // What a read costs.
            index_reads: _,
            relation_work: _,
            collection_reads: _,
            collection_read_sites: _,
            relation_work_sites: _,
            never_relax,
        } = a;
        match (never_relax, b.never_relax) {
            (true, false) => self.note(Kind::IntegrityRelaxed, "never relax", None),
            (false, true) => self.note(Kind::IntegrityTightened, "never relax", None),
            _ => {}
        }
        let part = "output";
        for (at, x, y) in self.both(Kind::Interface, part, |id| id.0, outputs, &b.outputs) {
            let ExportOutput {
                name,
                row_type: _, // The types of the fields.
                fields,
                label,
            } = x;
            self.same(Kind::Interface, part, at, name, &y.name);
            for (_, x, y) in self.both(Kind::Interface, part, |_| at, fields, &y.fields) {
                let ExportField {
                    name,
                    field: _, // A column of the projection.
                    ty,
                } = x;
                self.same(Kind::Interface, part, at, name, &y.name);
                self.typed(Kind::Interface, part, at, ty, &y.ty);
            }
            self.floor(at, label, &y.label);
        }
        let part = "exported query";
        // The rows of a page are the values of its holes, by position.
        let page = |plan: &ExecutablePlan, query: QueryId| {
            let mut views = plan.views.values();
            views.any(|view| view.query == query && view.template.is_some())
        };
        let (x, y) = (queries.iter(), b.queries.iter());
        for (at, x, y) in self.both(Kind::Interface, part, |id| id.0, x, y) {
            let ExportQuery {
                name,
                query,
                parameters,
                row_type,
                work: _, // What a read costs.
            } = x;
            self.same(Kind::Interface, part, at, *query, y.query);
            let pages = page(self.old, *query) && page(self.new, y.query);
            let rows = |ty: TypeId| (!pages).then_some(ty);
            let x = (name, &**parameters, rows(*row_type));
            self.query(part, at, x, (&y.name, &y.parameters, rows(y.row_type)));
        }
        for (at, x, y) in self.both(Kind::Interface, "verb", |id| id.0, verbs, &b.verbs) {
            let ExportVerb {
                name,
                handler,
                argument_row_type,
                result,
                effects: _, // Those of the handler.
                caller_requirements,
                work: _,
            } = x;
            self.same(Kind::Interface, "verb", at, *handler, y.handler);
            let x = (name, *argument_row_type, *result, *caller_requirements);
            let (p, r) = (y.argument_row_type, y.result);
            self.verb("verb", at, x, (&y.name, p, r, y.caller_requirements));
        }
        for (part, x, y) in [
            ("provided interface", provides, &b.provides),
            ("required interface", requires, &b.requires),
        ] {
            for (at, x, y) in self.both(Kind::Interface, part, |id| id.0, x, y) {
                self.contract(part, at, x, y);
            }
        }
        self.argument_names(verb_arguments, &b.verb_arguments);
        let none = PlanMap::new();
        for (x, y) in zip(member_arguments, &b.member_arguments).into_values() {
            self.argument_names(x.unwrap_or(&none), y.unwrap_or(&none));
        }
        let exported = [Kind::Interface; 2];
        self.members("sequence", sequences, &b.sequences, |id| id.0, exported);
        let skips = [Kind::ConfidentialityRelaxed, Kind::ConfidentialityTightened];
        let (x, y) = (listing_exports, &b.listing_exports);
        self.members("skipped rows", x, y, |id| id.0, skips);
        let (x, y) = (listing_relations, &b.listing_relations);
        self.members("skipped rows", x, y, |id| id.0, skips);
        // Another plan finds the fields of a record by these names.
        let names = |table: &'a PlanMap<TypeId, Vec<Text>>| -> BTreeSet<&'a Vec<Text>> {
            table.values().collect()
        };
        if *delegate != b.delegate
            || *delegate_mount != b.delegate_mount
            || *presentations != b.presentations
            || *text_exports != b.text_exports
            || *text_contracts != b.text_contracts
            || names(record_names) != names(&b.record_names)
        {
            self.note(Kind::Interface, "exports", None);
        }

        let part = "embedded pattern";
        let (x, y) = (verb_captures.iter(), b.verb_captures.iter());
        self.each(Kind::Writers, part, |id| id.0, x, y);
        let (x, y) = (ref_outputs.iter(), b.ref_outputs.iter());
        self.each(Kind::Reads, part, |id| id.0, x, y);
        let (x, y) = (member_inputs.iter(), b.member_inputs.iter());
        self.each(Kind::Reads, part, |id| id.0, x, y);
        let (x, y) = (ref_inputs.iter(), b.ref_inputs.iter());
        self.each(Kind::Reads, part, |id| id.0, x, y);
        let (x, y) = (bindings(ref_sites.iter()), bindings(b.ref_sites.iter()));
        self.each(Kind::Reads, part, |id| id.0, &x, &y);

        // What an editor on the page, or an assignment to a member, writes.
        fn editors<'b, K: Copy + Ord + 'b>(
            table: impl Iterator<Item = (&'b K, &'b PlanMap<HoleId, InputId>)>,
        ) -> BTreeMap<K, BTreeSet<InputId>> {
            let inputs = |holes: &PlanMap<HoleId, InputId>| holes.values().copied().collect();
            table.map(|(&at, holes)| (at, inputs(holes))).collect()
        }
        let (x, y) = (editors(text_editors.iter()), editors(b.text_editors.iter()));
        self.writing("editor", |id| id.0, &x, &y, BTreeSet::is_subset);
        let (x, y) = (&region_editors, &b.region_editors);
        let (x, y) = (editors(x.iter()), editors(y.iter()));
        self.writing("editor", |id| id.0, &x, &y, BTreeSet::is_subset);
        type Setters = PlanMap<InterfaceId, PlanMap<VerbId, MemberSetter>>;
        let set = |all: &Setters| {
            let mut fields = BTreeMap::new();
            for (&id, setters) in all.iter() {
                fields.extend(setters.iter().map(|(&verb, s)| ((id, verb), s.field)));
            }
            fields
        };
        let (x, y) = (set(member_setters), set(&b.member_setters));
        self.writing("setter", |(id, _)| id.0, &x, &y, |_, _| false);
        for (id, pair) in zip(member_setters.iter(), b.member_setters.iter()) {
            let (Some(x), Some(y)) = pair else { continue };
            for pair in zip(x.iter(), y.iter()).into_values() {
                if let (Some(x), Some(y)) = pair {
                    let MemberSetter { field: _, verb } = x;
                    self.contract_verb("setter", id.0, verb, &y.verb);
                }
            }
        }
    }

    fn query(
        &mut self,
        part: &'static str,
        at: u32,
        old: (&ExportName, &[Parameter], Option<TypeId>),
        new: (&ExportName, &[Parameter], Option<TypeId>),
    ) {
        self.same(Kind::Interface, part, at, old.0, new.0);
        if !self.parameters(at, old.1, new.1) {
            self.note(Kind::Interface, part, Some(at));
        }
        if let (Some(x), Some(y)) = (old.2, new.2) {
            self.types(Kind::Interface, part, at, x, y);
        }
    }

    fn verb(
        &mut self,
        part: &'static str,
        at: u32,
        old: (&ExportName, TypeId, TypeId, Option<PolicyId>),
        new: (&ExportName, TypeId, TypeId, Option<PolicyId>),
    ) {
        self.same(Kind::Interface, part, at, old.0, new.0);
        self.types(Kind::Interface, part, at, old.1, new.1);
        self.types(Kind::Interface, part, at, old.2, new.2);
        self.policies("caller", at, old.3, new.3);
    }

    // An earlier compiler did not state the names. A report says so, because
    // nothing else about the verb has to differ then.
    fn argument_names(
        &mut self,
        old: &PlanMap<VerbId, Vec<Text>>,
        new: &PlanMap<VerbId, Vec<Text>>,
    ) {
        for (id, (old, new)) in zip(old, new) {
            let part = match old {
                Some(_) => "argument names",
                None => "argument names added",
            };
            self.same(Kind::Interface, part, id.0, old, new);
        }
    }

    fn contract_verb(
        &mut self,
        part: &'static str,
        at: u32,
        old: &ContractVerb,
        new: &ContractVerb,
    ) {
        let ContractVerb {
            name,
            argument_row_type,
            result,
            caller_requirements,
        } = old;
        let old = (name, *argument_row_type, *result, *caller_requirements);
        let (p, r) = (new.argument_row_type, new.result);
        self.verb(part, at, old, (&new.name, p, r, new.caller_requirements));
    }

    fn contract(
        &mut self,
        part: &'static str,
        at: u32,
        old: &MinimumInterface,
        new: &MinimumInterface,
    ) {
        let MinimumInterface {
            inputs,
            outputs,
            queries,
            verbs,
            allow_skip,
        } = old;
        for (x, y) in [(inputs, &new.inputs), (outputs, &new.outputs)] {
            for (_, x, y) in self.both(Kind::Interface, part, |_| at, x, y) {
                self.same(Kind::Interface, part, at, &x.name, &y.name);
                self.typed(Kind::Interface, part, at, &x.ty, &y.ty);
            }
        }
        for (_, x, y) in self.both(Kind::Interface, part, |_| at, queries, &new.queries) {
            let rows = |ty: TypeId| Some(ty);
            let x = (&x.name, &*x.parameters, rows(x.row_type));
            self.query(part, at, x, (&y.name, &y.parameters, rows(y.row_type)));
        }
        for (_, x, y) in self.both(Kind::Interface, part, |_| at, verbs, &new.verbs) {
            self.contract_verb(part, at, x, y);
        }
        self.skipped(at, *allow_skip, new.allow_skip);
    }

    fn page(&mut self) {
        for (id, (a, b)) in zip(&self.old.templates, &self.new.templates) {
            let at = id.0;
            let (x, y) = (Page::new(self.old, a), Page::new(self.new, b));
            self.same(Kind::Sends, "page sink", at, &x.sinks, &y.sinks);
            for (id, (old, new)) in zip(&x.boundaries, &y.boundaries) {
                // A value shown inside a boundary has to fit under its policy.
                let part = "boundary";
                if old > new {
                    self.note(Kind::ConfidentialityRelaxed, part, Some(at));
                }
                if new > old {
                    self.note(Kind::ConfidentialityTightened, part, Some(at));
                }
                if old.is_some() && new.is_some() {
                    let (p, q) = (&self.old.policies[&id], &self.new.policies[&id]);
                    self.ceiling(part, at, &p.confidentiality, &q.confidentiality);
                    self.integrity(part, at, Some(p), Some(q));
                }
            }
            if x.claims > y.claims {
                self.note(Kind::IntegrityRelaxed, "required text", Some(at));
            }
            if y.claims > x.claims {
                self.note(Kind::IntegrityTightened, "required text", Some(at));
            }
            self.same(Kind::Sends, "page event", at, &x.events, &y.events);
            if x.fields != y.fields {
                self.writers("page event", at, y.fields.is_subset(&x.fields));
            }
            if !x.reviewed.is_subset(&y.reviewed) {
                self.note(Kind::IntegrityRelaxed, "reviewed event", Some(at));
            }
            if !y.reviewed.is_subset(&x.reviewed) {
                self.note(Kind::IntegrityTightened, "reviewed event", Some(at));
            }
            let (part, number) = ("embedded pattern", |id: &SubPlanUseId| id.0);
            self.each(Kind::Reads, part, number, &x.embedded, &y.embedded);
            // The type of a binding is a position in its own plan.
            let same = x.guests.len() == y.guests.len()
                && x.guests.iter().zip(&y.guests).all(|(x, y)| {
                    (x.version, &x.document, &x.script, &x.assets, &x.grants)
                        == (y.version, &y.document, &y.script, &y.assets, &y.grants)
                        && x.bindings.len() == y.bindings.len()
                        && x.bindings.iter().zip(&y.bindings).all(|(x, y)| {
                            (&x.kind, &x.name, &x.shape) == (&y.kind, &y.name, &y.shape)
                        })
                });
            if !same {
                self.note(Kind::Sends, "guest", Some(at));
            }
        }
    }
}

// Counts the checks against each policy in a function and in those it calls.
fn checks(plan: &ExecutablePlan, mut pending: Vec<FunctionId>) -> Checks {
    let (mut seen, mut found) = (BTreeSet::new(), Checks::new());
    while let Some(id) = pending.pop() {
        let Some(function) = plan.functions.get(id.0 as usize) else {
            continue;
        };
        if !seen.insert(id) {
            continue;
        }
        pending.extend(function.calls.iter().copied());
        function.body.operations(&mut |op| {
            let policy = match op {
                Operation::LabelMeets { requirement, .. } => Some(*requirement),
                Operation::RequireIntegrity { .. } => None,
                _ => return,
            };
            *found.entry(policy).or_default() += 1;
        });
    }
    found
}

type Reads = (BTreeSet<FieldUse>, BTreeSet<RelationId>, BTreeSet<InputId>);

// What the functions of a query read, and the policies they check values
// against. The nodes name columns by position, so this is what shows that a
// view returns another field.
fn reads(plan: &ExecutablePlan, query: &QueryDef) -> (Reads, Checks) {
    let Dependencies {
        presence,
        functions,
        work: _,
    } = query.dependencies(plan);
    let mut reads = Reads::default();
    reads.0.extend(presence.iter().cloned());
    for id in functions.iter() {
        let summary = &plan.functions[id.0 as usize].effects.reads;
        reads.0.extend(summary.fields.iter().cloned());
        reads.1.extend(summary.relations.iter().copied());
        reads.2.extend(summary.inputs.iter().copied());
    }
    (reads, checks(plan, functions.iter().copied().collect()))
}

// The declared policies of a label expression, and its terms that the runtime
// computes.
fn terms(label: &LabelExpr) -> (Vec<PolicyId>, Vec<&LabelExpr>) {
    let (mut declared, mut computed) = (Vec::new(), Vec::new());
    let mut pending = vec![label];
    while let Some(term) = pending.pop() {
        match term {
            LabelExpr::Join { terms } => pending.extend(terms),
            LabelExpr::Dynamic => {}
            LabelExpr::Declared { policy } => declared.push(*policy),
            term => computed.push(term),
        }
    }
    (declared, computed)
}

// Splits off the type that a reference points to. The rest holds only
// permanent numbers.
fn reference(kind: &RefKind) -> (RefKind, Option<TypeId>) {
    let mut kind = kind.clone();
    let inner = match &mut kind {
        RefKind::RowRef { row_type }
        | RefKind::FieldRef { row_type, .. }
        | RefKind::Writable { row_type, .. }
        | RefKind::Collection { row_type }
        | RefKind::Output { row_type } => row_type,
        RefKind::Query { signature } | RefKind::Verb { signature } => signature,
        RefKind::PerRowRef { owner, .. } => owner,
        RefKind::Members { .. } | RefKind::PatternRef { .. } | RefKind::Instance { .. } => {
            return (kind, None);
        }
    };
    let ty = std::mem::replace(inner, TypeId(0));
    (kind, Some(ty))
}

// The functions of an index have no permanent numbers. Whether it has them is
// compared, and what they do counts as code.
fn index(def: &IndexDef) -> IndexDef {
    let mut def = def.clone();
    let position = |id: &mut FunctionId| *id = FunctionId(0);
    match &mut def {
        IndexDef::Text { filter, .. } | IndexDef::Vector { filter, .. } => {
            filter.iter_mut().for_each(position);
        }
        IndexDef::Search {
            key, filter, parts, ..
        } => {
            position(key);
            filter.iter_mut().chain(parts).for_each(position);
        }
        IndexDef::Ordered { .. } | IndexDef::Inverse { .. } | IndexDef::Owner => {}
    }
    def
}

// What a parent hands to a child, without the positions of columns, constants,
// functions and parameters. Which column, literal or function it is counts as
// code.
fn binding(value: &Binding) -> Binding {
    let ordered = |state: &PlanMap<ParameterId, Binding>| {
        let mut values: Vec<_> = state.values().map(binding).collect();
        values.sort_by_cached_key(|value| format!("{value:?}"));
        let numbers = (0..).map(ParameterId);
        numbers.zip(values).collect()
    };
    match value {
        Binding::Constant { .. } => Binding::Constant {
            constant: ConstantId(0),
        },
        Binding::Compute { .. } => Binding::Compute {
            function: FunctionId(0),
        },
        Binding::Column { .. } => Binding::Column { field: FieldId(0) },
        Binding::FieldRef { field, .. } => Binding::FieldRef {
            row: FieldId(0),
            field: *field,
        },
        Binding::Query { query, captured } => Binding::Query {
            query: *query,
            captured: ordered(captured),
        },
        Binding::Verb { handler, state } => Binding::Verb {
            handler: *handler,
            state: ordered(state),
        },
        Binding::Input { .. } | Binding::Collection { .. } | Binding::Output { .. } => {
            value.clone()
        }
    }
}

fn bindings<'a, K: Copy + Ord + 'a>(
    table: impl IntoIterator<Item = (&'a K, &'a Binding)>,
) -> BTreeMap<K, Binding> {
    let table = table.into_iter();
    table.map(|(&at, value)| (at, binding(value))).collect()
}

// An event of the page without the positions in it. Which column, literal or
// function supplies a value counts as code. What the person enters does not.
fn event(event: &EventBinding) -> EventBinding {
    let mut event = event.clone();
    match &mut event.target {
        EventBindingTarget::Handler { .. } => {}
        EventBindingTarget::VerbRef { reference } | EventBindingTarget::FieldRef { reference } => {
            *reference = binding(reference);
        }
        EventBindingTarget::Reviewed {
            node, discloses, ..
        } => {
            *node = 0;
            *discloses = (0..discloses.len() as u32).map(HoleId).collect();
        }
    }
    event.argument_row_type = TypeId(0);
    for argument in event.arguments.values_mut() {
        match argument {
            EventArgument::Column { .. }
            | EventArgument::Compute { .. }
            | EventArgument::Constant { .. } => {
                *argument = EventArgument::Column { field: FieldId(0) };
            }
            EventArgument::GuestRow { collection, .. } => *collection = FieldId(0),
            EventArgument::Handle { .. } | EventArgument::Payload { .. } => {}
        }
    }
    for lookup in &mut event.lookups {
        lookup.parameters = Default::default();
    }
    if let Prediction::Predict { holes } = &mut event.prediction {
        *holes = Default::default();
    }
    event
}

/// A handler's summary with each parameter numbered as the input bound to it.
/// The handler numbers its own parameters by position.
fn effects(handler: &HandlerDef) -> EffectSummary {
    let input = |parameter: &ParameterId| {
        let bound = handler.state.get(parameter);
        bound.map_or(*parameter, |input| ParameterId(input.0))
    };
    let inputs = |table: &PlanTable<ParameterId, PlanKeys<FieldId>>| {
        let mut bound = PlanTable::<ParameterId, PlanKeys<FieldId>>::default();
        for (parameter, fields) in table {
            // Two parameters can be bound to one input.
            let all = bound.entry(input(parameter)).or_default();
            all.extend(fields.iter().copied());
        }
        bound
    };
    let mut effects = handler.effects.clone();
    effects.reads.through_parameters = inputs(&effects.reads.through_parameters);
    effects.writes_through_parameters = inputs(&effects.writes_through_parameters);
    let sends = effects.sends.iter().map(|target| match target {
        EventTarget::VerbParameter { parameter } => EventTarget::VerbParameter {
            parameter: input(parameter),
        },
        target => target.clone(),
    });
    effects.sends = sends.collect();
    effects
}

// The part of the effects that says what a handler writes.
fn written(handler: &HandlerDef) -> EffectSummary {
    let effects = effects(handler);
    EffectSummary {
        writes: effects.writes,
        writes_through_parameters: effects.writes_through_parameters,
        creates: effects.creates,
        removes: effects.removes,
        ..Default::default()
    }
}

// Whether everything that `new` writes is something that `old` writes too.
fn writes_within(new: &EffectSummary, old: &EffectSummary) -> bool {
    let through = &old.writes_through_parameters;
    let mut parameters = new.writes_through_parameters.iter();
    new.writes.iter().all(|field| old.writes.contains(field))
        && new.creates.iter().all(|id| old.creates.contains(id))
        && new.removes.iter().all(|id| old.removes.contains(id))
        && parameters.all(|(id, fields)| {
            let earlier = through.get(id);
            fields
                .iter()
                .all(|field| earlier.is_some_and(|e| e.contains(field)))
        })
}

// Whether the pattern that receives `value` can write something through it. If
// so, only the handler of a verb is left, because the handlers are compared
// with what they capture.
fn writable(plan: &ExecutablePlan, value: &mut Binding) -> bool {
    match value {
        // The runtime makes every field that is bound this way writable.
        Binding::Collection { .. } | Binding::FieldRef { .. } => true,
        Binding::Input { input } => {
            let ty = plan.inputs.get(input).map(|def| def.ty.0 as usize);
            matches!(
                ty.and_then(|ty| plan.types.get(ty)),
                Some(TypeDef::Reference {
                    kind: RefKind::Writable { .. } | RefKind::Collection { .. }
                })
            )
        }
        Binding::Verb { handler, state } => {
            *state = Default::default();
            let handler = plan.handlers.get(handler);
            handler.is_some_and(|handler| written(handler) != EffectSummary::default())
        }
        _ => false,
    }
}

/// What a template can load, open, style, run or trigger.
#[derive(Default)]
struct Page<'a> {
    /// A count for each class of sink that shows more than text, and for each
    /// property of a component.
    sinks: BTreeMap<String, usize>,

    /// A count of the values under each policy of a boundary.
    boundaries: BTreeMap<PolicyId, usize>,

    /// How many components ask for the evidence of a text's author.
    claims: usize,

    /// Each event by its name and what `event` leaves of it, in order.
    events: Vec<String>,

    /// The handler and the declared contract of each reviewed event.
    reviewed: BTreeSet<String>,

    /// The field or column that each event of a component or guest writes.
    fields: BTreeSet<String>,

    embedded: BTreeMap<SubPlanUseId, BTreeMap<InputId, Binding>>,
    guests: Vec<&'a GuestFrame>,
}

impl<'a> Page<'a> {
    fn new(plan: &ExecutablePlan, template: Option<&'a PlanTemplate>) -> Self {
        let mut page = Self::default();
        let Some(template) = template else {
            return page;
        };
        for hole in template.holes.values() {
            match &hole.sink {
                SinkClass::Text
                | SinkClass::Attribute
                | SinkClass::Title
                | SinkClass::ComponentProperty { .. } => {}
                SinkClass::Trusted { policy } => {
                    *page.boundaries.entry(*policy).or_default() += 1;
                }
                sink @ (SinkClass::Url
                | SinkClass::Style
                | SinkClass::BlobSource
                | SinkClass::InsideLink
                | SinkClass::OutsideLink) => {
                    *page.sinks.entry(format!("{sink:?}")).or_default() += 1;
                }
            }
        }
        for site in template.reviewed_sites().values() {
            let target = event(site.event).target;
            let contract = site.contract(&plan.constants);
            page.reviewed.insert(format!("{target:?} {contract:?}"));
        }
        let mut pending = vec![&template.root];
        while let Some(node) = pending.pop() {
            let events = match node {
                TemplateNode::Element {
                    children, events, ..
                } => {
                    pending.extend(children);
                    events
                }
                TemplateNode::Component {
                    component,
                    properties,
                    children,
                    events,
                } => {
                    for name in properties.keys() {
                        let property = format!("{component:?} {name:?}");
                        *page.sinks.entry(property).or_default() += 1;
                        if name.index_key() == b"requiredTextIntegrity" {
                            page.claims += 1;
                        }
                    }
                    pending.extend(children);
                    events
                }
                TemplateNode::Fragment { children } => {
                    pending.extend(children);
                    continue;
                }
                TemplateNode::Guest { frame, events } => {
                    page.guests.push(frame);
                    events
                }
                TemplateNode::Application {
                    sub_plan,
                    bindings: all,
                } => {
                    page.embedded.insert(*sub_plan, bindings(all));
                    continue;
                }
                // Which value or template is shown where counts as code.
                TemplateNode::Region { .. }
                | TemplateNode::List { .. }
                | TemplateNode::MemberView { .. }
                | TemplateNode::Text { .. }
                | TemplateNode::Hole { .. } => continue,
            };
            for (name, binding) in events {
                let event = event(binding);
                if let EventBindingTarget::FieldRef { reference } = &event.target {
                    page.fields.insert(format!("{reference:?}"));
                }
                page.events.push(format!("{name:?} {event:?}"));
            }
        }
        page.events.sort();
        page
    }
}
