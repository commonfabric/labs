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
                x.keys().eq(y.keys()) && self.fields(part, at, x.values().zip(y.values()), seen)
            }
            (Row { fields: x }, Row { fields: y }) => {
                x.keys().eq(y.keys()) && self.fields(part, at, x.values().zip(y.values()), seen)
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

    fn fields<'b>(
        &mut self,
        part: &'static str,
        at: u32,
        pairs: impl Iterator<Item = (&'b FieldType, &'b FieldType)>,
        seen: &mut Seen,
    ) -> bool {
        // Every pair is visited here too.
        pairs.fold(true, |same, (x, y)| {
            self.field(part, at, x, y, seen) && same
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
            // The marker of a request numbers its fields within the relation.
            let fixed = fixed_response(self.old, RelationId(at));
            let number = |id: &FieldId| if fixed { at } else { id.0 };
            for (at, x, y) in self.both(Kind::Stored, "field", number, &a.fields, &b.fields) {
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
        let (old, new) = (&self.old.inputs, &self.new.inputs);
        for (at, a, b) in self.both(Kind::Interface, "input", |id| id.0, old, new) {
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
        let (old, new) = (&self.old.handlers, &self.new.handlers);
        for (at, a, b) in self.both(Kind::Interface, "handler", |id| id.0, old, new) {
            let (x, y) = (a.argument_row_type, b.argument_row_type);
            self.types(Kind::Interface, "event", at, x, y);
            self.types(Kind::Interface, "result", at, a.result, b.result);
            let (x, y) = (a.exported_verb, b.exported_verb);
            self.same(Kind::Interface, "verb", at, x, y);
            self.same(Kind::Interface, "bound to the page", at, a.bound, b.bound);
            let (x, y) = (effects(a), effects(b));
            if x.reads != y.reads || x.context != y.context {
                self.note(Kind::Reads, "handler", Some(at));
            }
            if x.writes != y.writes
                || x.writes_through_parameters != y.writes_through_parameters
                || x.creates != y.creates
                || x.removes != y.removes
            {
                self.note(Kind::Writers, "handler", Some(at));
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
            for (_, pair) in zip(x.unwrap_or(&none).iter(), y.unwrap_or(&none).iter()) {
                let (x, y) = (pair.0.map(|r| r.policy), pair.1.map(|r| r.policy));
                self.policies("referenced data", id.0, x, y);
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
    }

    fn requests(&mut self) {
        let (old, new) = (&self.old.effects, &self.new.effects);
        for (at, a, b) in self.both(Kind::Sends, "request", |id| id.0, old, new) {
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
        let (old, new) = (&self.old.rules, &self.new.rules);
        for (at, a, b) in self.both(Kind::Sends, "rule", |id| id.0, old, new) {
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
                function.body.operations(&mut |op| {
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
        // A rule of a module policy, or a transformation that one names, can
        // only release more.
        let policies = zip(a.module_policies.iter(), b.module_policies.iter());
        let mut pairs: Vec<_> = policies
            .into_values()
            .filter(|(x, y)| x != y)
            .map(|(x, y)| (x.is_some(), y.is_some()))
            .collect();
        let transformations = |interface: &InterfaceDef| -> Vec<Transformation> {
            interface.transformations.values().cloned().collect()
        };
        let (x, y) = (transformations(a), transformations(b));
        pairs.push((
            x.iter().any(|t| !y.contains(t)),
            y.iter().any(|t| !x.contains(t)),
        ));
        for (gone, added) in pairs {
            if added {
                self.note(Kind::ConfidentialityRelaxed, "exchange rule", None);
            }
            if gone {
                self.note(Kind::ConfidentialityTightened, "exchange rule", None);
            }
        }
    }

    fn queries(&mut self) {
        let (old, new) = (&self.old.queries, &self.new.queries);
        for (at, a, b) in self.both(Kind::Reads, "query", |id| id.0, old, new) {
            self.same(Kind::Reads, "query", at, &a.inputs, &b.inputs);
            let (x, y) = (a.viewer_dependent, b.viewer_dependent);
            self.same(Kind::Reads, "viewer", at, x, y);
            let skips = |plan: &ExecutablePlan, query: &QueryDef| {
                query.row_set_mode == RowSetMode::Skip
                    || plan.interface.listing_reads.contains_key(&QueryId(at))
            };
            self.skipped(at, skips(self.old, a), skips(self.new, b));
        }
        let (old, new) = (&self.old.sub_plans, &self.new.sub_plans);
        for (at, a, b) in self.both(Kind::Reads, "embedded pattern", |id| id.0, old, new) {
            let bound = |sub: &SubPlanUse| -> BTreeMap<InputId, Binding> {
                let bindings = sub.bindings.iter();
                bindings.map(|(&id, value)| (id, binding(value))).collect()
            };
            if a.target != b.target || a.mode != b.mode || bound(a) != bound(b) {
                self.note(Kind::Reads, "embedded pattern", Some(at));
            }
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
        let part = "output";
        for (at, x, y) in self.both(Kind::Interface, part, |id| id.0, &a.outputs, &b.outputs) {
            self.same(Kind::Interface, part, at, &x.name, &y.name);
            for (_, x, y) in self.both(Kind::Interface, part, |_| at, &x.fields, &y.fields) {
                self.same(Kind::Interface, part, at, &x.name, &y.name);
                self.typed(Kind::Interface, part, at, &x.ty, &y.ty);
            }
            self.floor(at, &x.label, &y.label);
        }
        let part = "exported query";
        let (x, y) = (a.queries.iter(), b.queries.iter());
        for (at, x, y) in self.both(Kind::Interface, part, |id| id.0, x, y) {
            let x = (&x.name, &*x.parameters, x.row_type);
            self.query(part, at, x, (&y.name, &y.parameters, y.row_type));
        }
        for (at, x, y) in self.both(Kind::Interface, "verb", |id| id.0, &a.verbs, &b.verbs) {
            let x = (
                &x.name,
                x.argument_row_type,
                x.result,
                x.caller_requirements,
            );
            let y = (
                &y.name,
                y.argument_row_type,
                y.result,
                y.caller_requirements,
            );
            self.verb("verb", at, x, y);
        }
        for (part, x, y) in [
            ("provided interface", &a.provides, &b.provides),
            ("required interface", &a.requires, &b.requires),
        ] {
            for (at, x, y) in self.both(Kind::Interface, part, |id| id.0, x, y) {
                self.contract(part, at, x, y);
            }
        }
        let exported = [Kind::Interface; 2];
        self.members("sequence", &a.sequences, &b.sequences, |id| id.0, exported);
        let skips = [Kind::ConfidentialityRelaxed, Kind::ConfidentialityTightened];
        let (x, y) = (&a.listing_exports, &b.listing_exports);
        self.members("skipped rows", x, y, |id| id.0, skips);
        let (x, y) = (&a.listing_relations, &b.listing_relations);
        self.members("skipped rows", x, y, |id| id.0, skips);
        if a.delegate != b.delegate
            || a.presentations != b.presentations
            || a.text_exports != b.text_exports
            || a.text_contracts != b.text_contracts
        {
            self.note(Kind::Interface, "exports", None);
        }
    }

    fn query(
        &mut self,
        part: &'static str,
        at: u32,
        old: (&ExportName, &[Parameter], TypeId),
        new: (&ExportName, &[Parameter], TypeId),
    ) {
        self.same(Kind::Interface, part, at, old.0, new.0);
        if !self.parameters(at, old.1, new.1) {
            self.note(Kind::Interface, part, Some(at));
        }
        self.types(Kind::Interface, part, at, old.2, new.2);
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

    fn contract(
        &mut self,
        part: &'static str,
        at: u32,
        old: &MinimumInterface,
        new: &MinimumInterface,
    ) {
        for (x, y) in [(&old.inputs, &new.inputs), (&old.outputs, &new.outputs)] {
            for (_, x, y) in self.both(Kind::Interface, part, |_| at, x, y) {
                self.same(Kind::Interface, part, at, &x.name, &y.name);
                self.typed(Kind::Interface, part, at, &x.ty, &y.ty);
            }
        }
        for (_, x, y) in self.both(Kind::Interface, part, |_| at, &old.queries, &new.queries) {
            let x = (&x.name, &*x.parameters, x.row_type);
            self.query(part, at, x, (&y.name, &y.parameters, y.row_type));
        }
        for (_, x, y) in self.both(Kind::Interface, part, |_| at, &old.verbs, &new.verbs) {
            let signature = |verb: &ContractVerb| (verb.argument_row_type, verb.result);
            let ((p, r), (q, s)) = (signature(x), signature(y));
            let x = (&x.name, p, r, x.caller_requirements);
            self.verb(part, at, x, (&y.name, q, s, y.caller_requirements));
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

// What a parent hands to a child, without the positions of constants, functions
// and parameters. A literal and a computed value count as code.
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
        Binding::Query { query, captured } => Binding::Query {
            query: *query,
            captured: ordered(captured),
        },
        Binding::Verb { handler, state } => Binding::Verb {
            handler: *handler,
            state: ordered(state),
        },
        value => value.clone(),
    }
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
