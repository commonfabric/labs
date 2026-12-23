//! A branch has its own environment and heap. References carry the reads
//! that selected them. The heap carries subsequent changes through aliases.

use super::*;

#[derive(Clone, Default)]
enum Kind {
    State,
    StateField(Rc<str>),
    Event(Option<Rc<str>>),
    Context(Option<Rc<str>>),
    #[default]
    Data,
}

/// Both null and undefined select the default of `??`, but they compare
/// differently under strict equality. An unknown value keeps both paths.
#[derive(Clone, Copy, Default, Eq, PartialEq)]
enum Presence {
    #[default]
    Unknown,
    Present,
    Null,
    Undefined,
}

impl Presence {
    fn strict_equality(self, other: Self) -> Option<bool> {
        use Presence::*;
        match (self, other) {
            (Unknown, _) | (_, Unknown) | (Present, Present) => None,
            _ => Some(self == other),
        }
    }
}

#[derive(Clone)]
pub(super) struct Value {
    kind: Kind,
    field: Option<Rc<str>>,
    pub(super) reads: Reads,
    pub(super) roots: Allocations,
    number: Option<f64>,
    presence: Presence,
    pub(super) truth: Option<bool>,
    pub(super) length: Option<usize>,
}

impl Default for Value {
    fn default() -> Self {
        Self {
            kind: Kind::Data,
            field: None,
            reads: Reads::new(),
            roots: Allocations::empty(),
            number: None,
            presence: Presence::Unknown,
            truth: None,
            length: None,
        }
    }
}

impl Value {
    pub(super) fn work(&self) -> usize {
        96 + 8 * (self.reads.len() + self.roots.ids.len())
    }

    /// Drops the facts that decide a test or the length of a loop.
    pub(super) fn forget(&mut self) {
        self.number = None;
        self.presence = Presence::Unknown;
        self.truth = None;
        self.length = None;
    }

    fn consume(mut self, path: &Path, file: &str, budget: &mut Budget) -> checked::Result<Reads> {
        path.heap.read(&self.roots, &mut self.reads, file, budget)?;
        Ok(self.reads)
    }

    fn combine(mut self, right: Self, op: &str) -> Self {
        self.reads.extend(right.reads);
        let mut result = Value {
            reads: self.reads,
            presence: Presence::Present,
            ..Default::default()
        };
        if matches!(op, "===" | "!==") {
            result.truth = self
                .presence
                .strict_equality(right.presence)
                .map(|equal| equal == (op == "==="));
        }
        if let (Some(x), Some(y)) = (self.number, right.number) {
            match op {
                "+" => result.number = Some(x + y),
                "-" => result.number = Some(x - y),
                "*" => result.number = Some(x * y),
                "<" => result.truth = Some(x < y),
                ">" => result.truth = Some(x > y),
                "<=" => result.truth = Some(x <= y),
                ">=" => result.truth = Some(x >= y),
                "===" => result.truth = Some(x == y),
                "!==" => result.truth = Some(x != y),
                _ => (),
            }
        }
        result
    }
}

impl Walk<'_> {
    pub(super) fn project(
        &mut self,
        path: &mut Path,
        file: &str,
        span: Span,
        base: &Value,
        place: Place,
        collection_target: bool,
    ) -> checked::Result<Value> {
        self.budget.charge(file, base.work())?;
        let mut result = Value {
            reads: base.reads.clone(),
            ..Default::default()
        };
        let name = match &place {
            Place::Field(n) => n.as_ref(),
            _ => "[]",
        };
        self.budget.charge(file, name.len())?;
        let input = match &base.kind {
            Kind::State => {
                let Place::Field(key) = &place else {
                    return Err(unsupported(file, span, "computed state field"));
                };
                result.field = Some(key.clone());
                let field = self
                    .fields
                    .get(name)
                    .ok_or_else(|| unsupported(file, span, "state field"))?;
                if !scalar(&field.ty) {
                    let roots = match path.state.get(name) {
                        Some(roots) => roots,
                        None => {
                            self.budget.charge(file, 64)?;
                            let roots = path.heap.external(file, self.budget)?;
                            path.state.entry(key.clone()).or_insert(roots)
                        }
                    };
                    self.budget.charge(file, 8 * roots.ids.len())?;
                    result.roots = roots.clone();
                }
                // A row mutation selects the relation without scanning it.
                // A Writable can be aliased and only `get` reads its value.
                if collection_target || matches!(field.ty, Ty::Writable(_)) {
                    None
                } else {
                    Some(Input::State(name.into()))
                }
            }
            Kind::Event(_) => {
                result.roots = path.heap.external(file, self.budget)?;
                Some(Input::Event(Some(name.into())))
            }
            Kind::Context(_) => {
                result.roots = path.heap.external(file, self.budget)?;
                Some(Input::Context(Some(name.into())))
            }
            Kind::StateField(_) => return Err(unsupported(file, span, "state binding")),
            Kind::Data => {
                result.field = base.field.clone();
                result.roots = path
                    .heap
                    .project(&base.roots, place.clone(), file, self.budget)?;
                // A record can have its own length or size field. A
                // collection count consumes its receiver and has no alias.
                if matches!(name, "length" | "size") && result.roots.ids.is_empty() {
                    result.roots = Allocations::empty();
                    path.heap
                        .read(&base.roots, &mut result.reads, file, self.budget)?;
                } else {
                    path.heap
                        .read(&result.roots, &mut result.reads, file, self.budget)?;
                }
                (!base.roots.all_local).then(|| Input::Projection(name.into()))
            }
        };
        if let Some(input) = input {
            result.reads.insert(self.observe(path, file, span, input)?);
        }
        Ok(result)
    }

    /// A scalar stored in an aggregate gets a leaf allocation so that
    /// projecting a sibling does not inherit that scalar's value trace.
    fn store(
        &mut self,
        path: &mut Path,
        file: &str,
        span: Span,
        owner: &Allocations,
        key: Place,
        value: &mut Value,
    ) -> checked::Result<()> {
        if !matches!(value.kind, Kind::Data) {
            return Err(unsupported(file, span, "embedded state binding"));
        }
        // Selection belongs to this edge. Attaching a reference cannot
        // change the child or any other container that points to it.
        if !value.reads.is_empty() || (value.roots.ids.is_empty() && value.roots.all_local) {
            let leaf = path.heap.fresh(file, self.budget)?;
            path.heap
                .store(owner, key.clone(), &leaf, file, self.budget)?;
            path.heap.write(&leaf, &value.reads, file, self.budget)?;
        }
        if !value.roots.ids.is_empty() || !value.roots.all_local {
            path.heap
                .store(owner, key, &value.roots, file, self.budget)?;
            let mut contents = Reads::new();
            path.heap
                .read(&value.roots, &mut contents, file, self.budget)?;
            if !contents.is_empty() {
                path.heap.write(owner, &contents, file, self.budget)?;
            }
        }
        Ok(())
    }

    fn effect(
        &mut self,
        file: &str,
        step: &Step,
        path: &mut Path,
        sites: &mut Map<(bool, Rc<str>), usize>,
    ) -> checked::Result<()> {
        let span = step.span;
        let (name, count, method) = match &step.op {
            Op::Write { field, .. } => (field, 1, false),
            Op::Method { name, count, .. } => (name, *count, true),
            _ => unreachable!(),
        };
        self.budget.charge(file, 128 + count * 96)?;
        let mut args = vec![];
        for _ in 0..count {
            args.push(path.pop(file, span)?)
        }
        let mut owner = path.pop(file, span)?;
        let direct = matches!(owner.kind, Kind::State);
        if direct && method {
            return Err(unsupported(file, span, "computed state destination"));
        }
        self.budget.charge(file, owner.work())?;
        let mut destination = owner.reads.clone();
        let mut value = Reads::new();
        let mut escapes = direct;
        let key = match name.as_ref() {
            _ if !method => Place::Field(name.clone()),
            "push" | "add" => Place::Element,
            name if changes_array(name) => Place::Element,
            _ => Place::Unknown,
        };
        let taken = if matches!(name.as_ref(), "pop" | "shift" | "splice") {
            Some(self.project(path, file, span, &owner, Place::Element, false)?)
        } else {
            None
        };
        for (i, mut arg) in args.into_iter().enumerate() {
            let selector = method
                && (matches!(name.as_ref(), "remove" | "moveAfter" | "delete")
                    || (matches!(name.as_ref(), "index" | "set") && i > 0));
            if direct
                && self
                    .fields
                    .get(name.as_ref())
                    .is_some_and(|f| !scalar(&f.ty))
            {
                self.budget.charge(file, 64)?;
                let staged = path
                    .heap
                    .snapshot(&arg.roots, &arg.reads, file, self.budget)?;
                path.state.insert(name.clone(), staged);
            } else if !direct
                && !selector
                && match name.as_ref() {
                    "push" | "unshift" => true,
                    // The last argument comes first.
                    "splice" => i + 2 < count,
                    "fill" => i + 1 == count,
                    _ => i == 0,
                }
            {
                self.store(path, file, span, &owner.roots, key.clone(), &mut arg)?;
            }
            let inputs = arg.consume(path, file, self.budget)?;
            self.budget.charge(file, 8 * inputs.len())?;
            // A position decides which elements remain and where they are.
            if method && (changes_array(name) || name.as_ref() == "index") && !inputs.is_empty() {
                let mut moved = Value {
                    reads: inputs.clone(),
                    ..Default::default()
                };
                self.store(path, file, span, &owner.roots, key.clone(), &mut moved)?;
            }
            if selector {
                destination.extend(inputs)
            } else {
                value.extend(inputs)
            }
        }
        if !direct {
            self.budget.charge(
                file,
                8 * (destination.len() + value.len() + path.control.len()),
            )?;
            let inputs = destination
                .iter()
                .chain(&value)
                .chain(&path.control)
                .copied()
                .collect();
            let affected = path.heap.write(&owner.roots, &inputs, file, self.budget)?;
            escapes = affected.escapes();
            if escapes
                && method
                && owner.field.is_none()
                && let Some(id) = path.heap.external_owner(&affected, file, self.budget)?
            {
                self.budget.charge(file, path.state.len())?;
                owner.field = path
                    .state
                    .iter()
                    .find_map(|(name, roots)| roots.ids.contains(&id).then(|| name.clone()));
            }
            self.budget
                .charge(file, path.work() + 8 * (affected.ids.len() + inputs.len()))?;
            let origin = self.origin(file, span)?;
            self.report.mutations.push(Mutation {
                origin,
                choices: path.choices.clone(),
                affected: affected.ids.iter().copied().collect(),
                escapes,
                inputs: inputs.into_iter().collect(),
            });
            // An alias can change the iterable while a loop is active.
            self.budget.charge(
                file,
                path.env.len()
                    + path.stack.len()
                    + path.callers.iter().map(Map::len).sum::<usize>(),
            )?;
            for v in path
                .env
                .values_mut()
                .chain(path.stack.iter_mut())
                .chain(path.callers.iter_mut().flat_map(Map::values_mut))
            {
                if v.length.is_some() && !affected.ids.is_disjoint(&v.roots.ids) {
                    v.length = None;
                }
            }
        }
        if escapes {
            let name = if method {
                owner.field.as_ref().unwrap_or(name)
            } else {
                name
            };
            let key = (!direct, name.clone());
            let site = match sites.get(&key) {
                Some(i) => *i,
                None => {
                    let id = self.site(file, span, name, !direct)?;
                    sites.insert(key, id);
                    id
                }
            };
            self.stage(path, site, value, destination)?;
        }
        if method {
            if matches!(name.as_ref(), "add" | "reverse" | "fill" | "sort")
                || (name.as_ref() == "set" && count == 2)
            {
                owner.length = None;
                path.stack.push(owner);
            } else {
                let mut result = taken.unwrap_or_default();
                if name.as_ref() == "splice" {
                    let roots = path.heap.fresh(file, self.budget)?;
                    self.store(path, file, span, &roots, Place::Element, &mut result)?;
                    result = Value {
                        roots,
                        presence: Presence::Present,
                        ..Default::default()
                    };
                }
                if matches!(
                    name.as_ref(),
                    "push" | "delete" | "pop" | "shift" | "unshift" | "splice"
                ) {
                    path.heap
                        .read(&owner.roots, &mut result.reads, file, self.budget)?;
                }
                path.stack.push(result);
            }
        }
        Ok(())
    }

    pub(super) fn value(
        &mut self,
        file: &str,
        step: &Step,
        path: &mut Path,
        sites: &mut Map<(bool, Rc<str>), usize>,
        next: Option<&Step>,
    ) -> checked::Result<()> {
        let span = step.span;
        let mut v = Value::default();
        let collection_target = matches!(
            next,
            Some(Step {
                op: Op::CollectionTarget,
                ..
            })
        );
        match &step.op {
            Op::CollectionTarget => return Ok(()),
            Op::State => v.kind = Kind::State,
            Op::StateField(name) => {
                if self
                    .fields
                    .get(name.as_ref())
                    .is_some_and(|field| scalar(&field.ty))
                {
                    let state = Value {
                        kind: Kind::State,
                        ..Default::default()
                    };
                    v =
                        self.project(path, file, span, &state, Place::Field(name.clone()), false)?;
                } else {
                    v.kind = Kind::StateField(name.clone());
                }
            }
            Op::Event(name) => v.kind = Kind::Event(name.clone()),
            Op::Context(name) => v.kind = Kind::Context(name.clone()),
            Op::Constant(n) => {
                v.number = *n;
                v.presence = Presence::Present;
            }
            Op::Bool(b) => {
                v.presence = Presence::Present;
                v.truth = Some(*b);
            }
            Op::Absent | Op::Null => {
                v.presence = if matches!(step.op, Op::Null) {
                    Presence::Null
                } else {
                    Presence::Undefined
                };
                v.truth = Some(false);
            }
            Op::Present => {
                let operand = path.pop(file, span)?;
                v.presence = Presence::Present;
                // A known false boolean and the number zero are both present.
                v.truth = match operand.presence {
                    Presence::Null | Presence::Undefined => Some(false),
                    Presence::Present => Some(true),
                    Presence::Unknown => None,
                };
                v.reads = operand.reads;
            }
            Op::Membership => {
                v.presence = Presence::Present;
                let obj = path
                    .stack
                    .last()
                    .ok_or_else(|| unsupported(file, span, "missing collection"))?;
                self.budget.charge(file, obj.work())?;
                v.reads = obj.reads.clone();
                path.heap
                    .read(&obj.roots, &mut v.reads, file, self.budget)?;
                v.truth = obj.length.map(|n| n > 0);
                v.reads
                    .insert(self.observe(path, file, span, Input::Membership)?);
            }
            Op::SelectItem { find } => {
                let mut inputs = path.pop(file, span)?.consume(path, file, self.budget)?;
                let element = path.pop(file, span)?;
                if *find {
                    inputs.insert(self.observe(path, file, span, Input::Order)?);
                    v = element;
                } else {
                    v.presence = Presence::Present;
                }
                self.budget.charge(file, 16 * inputs.len())?;
                path.control.extend(&inputs);
                v.reads.extend(inputs);
            }
            Op::Load(key) => {
                let bound = path
                    .env
                    .get(key)
                    .ok_or_else(|| unsupported(file, span, "unbound capture"))?;
                self.budget.charge(file, bound.work())?;
                v = bound.clone();
                if let Kind::StateField(name) = &v.kind {
                    let state = Value {
                        kind: Kind::State,
                        ..Default::default()
                    };
                    v = self.project(
                        path,
                        file,
                        span,
                        &state,
                        Place::Field(name.clone()),
                        collection_target,
                    )?;
                }
                if let Kind::Event(name) | Kind::Context(name) = &v.kind
                    && (name.is_some() || !matches!(next, Some(Step { op: Op::Get(_), .. })))
                {
                    self.budget
                        .charge(file, name.as_ref().map_or(0, |s| s.len()))?;
                    let name = name.as_ref().map(|n| n.to_string());
                    let input = if matches!(v.kind, Kind::Event(_)) {
                        Input::Event(name)
                    } else {
                        Input::Context(name)
                    };
                    let id = self.observe(path, file, span, input)?;
                    v.reads.insert(id);
                    v.kind = Kind::Data;
                    v.roots = path.heap.external(file, self.budget)?;
                }
            }
            Op::Bind(key) => {
                self.budget.charge(file, 48 + key.0.len())?;
                let value = path.pop(file, span)?;
                path.env.insert(key.clone(), value);
                return Ok(());
            }
            Op::Discard => {
                path.pop(file, span)?;
                return Ok(());
            }
            Op::Copy => {
                let first = path
                    .stack
                    .last()
                    .ok_or_else(|| unsupported(file, span, "missing operand"))?;
                self.budget.charge(file, first.work())?;
                v = first.clone();
            }
            Op::Get(at) => {
                let obj = path.pop(file, span)?;
                v = self.project(path, file, span, &obj, at.clone(), collection_target)?;
            }
            Op::Index(at) => {
                let index = path.pop(file, span)?;
                self.budget.charge(file, index.work())?;
                let obj = path.pop(file, span)?;
                v = self.project(path, file, span, &obj, at.clone(), collection_target)?;
                v.reads.extend(index.reads);
            }
            Op::Aggregate(keys) => {
                v.presence = Presence::Present;
                v.roots = path.heap.fresh(file, self.budget)?;
                if keys.iter().all(|k| *k == Place::Element) {
                    v.length = Some(keys.len());
                }
                for key in keys.iter().rev() {
                    let mut item = path.pop(file, span)?;
                    self.store(path, file, span, &v.roots, key.clone(), &mut item)?;
                }
            }
            Op::Combine(op) => {
                let right = path.pop(file, span)?;
                let left = path.pop(file, span)?;
                self.budget.charge(file, right.work())?;
                v = left.combine(right, op);
            }
            Op::Scalar(count) => {
                v.presence = Presence::Present;
                for _ in 0..*count {
                    let inputs = path.pop(file, span)?.consume(path, file, self.budget)?;
                    self.budget.charge(file, 8 * inputs.len())?;
                    v.reads.extend(inputs);
                }
            }
            Op::Method {
                name,
                count,
                effect: false,
            } => {
                for _ in 0..*count {
                    let inputs = path.pop(file, span)?.consume(path, file, self.budget)?;
                    self.budget.charge(file, 8 * inputs.len())?;
                    v.reads.extend(inputs);
                }
                let mut obj = path.pop(file, span)?;
                if matches!(name.as_ref(), "at" | "get") {
                    if name.as_ref() == "get"
                        && *count == 0
                        && let Some(field) = &obj.field
                        && self
                            .fields
                            .get(field.as_ref())
                            .is_some_and(|f| matches!(f.ty, Ty::Writable(_)))
                    {
                        self.budget.charge(file, field.len())?;
                        obj.reads.insert(self.observe(
                            path,
                            file,
                            span,
                            Input::State(field.to_string()),
                        )?);
                    }
                    let mut member = self.project(path, file, span, &obj, Place::Element, false)?;
                    self.budget.charge(file, v.work())?;
                    member.reads.extend(v.reads);
                    v = member;
                } else {
                    let inputs = obj.consume(path, file, self.budget)?;
                    self.budget.charge(file, 8 * inputs.len())?;
                    v.reads.extend(inputs);
                }
            }
            Op::Write { .. } | Op::Method { .. } => return self.effect(file, step, path, sites),
            _ => unreachable!(),
        }
        path.stack.push(v);
        Ok(())
    }
}
