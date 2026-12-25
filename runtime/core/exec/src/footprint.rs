//! Compares what two events can read and change.

use crate::World;
use commonfabric_core_ir::plan::*;

/// The stored values of its space that an event can read and change. They come
/// from the effects that the plan declares for the handler, and the verifier
/// has checked those against its code. What the commit starts afterwards, such
/// as an event of a `once` call, is not among them.
#[derive(Debug)]
pub(crate) struct Footprint {
    instance: Vec<u8>,
    plan: PlanHash,
    reads: Uses,
    writes: Uses,

    /// Whether the event asks for an effect outside of the server.
    requests: bool,
}

/// The values that an event uses in one way.
#[derive(Debug, Default)]
struct Uses {
    /// The relations of its instance whose set or order of rows it uses.
    rows: PlanKeys<RelationId>,

    /// The fields of its instance, in any row.
    fields: PlanKeys<FieldUse>,

    /// Whether it uses values that can belong to another instance.
    elsewhere: bool,
}

/// How the page of an instance binds the state of its handlers.
pub(crate) struct Bound<'a> {
    pub world: &'a World,

    /// Whether the page knows every value that the handler gets. Without some
    /// of them it leaves the lookup to the server.
    pub known: bool,
}

impl Bound<'_> {
    /// The field of the instance's state that holds the value of an input.
    fn column(&self, input: InputId) -> Option<FieldUse> {
        let (row, field) = self.world.inputs.get(&input)?;
        Some(FieldUse {
            relation: row.relation,
            field: *field,
        })
    }
}

/// The type of the row that an input refers to.
fn row_type(plan: &ExecutablePlan, input: InputId) -> Option<TypeId> {
    match plan.types.get(plan.inputs.get(&input)?.ty.0 as usize)? {
        TypeDef::Reference {
            kind:
                RefKind::RowRef { row_type }
                | RefKind::FieldRef { row_type, .. }
                | RefKind::Writable { row_type, .. },
        } => Some(*row_type),
        _ => None,
    }
}

impl Uses {
    fn is_empty(&self) -> bool {
        self.rows.is_empty() && self.fields.is_empty() && !self.elsewhere
    }

    /// Adds everything that a relation holds.
    fn relation(&mut self, plan: &ExecutablePlan, id: RelationId) {
        self.rows.insert(id);
        let fields = plan.relations.get(&id).into_iter();
        self.fields.extend(
            fields
                .flat_map(|def| def.fields.keys())
                .map(|&field| FieldUse {
                    relation: id,
                    field,
                }),
        );
    }

    /// Adds fields of the row that an input refers to. The type of the input
    /// tells which relations can hold the row.
    fn through(
        &mut self,
        plan: &ExecutablePlan,
        bound: &Bound,
        input: InputId,
        fields: &PlanKeys<FieldId>,
    ) -> Option<()> {
        let def = plan.inputs.get(&input)?;
        if def.wish.is_some() {
            return self.input(plan, bound, input);
        }
        let row = row_type(plan, input)?;
        for (&relation, def) in &plan.relations {
            if def.row_type == row {
                let used = fields.iter().map(|&field| FieldUse { relation, field });
                self.fields.extend(used);
            }
        }
        // Only the server binds an input to the state of another instance.
        self.elsewhere |= !bound.known && !bound.world.inputs.contains_key(&input);
        Some(())
    }

    /// Adds the value of an input.
    fn input(&mut self, plan: &ExecutablePlan, bound: &Bound, input: InputId) -> Option<()> {
        match &plan.inputs.get(&input)?.wish {
            // A wish for a value of the person's home reads another space.
            Some(wish) => self.elsewhere |= wish.source == WishSource::Space,
            None => {
                self.fields.insert(bound.column(input)?);
            }
        }
        Some(())
    }

    /// Whether both use the same value. `same` states that the two events have
    /// the same instance.
    fn meets(&self, other: &Self, same: bool) -> bool {
        if self.is_empty() || other.is_empty() {
            return false;
        }
        if !same {
            return self.elsewhere || other.elsewhere;
        }
        self.elsewhere && other.elsewhere
            || self.rows.iter().any(|id| other.rows.contains(id))
            || self.fields.iter().any(|field| other.fields.contains(field))
    }
}

impl Footprint {
    /// The footprint of an event that only sets these fields.
    pub fn of_fields(
        plan: PlanHash,
        instance: &[u8],
        fields: impl IntoIterator<Item = FieldUse>,
    ) -> Self {
        let mut writes = Uses::default();
        writes.fields.extend(fields);
        Self {
            instance: instance.to_vec(),
            plan,
            reads: Uses::default(),
            writes,
            requests: false,
        }
    }

    /// The footprint of an event that runs `handler`, or `None` if the plan
    /// does not state everything that the event can read and change.
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    pub fn of_handler(
        plan: &ExecutablePlan,
        hash: PlanHash,
        instance: &[u8],
        handler: HandlerId,
        bound: &Bound,
    ) -> Option<Self> {
        let def = plan.handlers.get(&handler)?;
        let effects = &def.effects;
        if !effects.sends.is_empty() || !effects.creates_instances.is_empty() {
            return None;
        }
        let mut writes = Uses::default();
        for &relation in &effects.removes {
            writes.relation(plan, relation);
        }
        writes.fields.extend(effects.writes.iter().cloned());
        for (parameter, fields) in &effects.writes_through_parameters {
            writes.through(plan, bound, *def.state.get(parameter)?, fields)?;
        }
        if writes
            .fields
            .iter()
            .any(|field| governs(plan, bound, field))
        {
            return None;
        }
        for &relation in &effects.creates {
            writes.relation(plan, relation);
        }

        let mut reads = Uses {
            elsewhere: plan.interface.member_requirements.contains_key(&handler),
            ..Default::default()
        };
        reads.rows.extend(effects.reads.relations.iter().copied());
        reads.fields.extend(effects.reads.fields.iter().cloned());
        for (parameter, fields) in &effects.reads.through_parameters {
            reads.through(plan, bound, *def.state.get(parameter)?, fields)?;
        }
        // The uses of a reference to a row are declared. Every other input is
        // read as a whole.
        for &input in def.state.values().chain(&effects.reads.inputs) {
            if row_type(plan, input).is_none() {
                reads.input(plan, bound, input)?;
            }
        }
        let mut functions = vec![def.function];
        let mut pending = effects.reads.queries.iter().copied().collect::<Vec<_>>();
        let mut seen = PlanKeys::new();
        while let Some(id) = pending.pop() {
            if !seen.insert(id) {
                continue;
            }
            let query = plan.queries.get(&id)?;
            functions.extend(query.dependencies(plan).functions);
            for input in &query.inputs {
                use ViewInput::*;
                match input {
                    Relation { relation } | NextExpiry { relation } => {
                        reads.relation(plan, *relation)
                    }
                    ThroughField { field, target } => {
                        reads.fields.insert(field.clone());
                        reads.relation(plan, *target);
                    }
                    Override { field } => {
                        reads.fields.insert(field.clone());
                    }
                    Binding { input } => match &plan.inputs.get(input)?.kind {
                        InputKind::Reference { reads: fields, .. }
                            if row_type(plan, *input).is_some() =>
                        {
                            reads.through(plan, bound, *input, fields)?
                        }
                        _ => reads.input(plan, bound, *input)?,
                    },
                    Members { .. } | MirrorPosition { .. } => reads.elsewhere = true,
                    View { view } => pending.push(plan.views.get(view)?.query),
                    BindingRelation { .. } => return None,
                    PolicyPosition | GrantPosition | Viewer | CurrentDate | TimeBucket { .. } => {}
                }
            }
        }
        reads.elsewhere |= reads_exports(plan, functions)?;
        Some(Self {
            instance: instance.to_vec(),
            plan: hash,
            reads,
            writes,
            requests: !effects.effects.is_empty(),
        })
    }

    /// Whether the two events of one space give the same result in either
    /// order.
    pub fn independent(&self, other: &Self) -> bool {
        let same = self.instance == other.instance;
        if same && self.plan != other.plan || self.requests && other.requests {
            return false;
        }
        !self.writes.meets(&other.writes, same)
            && !self.writes.meets(&other.reads, same)
            && !self.reads.meets(&other.writes, same)
    }
}

/// Whether a function reads what another instance exports, itself or through a
/// function that it calls. The declared effects do not state such a read.
fn reads_exports(plan: &ExecutablePlan, mut pending: Vec<FunctionId>) -> Option<bool> {
    let mut seen = PlanKeys::new();
    while let Some(id) = pending.pop() {
        if !seen.insert(id) {
            continue;
        }
        let function = plan.functions.get(id.0 as usize)?;
        let exported = |op: &Operation| matches!(op, Operation::Library { op, .. } if op.member_parts().is_some());
        if function.body.contains_op(exported) {
            return Some(true);
        }
        pending.extend(&function.calls);
    }
    Some(false)
}

/// Whether a policy of the plan names the value of `field`. A change of it can
/// change who may read or write other values.
fn governs(plan: &ExecutablePlan, bound: &Bound, field: &FieldUse) -> bool {
    let names = |parameter: &AtomParameter| names(bound, parameter, field);
    let atom = |atom: &PolicyAtom| {
        let evidence = atom.evidence.values();
        atom.parameters.iter().any(names)
            || atom.guards.values().any(names)
            || evidence.flat_map(|e| e.bindings.values()).any(names)
    };
    let owned = plan.relations.get(&field.relation);
    owned.is_some_and(|def| def.owner_column == Some(field.field))
        || plan.policies.values().any(|policy| {
            let writers = policy.authorized_writers.iter();
            let clauses = writers.chain([&policy.confidentiality]);
            let mut single = policy
                .authorship
                .iter()
                .chain(&policy.represented_principal);
            single.any(atom)
                || integrity(&policy.integrity, &atom)
                || clauses
                    .flat_map(|all| &all.clauses)
                    .flat_map(|clause| &clause.alternatives)
                    .any(atom)
        })
}

fn names(bound: &Bound, parameter: &AtomParameter, field: &FieldUse) -> bool {
    match parameter {
        AtomParameter::Field { field: named } => named == field,
        AtomParameter::Input { input } => bound.column(*input).as_ref() == Some(field),
        AtomParameter::Tuple { values } => values.iter().any(|value| names(bound, value, field)),
        _ => false,
    }
}

fn integrity(expression: &IntegrityExpr, matches: &dyn Fn(&PolicyAtom) -> bool) -> bool {
    match expression {
        IntegrityExpr::None => false,
        IntegrityExpr::Atom { atom } => matches(atom),
        IntegrityExpr::All { terms } | IntegrityExpr::Any { terms } => {
            terms.iter().any(|term| integrity(term, matches))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::RowKey;
    use commonfabric_core_compiler::{
        CompileRequest, CompileResponse, LockMode, PlanLock, compile_in_process,
    };
    use commonfabric_core_ir::identity::Id;

    const SOURCE: &str = include_str!("../tests/fixtures/footprint/main.tsx");

    struct Fixture {
        plan: ExecutablePlan,
        lock: PlanLock,
        world: World,
    }

    impl Fixture {
        /// Binds every state input to the only row of its relation.
        fn new() -> Self {
            let response = compile_in_process(&CompileRequest {
                entry: "main.tsx".into(),
                modules: [("main.tsx".into(), SOURCE.into())].into(),
                lock: None,
                edits: Default::default(),
                lock_mode: LockMode::Init,
                limits: Default::default(),
            });
            let CompileResponse::Analyzed {
                executable: Some(compiled),
                ..
            } = response
            else {
                panic!("{response:?}")
            };
            let plan = decode_executable(&compiled.plan_bytes).unwrap();
            let mut world = World::default();
            for (&input, def) in &plan.inputs {
                let TypeDef::Reference {
                    kind: RefKind::Writable { row_type, field },
                } = plan.types[def.ty.0 as usize]
                else {
                    continue;
                };
                let mut relations = plan.relations.iter();
                let (&relation, _) = relations.find(|(_, r)| r.row_type == row_type).unwrap();
                let id = Id::from_bytes([1; 32]);
                world.inputs.insert(input, (RowKey { relation, id }, field));
            }
            Self {
                plan,
                lock: compiled.updated_lock,
                world,
            }
        }

        fn handler(&self, name: &str) -> HandlerId {
            let verb = self.lock.exports.active[&format!("verb:entry#default.{name}")];
            self.plan.interface.verbs[&VerbId(verb)].handler
        }

        fn footprint(&self, name: &str, instance: u8, world: &World) -> Option<Footprint> {
            let bound = Bound {
                world,
                known: false,
            };
            let handler = self.handler(name);
            Footprint::of_handler(&self.plan, PlanHash([0; 32]), &[instance], handler, &bound)
        }

        fn of(&self, name: &str) -> Footprint {
            self.footprint(name, 1, &self.world).unwrap()
        }

        /// The field of the items that `tick` changes.
        fn done(&self) -> FieldUse {
            let effects = &self.plan.handlers[&self.handler("tick")].effects;
            effects.writes.first().unwrap().clone()
        }
    }

    #[test]
    fn events_are_dependent_if_one_changes_what_the_other_uses() {
        let fixture = Fixture::new();
        let names = [
            "join", "tick", "finish", "add", "clear", "rename", "publish", "greet",
        ];
        let dependent = [
            ("join", "greet"),
            ("tick", "finish"),
            ("tick", "add"),
            ("tick", "clear"),
            ("finish", "add"),
            ("finish", "clear"),
            ("add", "clear"),
            ("rename", "publish"),
            ("rename", "greet"),
            ("publish", "greet"),
        ];
        for a in names {
            for b in names {
                let expected =
                    a != b && !dependent.contains(&(a, b)) && !dependent.contains(&(b, a));
                let found = fixture.of(a).independent(&fixture.of(b));
                assert_eq!(found, expected, "{a}, {b}");
            }
        }
    }

    #[test]
    fn events_of_two_instances_are_dependent_only_if_one_leaves_its_own() {
        let fixture = Fixture::new();
        let other = |name| fixture.footprint(name, 2, &fixture.world).unwrap();
        assert!(fixture.of("rename").independent(&other("rename")));
        assert!(!fixture.of("rename").independent(&other("join")));

        // An input that the page does not know can lead to any instance.
        let unbound = fixture.footprint("rename", 1, &World::default()).unwrap();
        assert!(!unbound.independent(&other("tick")));
        assert!(!unbound.independent(&fixture.of("publish")));
        assert!(unbound.independent(&fixture.of("tick")));
    }

    #[test]
    fn a_handler_whose_plan_does_not_state_its_changes_has_no_footprint() {
        let mut fixture = Fixture::new();
        let tick = fixture.handler("tick");
        let target = EventTarget::Handler { handler: tick };
        let known = |fixture: &Fixture, name| fixture.footprint(name, 1, &fixture.world).is_some();
        assert!(known(&fixture, "tick"));
        let handler = fixture.plan.handlers.get_mut(&tick).unwrap();
        handler.effects.sends.insert(target.clone());
        assert!(!known(&fixture, "tick"));
        let handler = fixture.plan.handlers.get_mut(&tick).unwrap();
        handler.effects.sends.remove(&target);
        assert!(known(&fixture, "tick"));

        let author = PolicyAtom {
            kind: atom_kind::USER,
            parameters: vec![AtomParameter::Field {
                field: fixture.done(),
            }],
            guards: Default::default(),
            evidence: Default::default(),
        };
        let policy = PolicyDef {
            confidentiality: Confidentiality {
                clauses: Default::default(),
            },
            integrity: IntegrityExpr::None,
            authorship: Some(author),
            represented_principal: None,
            authorized_writers: None,
        };
        fixture.plan.policies.insert(PolicyId(u32::MAX), policy);
        assert!(!known(&fixture, "tick"));
        assert!(known(&fixture, "add"));
    }
}
