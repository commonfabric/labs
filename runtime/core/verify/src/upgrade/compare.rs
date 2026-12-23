//! Lists every difference between two plans of one lineage, by kind.
//!
//! `verify_upgrade` decides whether a space can install a plan and stops at
//! the first refusal. This comparison decides nothing. It shows what a change
//! of the compiler does to a plan whose source stayed the same.
//!
//! Types, constants and functions are numbered by position, which a compiler
//! is free to change, so they are compared by what they hold. Everything else
//! has a permanent number from the lock.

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

    /// Who may write a field, what a handler writes, or as whom a rule runs.
    Writers,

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

    /// The plans differ in nothing above.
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
            Self::Sends => "sends",
            Self::Stored => "stored data",
            Self::Interface => "interface",
            Self::Reads => "reads",
            Self::IdentifierRetired => "identifier retired",
            Self::IdentifierAdded => "identifier added",
            Self::Code => "generated code only",
        }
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
///
/// The labels that a plan states for places inside a function or a query count
/// as code. The verifier derives them again and refuses one that is too low.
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
    if pair.found.is_empty() {
        pair.note(Kind::Code, "plan", None);
    }
    pair.found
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

impl<'a> Pair<'a> {
    fn note(&mut self, kind: Kind, part: &'static str, at: Option<u32>) {
        self.found.insert(Difference { kind, part, at });
    }

    fn same<T: PartialEq>(&mut self, kind: Kind, part: &'static str, at: u32, old: T, new: T) {
        if old != new {
            self.note(kind, part, Some(at));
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
        if old.and_then(|p| p.authorized_writers.as_ref())
            != new.and_then(|p| p.authorized_writers.as_ref())
        {
            self.note(Kind::Writers, part, Some(at));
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
                x.keys().eq(y.keys())
                    && x.values().zip(y.values()).fold(true, |same, (x, y)| {
                        self.field(part, at, x, y, seen) && same
                    })
            }
            (Row { fields: x }, Row { fields: y }) => {
                x.keys().eq(y.keys())
                    && x.values().zip(y.values()).fold(true, |same, (x, y)| {
                        self.field(part, at, x, y, seen) && same
                    })
            }
            (Union { cases: x }, Union { cases: y }) => {
                x.keys().eq(y.keys()) && all(&mut x.values().copied().zip(y.values().copied()))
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
                p.len() == q.len()
                    && all(&mut p.iter().copied().zip(q.iter().copied()).chain([(*x, *y)]))
            }
            (Reference { kind: x }, Reference { kind: y }) => {
                let (x, inner) = reference(x);
                let (y, other) = reference(y);
                x == y
                    && match (inner, other) {
                        (Some(x), Some(y)) => all(&mut std::iter::once((x, y))),
                        _ => true,
                    }
            }
            _ => a == b,
        }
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
        for (id, pair) in zip(&self.old.relations, &self.new.relations) {
            // Another section names a relation that only one plan holds.
            let (Some(a), Some(b)) = pair else {
                self.note(Kind::Stored, "relation", Some(id.0));
                continue;
            };
            let at = id.0;
            self.same(Kind::Stored, "kind", at, &a.kind, &b.kind);
            self.same(Kind::Stored, "scope", at, a.scope, b.scope);
            self.same(Kind::Stored, "owner", at, a.owner_column, b.owner_column);
            self.same(Kind::Stored, "source", at, &a.source, &b.source);
            let (p, q) = (&a.policies, &b.policies);
            for (part, x, y) in [
                ("existence", p.existence, q.existence),
                ("floor", p.declared_floor, q.declared_floor),
                ("authorship", p.authorship, q.authorship),
                (
                    "represented principal",
                    p.represented_principal,
                    q.represented_principal,
                ),
                (
                    "authorized writers",
                    p.authorized_writers,
                    q.authorized_writers,
                ),
            ] {
                self.policies(part, at, x, y);
            }
            self.write_ceiling(at, (p, None), (q, None));
            self.skipped(at, a.allow_skip, b.allow_skip);
            for (field, pair) in zip(&a.fields, &b.fields) {
                // The marker of a request numbers its fields within the relation.
                let at = if fixed_response(self.old, id) {
                    id.0
                } else {
                    field.0
                };
                let (Some(x), Some(y)) = pair else {
                    self.note(Kind::Stored, "field", Some(at));
                    continue;
                };
                self.typed(Kind::Stored, "field type", at, &x.ty, &y.ty);
                self.same(
                    Kind::Stored,
                    "nested path",
                    at,
                    &x.nested_path,
                    &y.nested_path,
                );
                self.same(Kind::Stored, "storage", at, &x.storage, &y.storage);
                self.default(Kind::Stored, at, x.default, y.default);
                self.policies("floor", at, x.floor, y.floor);
                self.write_ceiling(at, (p, Some(x)), (q, Some(y)));
            }
            let indexes = |r: &RelationDef| -> Vec<_> {
                r.indexes
                    .iter()
                    .map(|(&id, def)| (id, index(def)))
                    .collect()
            };
            self.same(Kind::Stored, "index", at, indexes(a), indexes(b));
        }
        let (a, b) = (&self.old.interface, &self.new.interface);
        for (used, pair) in zip(a.field_scopes.iter(), b.field_scopes.iter()) {
            self.same(Kind::Stored, "scope", used.field.0, pair.0, pair.1);
        }
        for (id, pair) in zip(a.collection_defaults.iter(), b.collection_defaults.iter()) {
            self.same(Kind::Stored, "first rows", id.0, pair.0, pair.1);
        }
    }

    fn inputs(&mut self) {
        for (id, pair) in zip(&self.old.inputs, &self.new.inputs) {
            let (Some(a), Some(b)) = pair else {
                self.note(Kind::Interface, "input", Some(id.0));
                continue;
            };
            let at = id.0;
            self.types(Kind::Interface, "input", at, a.ty, b.ty);
            let same = match (&a.kind, &b.kind) {
                (InputKind::Query { parameters: x }, InputKind::Query { parameters: y }) => {
                    self.parameters(at, x, y)
                }
                (x, y) => x == y,
            };
            if !same || a.wish != b.wish || a.scope != b.scope {
                self.note(Kind::Interface, "input", Some(at));
            }
            self.default(Kind::Interface, at, a.default, b.default);
            self.policies("input", at, a.requires_integrity, b.requires_integrity);
        }
    }

    fn parameters(&mut self, at: u32, old: &[Parameter], new: &[Parameter]) -> bool {
        old.len() == new.len()
            && old.iter().zip(new).fold(true, |same, (x, y)| {
                self.same_type("parameter", at, x.ty, y.ty)
                    && x.id == y.id
                    && x.source == y.source
                    && same
            })
    }

    fn handlers(&mut self) {
        for (id, pair) in zip(&self.old.handlers, &self.new.handlers) {
            let (Some(a), Some(b)) = pair else {
                self.note(Kind::Interface, "handler", Some(id.0));
                continue;
            };
            let at = id.0;
            self.types(
                Kind::Interface,
                "event",
                at,
                a.argument_row_type,
                b.argument_row_type,
            );
            self.types(Kind::Interface, "result", at, a.result, b.result);
            self.same(
                Kind::Interface,
                "verb",
                at,
                a.exported_verb,
                b.exported_verb,
            );
            self.same(Kind::Interface, "bound to the page", at, a.bound, b.bound);
            let (x, y) = (Effects::new(a), Effects::new(b));
            self.same(Kind::Reads, "handler", at, x.reads, y.reads);
            self.same(Kind::Writers, "handler", at, x.writes, y.writes);
            self.same(Kind::Sends, "handler", at, x.sends, y.sends);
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
                self.policies(
                    "referenced data",
                    id.0,
                    x.map(|r| r.policy),
                    y.map(|r| r.policy),
                );
            }
        }
        let stricter = [Kind::IntegrityTightened, Kind::IntegrityRelaxed];
        let looser = [Kind::IntegrityRelaxed, Kind::IntegrityTightened];
        let number = |id: HandlerId| id.0;
        self.members(
            "gesture",
            &a.reviewed_writers,
            &b.reviewed_writers,
            number,
            stricter,
        );
        self.members(
            "owner only",
            &a.owner_handlers,
            &b.owner_handlers,
            number,
            stricter,
        );
        self.members(
            "sender role",
            &a.sender_handlers,
            &b.sender_handlers,
            number,
            looser,
        );
        let opened = [Kind::Interface; 2];
        self.members(
            "result",
            &a.opened_handlers,
            &b.opened_handlers,
            number,
            opened,
        );
    }

    fn requests(&mut self) {
        for (id, pair) in zip(&self.old.effects, &self.new.effects) {
            let (Some(a), Some(b)) = pair else {
                self.note(Kind::Sends, "request", Some(id.0));
                continue;
            };
            let at = id.0;
            self.same(Kind::Sends, "sink", at, &a.sink, &b.sink);
            self.same(Kind::Sends, "repeatable", at, a.repeatable, b.repeatable);
            self.same(Kind::Sends, "receiver", at, a.receiver, b.receiver);
            self.types(Kind::Sends, "response", at, a.response, b.response);
            let result = |plan: &ExecutablePlan, id: FunctionId| {
                let function = plan.functions.get(id.0 as usize)?;
                match plan.types.get(function.signature.0 as usize)? {
                    TypeDef::Signature { result, .. } => Some(*result),
                    _ => None,
                }
            };
            match (result(self.old, a.request), result(self.new, b.request)) {
                (Some(x), Some(y)) => self.types(Kind::Sends, "request type", at, x, y),
                (x, y) => self.same(Kind::Sends, "request type", at, x, y),
            }
        }
        for (id, pair) in zip(&self.old.rules, &self.new.rules) {
            let (Some(a), Some(b)) = pair else {
                self.note(Kind::Sends, "rule", Some(id.0));
                continue;
            };
            let at = id.0;
            if a.trigger != b.trigger
                || a.handler != b.handler
                || a.mode != b.mode
                || a.budget != b.budget
            {
                self.note(Kind::Sends, "rule", Some(at));
            }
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
            ) = (&a.principal, &b.principal)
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
                self.same(Kind::Writers, "rule", at, &a.principal, &b.principal);
            }
        }
        // An embedding request has no entry of its own, only its sink's name.
        let sinks = |plan: &'a ExecutablePlan| {
            let mut sinks = BTreeSet::new();
            for function in &plan.functions {
                operations(&function.body, &mut |op| {
                    if let Operation::Embedding { sink, .. } = op {
                        sinks.insert(sink.clone());
                    }
                });
            }
            sinks
        };
        if sinks(self.old) != sinks(self.new) {
            self.note(Kind::Sends, "embedding", None);
        }
        let (a, b) = (&self.old.interface, &self.new.interface);
        // A rule of a module policy can only add readers.
        for (_, pair) in zip(a.module_policies.iter(), b.module_policies.iter()) {
            if pair.0 != pair.1 {
                if pair.1.is_some() {
                    self.note(Kind::ConfidentialityRelaxed, "exchange rule", None);
                }
                if pair.0.is_some() {
                    self.note(Kind::ConfidentialityTightened, "exchange rule", None);
                }
            }
        }
    }

    fn queries(&mut self) {
        for (id, pair) in zip(&self.old.queries, &self.new.queries) {
            let (Some(a), Some(b)) = pair else {
                self.note(Kind::Reads, "query", Some(id.0));
                continue;
            };
            let at = id.0;
            self.same(Kind::Reads, "query", at, &a.inputs, &b.inputs);
            self.same(
                Kind::Reads,
                "viewer",
                at,
                a.viewer_dependent,
                b.viewer_dependent,
            );
            let skips = |query: &QueryDef| query.row_set_mode == RowSetMode::Skip;
            self.skipped(at, skips(a), skips(b));
        }
        for (id, (a, b)) in zip(&self.old.views, &self.new.views) {
            if let (Some(a), Some(b)) = (a, b) {
                self.floor(id.0, &a.label, &b.label);
            }
        }
    }

    // A view's label is a floor that the core joins to what the view reads.
    // `Dynamic` declares none.
    fn floor(&mut self, at: u32, old: &LabelExpr, new: &LabelExpr) {
        if let (LabelExpr::Declared { policy: a }, LabelExpr::Declared { policy: b }) = (old, new) {
            return self.policies("view", at, Some(*a), Some(*b));
        }
        let (a, b) = (Floor::new(self.old, old), Floor::new(self.new, new));
        self.policy("view", at, a.declared.as_ref(), b.declared.as_ref());
        if a.terms.iter().any(|term| !b.terms.contains(term)) {
            self.note(Kind::ConfidentialityRelaxed, "view", Some(at));
        }
        if b.terms.iter().any(|term| !a.terms.contains(term)) {
            self.note(Kind::ConfidentialityTightened, "view", Some(at));
        }
    }

    fn interface(&mut self) {
        let (a, b) = (&self.old.interface, &self.new.interface);
        for (id, pair) in zip(&a.outputs, &b.outputs) {
            let (Some(x), Some(y)) = pair else {
                self.note(Kind::Interface, "output", Some(id.0));
                continue;
            };
            let at = id.0;
            self.same(Kind::Interface, "output", at, &x.name, &y.name);
            for (_, pair) in zip(&x.fields, &y.fields) {
                let (Some(x), Some(y)) = pair else {
                    self.note(Kind::Interface, "output", Some(at));
                    continue;
                };
                self.same(Kind::Interface, "output", at, &x.name, &y.name);
                self.typed(Kind::Interface, "output", at, &x.ty, &y.ty);
            }
            self.floor(at, &x.label, &y.label);
        }
        for (id, pair) in zip(a.queries.iter(), b.queries.iter()) {
            let (Some(x), Some(y)) = pair else {
                self.note(Kind::Interface, "exported query", Some(id.0));
                continue;
            };
            let at = id.0;
            self.same(Kind::Interface, "exported query", at, &x.name, &y.name);
            self.types(
                Kind::Interface,
                "exported query",
                at,
                x.row_type,
                y.row_type,
            );
            if !self.parameters(at, &x.parameters, &y.parameters) {
                self.note(Kind::Interface, "exported query", Some(at));
            }
        }
        for (id, pair) in zip(&a.verbs, &b.verbs) {
            let (Some(x), Some(y)) = pair else {
                self.note(Kind::Interface, "verb", Some(id.0));
                continue;
            };
            let at = id.0;
            self.same(Kind::Interface, "verb", at, &x.name, &y.name);
            self.types(
                Kind::Interface,
                "verb",
                at,
                x.argument_row_type,
                y.argument_row_type,
            );
            self.types(Kind::Interface, "verb", at, x.result, y.result);
            self.policies("caller", at, x.caller_requirements, y.caller_requirements);
        }
        for (part, x, y) in [
            ("provided interface", &a.provides, &b.provides),
            ("required interface", &a.requires, &b.requires),
        ] {
            for (id, pair) in zip(x, y) {
                match pair {
                    (Some(x), Some(y)) => self.contract(part, id.0, x, y),
                    _ => self.note(Kind::Interface, part, Some(id.0)),
                }
            }
        }
        let number = |id: ViewId| id.0;
        let exported = [Kind::Interface; 2];
        self.members("sequence", &a.sequences, &b.sequences, number, exported);
        let skips = [Kind::ConfidentialityRelaxed, Kind::ConfidentialityTightened];
        self.members(
            "skipped rows",
            &a.listing_exports,
            &b.listing_exports,
            number,
            skips,
        );
        let rows = |id: RelationId| id.0;
        self.members(
            "skipped rows",
            &a.listing_relations,
            &b.listing_relations,
            rows,
            skips,
        );
        if a.delegate != b.delegate
            || a.presentations != b.presentations
            || a.text_exports != b.text_exports
            || a.text_contracts != b.text_contracts
        {
            self.note(Kind::Interface, "exports", None);
        }
    }

    fn contract(
        &mut self,
        part: &'static str,
        at: u32,
        old: &MinimumInterface,
        new: &MinimumInterface,
    ) {
        for (x, y) in [(&old.inputs, &new.inputs), (&old.outputs, &new.outputs)] {
            for (_, pair) in zip(x, y) {
                let (Some(x), Some(y)) = pair else {
                    self.note(Kind::Interface, part, Some(at));
                    continue;
                };
                self.same(Kind::Interface, part, at, &x.name, &y.name);
                self.typed(Kind::Interface, part, at, &x.ty, &y.ty);
            }
        }
        for (_, pair) in zip(&old.queries, &new.queries) {
            let (Some(x), Some(y)) = pair else {
                self.note(Kind::Interface, part, Some(at));
                continue;
            };
            self.same(Kind::Interface, part, at, &x.name, &y.name);
            self.types(Kind::Interface, part, at, x.row_type, y.row_type);
            if !self.parameters(at, &x.parameters, &y.parameters) {
                self.note(Kind::Interface, part, Some(at));
            }
        }
        for (_, pair) in zip(&old.verbs, &new.verbs) {
            let (Some(x), Some(y)) = pair else {
                self.note(Kind::Interface, part, Some(at));
                continue;
            };
            self.same(Kind::Interface, part, at, &x.name, &y.name);
            self.types(
                Kind::Interface,
                part,
                at,
                x.argument_row_type,
                y.argument_row_type,
            );
            self.types(Kind::Interface, part, at, x.result, y.result);
            self.policies("caller", at, x.caller_requirements, y.caller_requirements);
        }
        self.same(Kind::Interface, part, at, old.allow_skip, new.allow_skip);
    }

    fn page(&mut self) {
        for (id, (a, b)) in zip(&self.old.templates, &self.new.templates) {
            let (x, y) = (Page::new(a), Page::new(b));
            self.same(Kind::Sends, "page sink", id.0, x.sinks, y.sinks);
            self.same(Kind::Sends, "page event", id.0, x.events, y.events);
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
                self.note(Kind::Sends, "guest", Some(id.0));
            }
        }
    }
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

/// A handler's summary with each parameter replaced by the input bound to it.
#[derive(Default)]
struct Effects {
    reads: (
        ReadSummary,
        BTreeMap<InputId, PlanKeys<FieldId>>,
        PlanKeys<ContextValue>,
    ),
    writes: (
        PlanKeys<FieldUse>,
        PlanKeys<RelationId>,
        PlanKeys<RelationId>,
        BTreeMap<InputId, PlanKeys<FieldId>>,
    ),
    sends: (
        BTreeSet<EventTarget>,
        BTreeSet<InputId>,
        PlanKeys<EffectId>,
        PlanKeys<SubPlanUseId>,
    ),
}

impl Effects {
    fn new(handler: &HandlerDef) -> Self {
        let inputs = |fields: &PlanTable<ParameterId, PlanKeys<FieldId>>| {
            let bound = fields.iter().filter_map(|(parameter, fields)| {
                Some((*handler.state.get(parameter)?, fields.clone()))
            });
            bound.collect::<BTreeMap<_, _>>()
        };
        let effects = &handler.effects;
        let mut reads = effects.reads.clone();
        let through = inputs(&std::mem::take(&mut reads.through_parameters));
        let mut verbs = BTreeSet::new();
        let mut targets = BTreeSet::new();
        for target in &effects.sends {
            match target {
                EventTarget::VerbParameter { parameter } => {
                    verbs.extend(handler.state.get(parameter));
                }
                target => {
                    targets.insert(target.clone());
                }
            }
        }
        Self {
            reads: (reads, through, effects.context.clone()),
            writes: (
                effects.writes.clone(),
                effects.creates.clone(),
                effects.removes.clone(),
                inputs(&effects.writes_through_parameters),
            ),
            sends: (
                targets,
                verbs,
                effects.effects.clone(),
                effects.creates_instances.clone(),
            ),
        }
    }
}

/// The declared part of a label expression as one policy, and its other terms.
struct Floor<'a> {
    declared: Option<PolicyDef>,
    terms: Vec<&'a LabelExpr>,
}

impl<'a> Floor<'a> {
    fn new(plan: &ExecutablePlan, label: &'a LabelExpr) -> Self {
        let mut floor = Self {
            declared: None,
            terms: Vec::new(),
        };
        let mut pending = vec![label];
        while let Some(term) = pending.pop() {
            match term {
                LabelExpr::Join { terms } => pending.extend(terms),
                LabelExpr::Dynamic => {}
                LabelExpr::Declared { policy } => {
                    let next = &plan.policies[policy];
                    if let Some(all) = &mut floor.declared {
                        let clauses = next.confidentiality.clauses.iter().cloned();
                        all.confidentiality.clauses.extend(clauses);
                    } else {
                        floor.declared = Some(next.clone());
                    }
                }
                term => floor.terms.push(term),
            }
        }
        floor
    }
}

/// What a template can load, open, style, run or trigger.
#[derive(Default)]
struct Page<'a> {
    /// A count for each class of sink that shows more than text.
    sinks: BTreeMap<String, usize>,
    events: Vec<(&'a Text, &'a str, Option<HandlerId>, usize)>,
    guests: Vec<&'a GuestFrame>,
}

impl<'a> Page<'a> {
    fn new(template: Option<&'a PlanTemplate>) -> Self {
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
                sink => *page.sinks.entry(format!("{sink:?}")).or_default() += 1,
            }
        }
        let mut pending = vec![&template.root];
        while let Some(node) = pending.pop() {
            let events = match node {
                TemplateNode::Element {
                    children, events, ..
                }
                | TemplateNode::Component {
                    children, events, ..
                } => {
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
                _ => continue,
            };
            for (name, event) in events {
                use EventBindingTarget::*;
                let (target, handler, discloses) = match &event.target {
                    Handler { handler } => ("handler", Some(*handler), 0),
                    Reviewed {
                        handler, discloses, ..
                    } => ("reviewed", Some(*handler), discloses.len()),
                    VerbRef { .. } => ("verb", None, 0),
                    FieldRef { .. } => ("field", None, 0),
                };
                page.events.push((name, target, handler, discloses));
            }
        }
        page.events.sort();
        page
    }
}
