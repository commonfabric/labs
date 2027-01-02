//! Executes one authenticated step against the preceding committed snapshot.

use super::*;
#[cfg(test)]
use commonfabric_core_exec::runtime::{Destination, WritePolicy};
use commonfabric_core_exec::{
    Refusal,
    cfc::{self, Session, resolve_readers},
    client::views,
    demand::Consumer,
    eval::{self, EventOrigin, OutputRow, QueryBindings},
    firing::Outcome,
    runtime::{
        Change, apply_rows,
        collaborative::{Address, TextWrite, durable},
    },
};
use commonfabric_core_ir::identity::Id;
use commonfabric_core_kernel::{Clearance, Label};
use commonfabric_core_server::{
    directory,
    exec_core::composition::{Frame, ReferenceSite, SpaceAccess},
};
use commonfabric_core_store::{
    binding,
    events::{Admission, EventTarget},
    instances::Source,
    labels::LabelStore,
    log::{EventOutcome, LoggedArgument},
    schema::{
        RelationKey, Value as Stored,
        outcome::{Outcome as Receipt, Reason, Unsupported},
    },
    sequencer::{BatchOptions, EventOverlay, OverlayView, QueuedEvent, Sequencer, text::Field},
};

/// Starts the failure of a view with a declaration that no style can hold.
pub(super) const REFUSED_STYLE: &str = "a style holds a refused declaration:";

fn refusal_message(what: &str, error: Refusal) -> String {
    match error.disposition() {
        Disposition::Refused { reason } => format!("{what} refused: {}", reason.class().name()),
        _ => format!("{what} failed"),
    }
}

/// Returns a refused declaration that a computed style on the page of `view`
/// holds. A style in a branch that is not shown does not count.
fn refused_style(
    plan: &ExecutablePlan,
    delivered: &views::Delivered,
    view: ViewId,
) -> Option<String> {
    let rows = |view: ViewId, slot| {
        let output = delivered.get(&(plan.views[&view].query, slot));
        output.into_iter().flatten().flat_map(|output| &output.rows)
    };
    let root = plan.views[&view].template?;
    let mut shown: Vec<_> = rows(view, 0).map(|row| (row, root)).collect();
    while let Some((row, id)) = shown.pop() {
        let template = &plan.templates[&id];
        for hole in template.holes.values() {
            if hole.sink != SinkClass::Style {
                continue;
            }
            let style = row.field(hole.field).ok();
            let style = style.and_then(|style| cfc::disclosure_text(plan, hole.ty, style));
            if let Some(style) = style
                && let Some(refused) = commonfabric_core_verify::refused_declaration(&style)
            {
                return Some(refused.trim().to_owned());
            }
        }
        let mut nodes = vec![&template.root];
        while let Some(node) = nodes.pop() {
            match node {
                TemplateNode::Fragment { children }
                | TemplateNode::Element { children, .. }
                | TemplateNode::Component { children, .. } => nodes.extend(children),
                TemplateNode::Region {
                    selector,
                    arms,
                    default,
                } => {
                    let selector = row.field(template.holes[selector].field).ok()?;
                    let Some(arm) = controls::selected_arm(selector).ok()? else {
                        continue;
                    };
                    shown.extend(arms.get(&arm).or(default.as_ref()).map(|&arm| (row, arm)));
                }
                TemplateNode::List {
                    view, item, window, ..
                } => {
                    let slot = views::window_id(plan, window).ok()?;
                    shown.extend(rows(*view, slot).map(|row| (row, *item)));
                }
                _ => {}
            }
        }
    }
    None
}

/// Whose event `execute` runs.
pub(super) enum Cause<'a> {
    /// A press or an edit on a page that a session shows.
    Page,
    /// An action that a session reviewed on this surface.
    Reviewed(gesture::Surface<'a>),
    /// A session's call of an exported verb, as from the command line.
    Verb,
    Rule(&'a rules::Firing),
}

/// DATA-43 test creation accepts an empty Members input. Ordinary
/// arrays carry their own membership labels, including when empty.
struct ProjectionInputs<'a> {
    arrays: Map<InputId, QueryOutput>,
    plan: &'a ExecutablePlan,
    existence: TimedLabel,
}

impl ProjectionInputs<'_> {
    fn empty(&self) -> QueryOutput {
        QueryOutput {
            rows: vec![],
            existence: self.existence.clone(),
            cursors: Default::default(),
        }
    }
}

impl QueryBindings for ProjectionInputs<'_> {
    fn input(
        &self,
        id: InputId,
        params: &PlanTable<ParameterId, Datum>,
    ) -> std::result::Result<QueryOutput, Refusal> {
        if !params.is_empty() {
            return Err(Refusal::Missing);
        }
        if let Some(array) = self.arrays.get(&id) {
            return Ok(array.clone());
        }
        let slot = self.plan.inputs.get(&id).ok_or(Refusal::Missing)?;
        if matches!(
            self.plan.types[slot.ty.0 as usize],
            TypeDef::Reference {
                kind: RefKind::Members { .. }
            }
        ) {
            Ok(self.empty())
        } else {
            Err(Refusal::Missing)
        }
    }
    fn collection_point(
        &self,
        _: &FieldUse,
        _: &Datum,
    ) -> std::result::Result<QueryOutput, Refusal> {
        Err(Refusal::Missing)
    }
    fn project(
        &self,
        op: &Operator,
        rows: &[OutputRow],
    ) -> std::result::Result<QueryOutput, Refusal> {
        if matches!(op, Operator::Members { .. }) && rows.is_empty() {
            Ok(self.empty())
        } else {
            Err(Refusal::Missing)
        }
    }
}

pub(super) struct Snapshot {
    pub(super) world: World,
    pub(super) session: Session,
    pub(super) display: Clearance,
    pub(super) identity: SpaceIdentity,
    partition: u32,
    pub(super) browser: client::BrowserSession,
    pub(super) policy: client::BrowserPolicy,
}

/// Each hop uses the clearances of the actor reading the export.
struct RowProjection<'a> {
    snapshot: &'a Snapshot,
    plan: &'a commonfabric_core_exec::VerifiedPlan<'a>,
    source: &'a Pattern,
    labels: &'a mut LabelDictionary,
    path: Vec<RowKey>,
}

impl RowProjection<'_> {
    fn resolve(
        &mut self,
        key: &RowKey,
        row_type: TypeId,
        shape: &Shape,
        budget: &mut value::Budget,
    ) -> Result<Json> {
        let shape = match shape {
            Shape::RowRef { pattern, index } if pattern == &self.source.entry => {
                self.source.rows.get(index).ok_or("missing row shape")?
            }
            other => other,
        };
        let Shape::Record(names) = shape else {
            return Err("expected a row export".into());
        };
        // Only ancestors count. Siblings can name the same row independently.
        if self.path.contains(key) || self.path.len() >= 32 {
            return Err("cyclic or too deeply nested row reference".into());
        }
        let plan = self.plan;
        let relation = plan
            .relations
            .get(&key.relation)
            .filter(|r| r.row_type == row_type)
            .ok_or("invalid row reference")?;
        let bindings = Default::default();
        let authority = Default::default();
        let evaluator = Evaluator::new(
            plan,
            &self.snapshot.world,
            &self.snapshot.session,
            &self.snapshot.identity,
            &bindings,
            &authority,
        );
        let ids = self
            .source
            .names
            .get(&ScopeName::Field(key.relation.0))
            .ok_or("missing row names")?;
        let selected = names
            .keys()
            .map(|name| {
                let &id = ids.get(name).ok_or("missing row column")?;
                Ok(FieldUse {
                    relation: key.relation,
                    field: FieldId(id),
                })
            })
            .collect::<Result<PlanKeys<_>>>()?;
        let row = views::pack_reference(
            &evaluator,
            &self.snapshot.display,
            key,
            self.labels,
            &selected,
        )
        .map_err(|error| refusal_message("field", error))?;
        let mut values = PlanTable::new();
        for (&id, field) in &row.fields {
            let ty = &relation.fields[&FieldId(id)].ty;
            values.insert(id, field.restore(plan, ty, self.labels).map_err(debug)?);
        }
        self.path.push(key.clone());
        let result = value::project_columns(
            plan,
            row_type,
            names,
            ids,
            &values,
            budget,
            &mut |k, ty, shape, budget| self.resolve(k, ty, shape, budget),
        );
        self.path.pop();
        result
    }
}

pub(super) fn partition_id(principal: [u8; 32]) -> u32 {
    let [a, b, c, d, ..] = principal;
    u32::from_le_bytes([a, b, c, d]).max(1)
}

pub(super) fn partition(scope: Scope, actor: u32) -> u32 {
    if scope == Scope::PerSpace { 0 } else { actor }
}

pub(super) fn owner(instance: [u8; 32], principal: [u8; 32], scope: Scope) -> [u8; 32] {
    if scope == Scope::PerUser {
        content_hash(&[instance, principal].concat())
    } else {
        instance
    }
}

/// Reads a principal or roster from the bound singleton field.
pub(super) fn role_members(value: &Stored) -> Result<Vec<String>> {
    fn principal(value: &Stored) -> Result<String> {
        let (Stored::Text(bytes) | Stored::Opaque(bytes)) = value else {
            return Err("expected a principal".into());
        };
        let name = Text::from_index_key(bytes).map_err(debug)?;
        String::from_utf16(&name.to_utf16()).map_err(debug)
    }
    match value {
        Stored::Array(items) => items
            .iter()
            .map(|v| principal(v.as_ref().ok_or("missing principal")?))
            .collect(),
        v => Ok(vec![principal(v)?]),
    }
}

/// The readers that a policy names through the acting person or a role. Such a
/// clause is resolved as a whole, so that its static alternatives keep their
/// disjunctive meaning.
pub(super) fn dynamic_readers(
    policy: &PolicyDef,
    viewer: &str,
    mut role: impl FnMut(InputId) -> Result<Vec<String>>,
) -> Result<Option<Label>> {
    let mut roles = Map::new();
    let mut clauses = PlanKeys::new();
    for clause in &policy.confidentiality.clauses {
        let mut dynamic = false;
        let mut alternatives = PlanKeys::new();
        for mut atom in clause.alternatives.iter().cloned() {
            match atom.parameters.as_mut_slice() {
                [AtomParameter::Input { input }] => {
                    roles.insert(*input, role(*input)?);
                    dynamic = true;
                }
                [
                    parameter @ AtomParameter::Context {
                        value: ContextValue::Principal,
                    },
                ] => {
                    // The viewer also binds Service and DisplayableToUser.
                    *parameter = AtomParameter::Principal {
                        value: viewer.into(),
                    };
                    dynamic = true;
                }
                _ => {}
            }
            alternatives.insert(atom);
        }
        if dynamic {
            clauses.insert(PolicyClause { alternatives });
        }
    }
    if clauses.is_empty() {
        return Ok(None);
    }
    Ok(Some(Label {
        confidentiality: resolve_readers(&Confidentiality { clauses }, viewer, &roles)
            .map_err(debug)?,
        ..Default::default()
    }))
}

/// Binds the clauses that depend on the viewer. The executor binds independent
/// module and static clauses.
fn principal_bindings(
    plan: &ExecutablePlan,
    viewer: &str,
    inputs: &PlanTable<InputId, FieldUse>,
    rows: &[client::ConfirmedRow],
    labels: &mut LabelDictionary,
    classes: &mut Map<u32, TimedLabel>,
) -> Result<Map<PolicyId, u32>> {
    let mut bindings = Map::new();
    for (&id, policy) in &plan.policies {
        let readers = dynamic_readers(policy, viewer, |input| {
            let binding = inputs.get(&input).ok_or("missing role input")?;
            let value = rows
                .iter()
                .find(|row| row.relation == binding.relation)
                .and_then(|row| row.row.fields.get(&binding.field.0))
                .ok_or("missing role value")?;
            role_members(value)
        })?;
        if let Some(label) = readers {
            // Reserve a snapshot-local class above the durable classes in use.
            let class = classes
                .keys()
                .next_back()
                .copied()
                .unwrap_or(0)
                .checked_add(1)
                .ok_or("label classes exhausted")?;
            classes.insert(class, labels.intern(label).map_err(debug)?);
            bindings.insert(id, class);
        } else if policy.authorized_writers.is_some()
            || policy.authorship.is_some()
            || policy.represented_principal.is_some()
        {
            bindings.insert(id, 0);
        }
    }
    Ok(bindings)
}

fn text_field(lineage: LineageId, (row, column): &Address) -> Field {
    Field {
        relation: RelationKey {
            lineage,
            relation: row.relation,
        },
        row: *row.id.as_bytes(),
        field: column.0,
    }
}

// The sequencer updates the anchor index independently of the holding rows.
// Restore their current offsets and labels before running a query or handler.
fn restore_text(
    store: &Store,
    plan: &ExecutablePlan,
    world: &mut World,
    labels: &mut LabelDictionary,
    classes: &LabelStore,
) -> Result<()> {
    let mut sources = Vec::new();
    for (key, row) in &world.rows {
        let relation = &plan.relations[&key.relation];
        for (&field, value) in &row.fields {
            if relation.fields[&field].storage == StorageClass::CollaborativeText
                && matches!(*value.value, Value::Text(_))
            {
                sources.push(text_field(plan.header.lineage, &(key.clone(), field)));
            }
        }
    }
    if sources.is_empty() {
        return Ok(());
    }
    store
        .reader()
        .map_err(debug)?
        .read(|snapshot| {
            for source in sources {
                durable::restore_bound(
                    world,
                    snapshot,
                    source,
                    labels,
                    |field| {
                        if field.relation.lineage != plan.header.lineage {
                            return Err(binding::Error::Format("Unbound position holder"));
                        }
                        Ok((
                            RowKey {
                                relation: field.relation.relation,
                                id: commonfabric_core_ir::identity::Id::from_bytes(field.row),
                            },
                            FieldId(field.field),
                        ))
                    },
                    |(row, field)| {
                        let column = FieldUse {
                            relation: row.relation,
                            field: *field,
                        };
                        !plan.interface.field_scopes.contains_key(&column)
                    },
                    |_, class, dictionary| {
                        let invalid = || binding::Error::Format("Unresolved text label");
                        let label = classes.label(class).ok_or_else(invalid)?;
                        let shape = classes.dictionary().resolve(label).map_err(|_| invalid())?;
                        dictionary.intern(shape.clone()).map_err(|_| invalid())
                    },
                    true,
                )?;
            }
            Ok(())
        })
        .map_err(debug)
}

impl Runner<'_> {
    pub(super) fn role(&self, actor: usize) -> Option<space::Role> {
        space::role(
            self.store.members(),
            self.actors[self.session_principals[actor]]
                .session
                .principal,
        )
    }

    pub(super) fn snapshot(&mut self, actor: usize, index: usize) -> Result<Snapshot> {
        self.snapshot_for_view(actor, index, None)
    }

    fn snapshot_for_view(
        &mut self,
        actor: usize,
        index: usize,
        view: Option<ViewId>,
    ) -> Result<Snapshot> {
        let mut snap = self.local_snapshot(actor, index)?;
        if let Some(view) = view {
            self.subscribe_presence(actor, index, view, &snap)?;
        }
        self.project_presence(actor, index, &mut snap)?;
        if self.role(actor).is_some_and(space::Role::can_read) {
            let plan = self.instances[index].plan.verified();
            let mut edges = std::collections::BTreeSet::new();
            for (key, row) in &snap.world.rows {
                for (&field, v) in &row.fields {
                    let ty = plan.relations[&key.relation].fields[&field].ty.ty;
                    commonfabric_core_exec::instances::visit_handles(
                        &plan,
                        ty,
                        v,
                        &mut |id, interface| {
                            if let Some(provider) =
                                self.instances.iter().position(|i| i.id == *id.as_bytes())
                            {
                                edges.insert((provider, interface));
                            }
                        },
                    )
                    .map_err(debug)?;
                }
            }
            for (provider, interface) in edges {
                self.project_instance(actor, index, &mut snap, provider, interface)?;
            }
            let instance = &self.instances[index];
            let reader = instance.declaration(instance.source.plans.len() - 1)?;
            let prefix = format!("input:{}.", reader.name);
            for (path, &number) in &reader.lock.exports.active {
                let input = InputId(number);
                let Some(name) = path.strip_prefix(&prefix) else {
                    continue;
                };
                let Some(slot) = reader.plan.inputs.get(&input) else {
                    continue;
                };
                // Only required references have generated member parameters.
                // Guarded optional reads use the handle in the row directly.
                let TypeDef::Reference {
                    kind: RefKind::Instance { interface },
                } = reader.plan.types[slot.ty.0 as usize]
                else {
                    continue;
                };
                let Some((key, field)) = snap.world.inputs.get(&input) else {
                    continue;
                };
                if let Some(row) = snap.world.rows.get(key)
                    && let Some(value) = row.fields.get(field)
                    && let Value::Reference(commonfabric_core_exec::Reference::Handle(id)) =
                        *value.value
                {
                    let mark = snap
                        .world
                        .stored_label(key, *field, &mut self.labels)
                        .map_err(debug)?
                        .ok_or("unlabeled input")?;
                    reader
                        .input_arguments(
                            name,
                            id,
                            interface,
                            &mark,
                            &mut self.labels,
                            &mut snap.world,
                        )
                        .map_err(debug)?;
                }
            }
        }
        Ok(snap)
    }

    fn project_instance(
        &mut self,
        actor: usize,
        index: usize,
        host: &mut Snapshot,
        provider: usize,
        interface: InterfaceId,
    ) -> Result<()> {
        let mut snap = self.local_snapshot(actor, provider)?;
        self.project_presence(actor, provider, &mut snap)?;
        let source = &self.instances[provider];
        let id = commonfabric_core_ir::identity::Id::from_bytes(source.id);
        let frame = Frame::directory(
            source.plan.verified().hash(),
            id,
            snap.browser,
            snap.session,
            snap.world,
            0,
        );
        let declaration = source.declaration(source.source.plans.len() - 1)?;
        let access = SpaceAccess::new(self.role(actor), false).ok_or("missing role")?;
        let site = ReferenceSite {
            selected: None,
            handle: id,
            interface,
            access,
            audience: self.labels.public(),
            path: Default::default(),
        };
        frame
            .project_reference(
                &self.instances[index].plan.verified(),
                site,
                &declaration,
                || source.plan.clone(),
                &snap.identity,
                &mut self.labels,
                None,
                &mut host.world,
                &host.session,
            )
            .map_err(debug)
    }

    pub(super) fn local_snapshot(&mut self, actor: usize, index: usize) -> Result<Snapshot> {
        let instance = &self.instances[index];
        let plan = instance.plan.verified();
        let principal = &self.actors[self.session_principals[actor]];
        let who = principal.session.principal.0;
        let partition_id = partition_id(who);
        let mut rows = vec![];
        let inputs = self
            .store
            .reader()
            .map_err(debug)?
            .read(|snapshot| {
                for (&relation, def) in &plan.relations {
                    if def.scope == Scope::PerSession {
                        continue;
                    }
                    for row in snapshot.scan_relation(RelationKey {
                        lineage: plan.header.lineage,
                        relation,
                    })? {
                        // A marker belongs to the row whose call sent the
                        // event, so its fields name the instance and user.
                        let belongs = if rules::records_firing(&plan, relation) {
                            rules::belongs(&row, instance.id, who, def.scope)
                        } else {
                            row.owner == owner(instance.id, who, def.scope)
                        };
                        // An answer that one person may read is in the
                        // partition of that person, whatever its scope.
                        let answers = plan.reply(RuleId(relation.0)).is_some();
                        let of_reader = answers && row.partition == partition_id;
                        let loaded = row.partition == partition(def.scope, partition_id);
                        if belongs && (loaded || of_reader) {
                            rows.push(client::ConfirmedRow {
                                relation,
                                row: row.into(),
                            });
                        }
                    }
                }
                directory::flags(snapshot, &plan, &who, &mut rows)?;
                snapshot.bindings(commonfabric_core_ir::identity::Id::from_bytes(instance.id))
            })
            .map_err(debug)?;
        // A session column can itself name a row. Place it before decoding so
        // its references settle against the same image as personal columns.
        for (column, scope) in &plan.interface.field_scopes {
            if *scope != Scope::PerSession {
                continue;
            }
            let relation = column.relation;
            for row in rows.iter_mut().filter(|r| r.relation == relation) {
                let key = RowKey {
                    relation,
                    id: Id::from_bytes(row.row.id),
                };
                if let Some(own) = instance.columns.get(&(actor, key, column.field)) {
                    directory::place_column(column, &mut row.row, own);
                }
            }
        }
        let durable = LabelStore::open(&self.store).map_err(debug)?;
        let mut classes = Map::new();
        let stored = rows.iter().flat_map(|r| {
            let labels = [&r.row.labels.existence, &r.row.labels.derived];
            r.row.field_labels.values().chain(labels).copied()
        });
        let given = inputs.values().filter_map(|binding| match &binding.source {
            Source::Value(value) => Some(value.label),
            Source::Instance(edge) => Some(edge.label),
            _ => None,
        });
        for id in stored.chain(given) {
            let shape = durable.class_shape(id).ok_or("unknown durable label")?;
            classes.insert(id, self.labels.intern(shape.clone()).map_err(debug)?);
        }
        let browser = client::BrowserSession {
            id: (actor as u64).to_le_bytes().to_vec(),
            principal: principal.key.did().to_string(),
        };
        classes.insert(self.public, self.labels.public());
        let space = commonfabric_core_identity::derive_child_seed(&self.seed, "space");
        let mut policy = client::BrowserPolicy {
            viewer_role: self.role(actor),
            policy_space: Some(space),
            instance: instance.id,
            time: (self.time / 1000) as u64,
            partition: partition_id,
            ..Default::default()
        };
        if policy.viewer_role.is_some_and(space::Role::can_read) {
            if plan.reads_space_members() || !instance.children.is_empty() {
                policy.space_members.clone_from(&self.members);
            }
            let reader = commonfabric_core_kernel::Atom::SpaceReader {
                space,
                principal: browser.principal.clone(),
            };
            policy.access.facts.push(reader.clone());
            policy.access.display.push(reader);
        }
        for (&id, declaration) in &plan.policies {
            if declaration.integrity != IntegrityExpr::None {
                policy.floors.insert(
                    id,
                    cfc::integrity_floor(&declaration.integrity, &browser.principal)
                        .map_err(|_| "unsupported integrity floor")?,
                );
            }
        }
        let (mut session, display) = policy
            .session(&browser, self.time / 1000, &self.labels)
            .map_err(debug)?;
        session.bind_owner(instance.creator.clone());
        let names = &instance.source.names;
        let root = &instance.source.plans.last().unwrap().root;
        for (path, &r) in &names[&ScopeName::Relation] {
            let relation = RelationId(r);
            let Some(def) = plan.relations.get(&relation) else {
                continue;
            };
            if path != &format!("{root}/{}", def.scope_name()) {
                continue;
            }
            let part = partition(def.scope, partition_id);
            let mut row = commonfabric_core_store::image::Row {
                partition: part,
                id: *client::session_key(instance.id, relation, part)
                    .id
                    .as_bytes(),
                ..Default::default()
            };
            for (field, &col) in &names[&ScopeName::Field(r)] {
                let column = FieldId(col);
                let data = &def.fields[&column];
                let [state, input] = ["state", "input"].map(|kind| {
                    InputId(names[&ScopeName::Export][&format!("{kind}:{root}.{field}")])
                });
                // A wish that the test does not give stays open, as on a server.
                let wished = |id| plan.inputs.get(id).is_some_and(|i| i.wish.is_some());
                if !inputs.contains_key(&input) && [&state, &input].into_iter().any(wished) {
                    continue;
                }
                for id in [state, input] {
                    policy.inputs.insert(
                        id,
                        FieldUse {
                            relation,
                            field: column,
                        },
                    );
                }
                if let Some(binding) = inputs.get(&input) {
                    match &binding.source {
                        Source::Value(v) => {
                            row.fields.insert(col, v.value.clone());
                            row.field_labels.insert(col, v.label);
                        }
                        Source::Instance(edge) => {
                            row.fields.insert(
                                col,
                                commonfabric_core_store::schema::Value::Ref(edge.instance),
                            );
                            row.field_labels.insert(col, edge.label);
                        }
                        _ => return Err("expected a literal input".into()),
                    }
                } else if let Some(c) = data.default
                    && let Constant::Value { value, .. } = &plan.constants[c.0 as usize]
                {
                    let v =
                        commonfabric_core_exec::eval::constant_datum(value, &self.labels.public());
                    row.fields.insert(
                        col,
                        client::encode_field(&plan, data.ty.ty, &v).map_err(debug)?,
                    );
                }
            }
            if def.scope != Scope::PerSession && !rows.iter().any(|r| r.relation == relation) {
                rows.push(client::ConfirmedRow { relation, row });
            }
        }
        policy.bindings = principal_bindings(
            &plan,
            &browser.principal,
            &policy.inputs,
            &rows,
            &mut self.labels,
            &mut classes,
        )?;
        let missing = client::MissingTarget::Gone {
            loaded: &|_| true,
            reader: session.clearance(),
        };
        let labels = &mut self.labels;
        let world = client::materialize_with(&policy, &plan, rows, labels, &classes, missing);
        let mut world = world.map_err(|e| format!("reading the stored rows: {e:?}"))?;
        world
            .scoped_fields
            .extend(plan.interface.field_scopes.keys().cloned());
        // Nothing in a test offers a value to a wish.
        world.wishes.reset(space);
        world.wishes.no_root(space);
        world.wishes.no_root(session.home_space());
        directory::attach(&plan, &policy, &mut world).ok_or("invalid collection input")?;
        restore_text(&self.store, &plan, &mut world, &mut self.labels, &durable)?;
        let at: (&ExecutablePlan, _) = (&plan, &policy);
        // A tab can select a row in its own list. Load the whole list before
        // deciding whether the selected row is gone.
        let saved = instance.sessions.get(&actor).into_iter().flatten();
        for (key, SessionRow { row, order, .. }) in saved.clone() {
            world.rows.insert(key.clone(), row.clone());
            world
                .partitions
                .insert(key.clone(), partition_id.to_le_bytes().to_vec());
            if let Some(order) = order {
                world.row_order.insert(key.clone(), order.clone());
            }
        }
        for (key, SessionRow { row, .. }) in saved {
            for (&field, value) in &row.fields {
                let relation = key.relation;
                let ty = &plan.relations[&relation].fields[&field].ty;
                let (value, reader) = (value.clone(), session.clearance());
                let labels = &mut self.labels;
                client::SessionValue::new(&world, &plan, ty, value, reader, &|_| true, labels)
                    .and_then(|value| value.store(&mut world, at, key, field))
                    .map_err(debug)?;
            }
        }
        let mut snapshot = Snapshot {
            world,
            session,
            display,
            identity: self.store.space_identity().map_err(debug)?,
            partition: partition_id,
            browser,
            policy,
        };
        if snapshot
            .policy
            .viewer_role
            .is_some_and(space::Role::can_read)
        {
            instance.project_children(&mut snapshot, &mut self.labels)?;
        }
        Ok(snapshot)
    }

    fn query(
        &mut self,
        actor: usize,
        index: usize,
        view: ViewId,
        params: Option<Json>,
    ) -> Result<(QueryOutput, Snapshot)> {
        let (mut projection, snapshot) = self.projection(actor, index, view, params)?;
        let query = self.instances[index].plan.verified().views[&view].query;
        projection
            .remove(&(query, 0))
            .and_then(|delivered| delivered.ok())
            .map(|output| (output, snapshot))
            .ok_or_else(|| "missing delivered view".into())
    }

    pub(super) fn projection(
        &mut self,
        actor: usize,
        index: usize,
        view: ViewId,
        params: Option<Json>,
    ) -> Result<(views::Delivered, Snapshot)> {
        self.check_readable(actor)?;
        self.fire(actor, index, Some(view))?;
        let mut snap = self.snapshot_for_view(actor, index, Some(view))?;
        self.bind_dialogs(index, view, &mut snap)?;
        let Some(host) = self.requests(index, Default::default())? else {
            let delivered = self.delivered(index, view, params, &snap)?;
            return Ok((delivered, snap));
        };
        snap.world.requests = Some(host.clone());
        let mut delivered = self.delivered(index, view, params.clone(), &snap)?;
        let consumer = Consumer::Subscription {
            session: actor as u64,
            id: view.0.into(),
        };
        let refused = self.send_requests(actor, index, (consumer, None), &snap, &host)?;
        if !refused.is_empty()
            && let Some(host) = self.requests(index, refused)?
        {
            snap.world.requests = Some(host);
            delivered = self.delivered(index, view, params, &snap)?;
        }
        Ok((delivered, snap))
    }

    fn check_readable(&self, actor: usize) -> Result<()> {
        if !space::admits_message(self.role(actor), space::SpaceMessageKind::Read) {
            return Err("read refused: not-found".into());
        }
        Ok(())
    }

    /// Evaluates `view` for `actor` as its state stands, without the rules
    /// that a read of the view causes. It sends no request.
    pub(super) fn look(&mut self, actor: usize, index: usize, view: ViewId) -> Result<()> {
        self.check_readable(actor)?;
        let mut snap = self.snapshot_for_view(actor, index, Some(view))?;
        self.bind_dialogs(index, view, &mut snap)?;
        if let Some(host) = self.requests(index, Default::default())? {
            snap.world.requests = Some(host);
        }
        self.delivered(index, view, None, &snap).map(|_| ())
    }

    /// Evaluates `view` over `snap` as the server delivers it.
    fn delivered(
        &mut self,
        index: usize,
        view: ViewId,
        params: Option<Json>,
        snap: &Snapshot,
    ) -> Result<views::Delivered> {
        let plan = self.instances[index].plan.verified();
        let query = plan.views[&view].query;
        let mut args = vec![];
        if let Some(params) = params {
            let parameter = plan.queries[&query]
                .parameters
                .iter()
                .find(|p| matches!(p.source, ParameterSource::Caller))
                .ok_or("unexpected query parameters")?;
            args.push(value::datum(
                &plan,
                parameter.ty,
                &params,
                &self.labels.public(),
            )?);
        }
        let bindings = Default::default();
        let authority = Default::default();
        // A list that may leave out withheld rows is refused without an audit.
        // A test has no audit log, so this one discards the keys of those rows.
        let audit = |_: &RowKey| Ok(());
        let snapshot = || {
            let mut evaluator = Evaluator::new(
                &plan,
                &snap.world,
                &snap.session,
                &snap.identity,
                &bindings,
                &authority,
            );
            evaluator.audit = Some(&audit);
            evaluator
        };
        let collection = Id::from_bytes(self.instances[index].id);
        let mut inputs = ProjectionInputs {
            arrays: Map::new(),
            plan: &plan,
            existence: self.labels.public(),
        };
        let mut image = views::Image::new();
        let mut counters = commonfabric_core_exec::eval::EvalCounters::default();
        let mut read = |id: ViewId, window: Option<&Window>| {
            let slot = window
                .map(|w| views::window_id(&plan, w))
                .transpose()?
                .unwrap_or_default();
            let query = plan.views[&id].query;
            let mut evaluator = snapshot();
            // The view declares the bindings of its nested queries too.
            // A wish still resolves at its own guard in the evaluator.
            for binding in &plan.views[&id].inputs {
                if let ViewInput::Binding { input } = binding
                    && plan.inputs[input].wish.is_none()
                    && plan.is_list(plan.inputs[input].ty)
                    && (snap.world.inputs.contains_key(input)
                        || plan.inputs[input].default.is_some())
                    && !inputs.arrays.contains_key(input)
                {
                    let array = evaluator.list_input(*input, &mut self.labels)?;
                    let rows = QueryOutput::array_input(&snap.identity, collection, *input, array)
                        .ok_or(Refusal::InvalidInput)?;
                    inputs.arrays.insert(*input, rows);
                }
            }
            evaluator.query_bindings = Some(&inputs);
            let output =
                evaluator.read_view(id, &args, None, &mut self.labels, QUERY_FUEL, &mut counters);
            let mut output = if let Some(window) = window {
                let output = output.and_then(|rows| {
                    evaluator.template_window(
                        query,
                        window,
                        &args,
                        &rows,
                        &mut self.labels,
                        QUERY_FUEL,
                        &mut counters,
                    )
                });
                let readers = [snap.session.clearance(), &snap.display];
                match counters.listed(output, readers, &mut self.labels)? {
                    Ok(output) => output,
                    Err(failure) => {
                        let failed = views::Output::failed(&failure, &self.labels)?;
                        image.insert((id, slot), failed);
                        return Ok(Err(failure));
                    }
                }
            } else {
                if matches!(output, Err(Refusal::Unavailable))
                    && let Some(failure) = counters.take_failure()
                    && self
                        .labels
                        .can_access_id(snap.session.clearance(), &failure.label)?
                    && self.labels.can_access_id(&snap.display, &failure.label)?
                {
                    return Err(Refusal::Handler);
                }
                output?
            };
            for row in &mut output.rows {
                value::normalize_fields(
                    &plan,
                    plan.views[&id].row_type,
                    &mut row.record,
                    &mut self.labels,
                )?;
            }
            let packed = views::pack(&evaluator, &snap.display, id, &output, &mut self.labels)?;
            image.insert((id, slot), packed);
            Ok(Ok(output.rows))
        };
        if plan.views[&view].template.is_some() {
            let request = client::BrowserSubscription {
                id: 1,
                space: vec![],
                instance: self.instances[index].id.to_vec(),
                plan: plan.hash(),
                view,
                params: vec![],
                window: Default::default(),
            };
            // The renderer selects the active arms and list windows at this snapshot.
            views::walk(&plan, &request, read).map_err(|e| refusal_message("projection", e))?;
            let mut evaluator = snapshot();
            evaluator.query_bindings = Some(&inputs);
            if let Err(error) = views::check(
                evaluator,
                &request,
                snap.display.clone(),
                &image,
                &mut self.labels,
            ) {
                let delivered = views::restore(&plan, &image, &mut self.labels).map_err(debug)?;
                return Err(match refused_style(&plan, &delivered, view) {
                    Some(declaration) => format!("{REFUSED_STYLE} `{declaration}`"),
                    None => refusal_message("display", error),
                });
            }
        } else {
            read(view, None)
                .map(drop)
                .map_err(|error| refusal_message("query", error))?;
        }
        views::restore(&plan, &image, &mut self.labels).map_err(debug)
    }

    pub(super) fn read(
        &mut self,
        actor: usize,
        target: &Export,
        params: Option<Json>,
    ) -> Result<Json> {
        let index = target.instance;
        let plan = self.instances[index].plan.verified();
        let (&view, _) = plan
            .interface
            .outputs
            .iter()
            .find(|(_, o)| text(&o.name.current) == target.name)
            .ok_or("missing export")?;
        let (output, snap) = self.query(actor, index, view, params)?;
        let source = self.instances[index].source;
        let plan = self.instances[index].plan.verified();
        let out = &plan.interface.outputs[&view];
        let shape = match &source.outputs[&target.name] {
            Shape::Query(_, r) => r.as_ref(),
            s => s,
        };
        let q = &plan.queries[&plan.views[&view].query];
        // Maps and windows deliver one row per element. A scalar projection
        // can instead carry the entire array in a single column.
        let operator = &q.nodes[q.output.node.0 as usize].operator;
        let (item, many) = match shape {
            Shape::Array(item)
                if matches!(operator, Operator::Map { .. } | Operator::Window { .. }) =>
            {
                (item.as_ref(), true)
            }
            _ => (shape, false),
        };
        // A stored row and a record window export their columns individually.
        // A single column can also carry a whole record or a reference to it.
        let column = out.fields.values().next();
        let whole_item = out.fields.len() == 1
            && !plan.relations.values().any(|r| r.row_type == out.row_type)
            && column.is_some_and(|c| {
                c.name == out.name
                    && match plan.types[c.ty.ty.0 as usize] {
                        TypeDef::Reference {
                            kind: RefKind::RowRef { .. },
                        } => true,
                        TypeDef::Record { .. } => !matches!(operator, Operator::Window { .. }),
                        _ => false,
                    }
            });
        let ids = out
            .fields
            .values()
            .map(|c| (text(&c.name.current), c.field.0))
            .collect();
        let mut rows = RowProjection {
            snapshot: &snap,
            plan: &plan,
            source,
            labels: &mut self.labels,
            path: vec![],
        };
        let mut budget = value::Budget::new();
        let mut project = |row: &OutputRow| {
            let mut resolve = |key: &RowKey, ty, shape: &Shape, budget: &mut value::Budget| {
                rows.resolve(key, ty, shape, budget)
            };
            if !whole_item && let Shape::Record(names) = item {
                return value::project_columns(
                    &plan,
                    out.row_type,
                    names,
                    &ids,
                    row.fields().map_err(debug)?,
                    &mut budget,
                    &mut resolve,
                );
            }
            let column = column.ok_or("missing output field")?;
            let ty = column.ty.ty;
            let datum = row.field(column.field).map_err(debug)?;
            value::project_with(&plan, ty, datum, item, &mut budget, &mut resolve)
        };
        if many {
            return Ok(Json::Array(
                output.rows.iter().map(project).collect::<Result<_>>()?,
            ));
        }
        project(output.rows.first().ok_or("missing output row")?)
    }

    // Use field IDs from the installed verb. Omitting an optional field
    // must not shift the remaining arguments into earlier slots.
    pub(super) fn event(
        &mut self,
        actor: usize,
        target: &Export,
        ty: TypeId,
        event: &Expr,
    ) -> Result<Datum> {
        let source = self.instances[target.instance].source;
        let Shape::Verb(schema) = &source.outputs[&target.name] else {
            return Err("expected verb".into());
        };
        self.event_value(actor, target.instance, ty, schema, event)
    }

    // Keep typed references out of the JSON expression evaluator, including
    // inside record and array literals.
    fn event_value(
        &mut self,
        actor: usize,
        index: usize,
        ty: TypeId,
        mut shape: &Shape,
        expr: &Expr,
    ) -> Result<Datum> {
        let optional = matches!(shape, Shape::Optional(_));
        while let Shape::Optional(inner) = shape {
            shape = inner;
        }
        let plan = self.instances[index].plan.verified();
        let value = match (&plan.types[ty.0 as usize], shape, expr) {
            (
                TypeDef::Reference {
                    kind: RefKind::Instance { .. },
                },
                Shape::Instance,
                Expr::Instance(provider),
            ) => {
                let id = self.instances.get(*provider).ok_or("missing provider")?.id;
                Value::Reference(commonfabric_core_exec::Reference::Handle(
                    commonfabric_core_ir::identity::Id::from_bytes(id),
                ))
            }
            (
                TypeDef::Reference {
                    kind: RefKind::RowRef { row_type },
                },
                _,
                _,
            ) => return self.row_argument(actor, index, *row_type, expr),
            (TypeDef::Optional { .. }, _, Expr::Undefined) => Value::Undefined,
            (
                TypeDef::Optional { value },
                _,
                Expr::Record(_) | Expr::Array(_) | Expr::Instance(_),
            ) => Value::Some(self.event_value(actor, index, *value, shape, expr)?),
            (
                TypeDef::Union { cases },
                Shape::Union(shapes),
                Expr::Record(_) | Expr::Array(_) | Expr::Instance(_),
            ) => {
                let (tag, ty) = value::nullable_case(&plan, cases, false)
                    .ok_or("unsupported union argument")?;
                let shape = shapes.get(tag as usize).ok_or("missing union case")?;
                Value::Union {
                    tag,
                    payload: self.event_value(actor, index, ty, shape, expr)?,
                }
            }
            (TypeDef::Array { element }, Shape::Array(item), Expr::Array(items)) => {
                let element = *element;
                Value::Array(
                    items
                        .iter()
                        .map(|e| self.event_value(actor, index, element, item, e))
                        .collect::<Result<_>>()?,
                )
            }
            (
                definition @ (TypeDef::Row { .. } | TypeDef::Record { .. }),
                Shape::Record(names),
                Expr::Record(values),
            ) => {
                let fields: Vec<_> = match definition {
                    TypeDef::Row { fields } => fields
                        .iter()
                        .map(|(id, f)| (id.0, f.ty, f.optional))
                        .collect(),
                    TypeDef::Record { fields } => fields
                        .iter()
                        .map(|(&id, f)| (id, f.ty, f.optional))
                        .collect(),
                    _ => unreachable!(),
                };
                if fields.len() != names.len() {
                    return Err("invalid event record schema".into());
                }
                let mut record = PlanTable::new();
                for ((name, shape), (id, ty, optional)) in names.iter().zip(fields) {
                    let Some(expr) = values.get(name) else {
                        continue;
                    };
                    if optional && matches!(expr, Expr::Undefined) {
                        continue;
                    }
                    let value = self.event_value(actor, index, ty, shape, expr)?;
                    if !optional || !matches!(*value.value, Value::Undefined) {
                        record.insert(id, value);
                    }
                }
                Value::Record(record)
            }
            _ => {
                let v = self.eval(actor, expr, &mut vec![])?;
                if optional && v.is_null() {
                    return Ok(Datum::new(Value::Undefined, self.labels.public()));
                }
                return value::input_datum(
                    &self.instances[index].plan.verified(),
                    ty,
                    &v,
                    &self.labels.public(),
                    Some(shape),
                );
            }
        };
        Ok(Datum::new(value, self.labels.public()))
    }

    // A row's identity comes from a delivered export. A structural copy of
    // its visible fields is not a reference to the stored row.
    fn row_argument(
        &mut self,
        actor: usize,
        index: usize,
        row_type: TypeId,
        expr: &Expr,
    ) -> Result<Datum> {
        let mut row = expr;
        let mut path = Vec::new();
        while let Expr::Field(source, name) = row {
            path.push(name);
            row = source;
        }
        let Expr::Index(list, position) = row else {
            return Err("expected a row from read".into());
        };
        let Expr::Read(target, parameters) = &**list else {
            return Err("expected a list export".into());
        };
        if target.instance != index {
            return Err("row belongs to another instance".into());
        }
        let params = parameters
            .as_deref()
            .map(|e| self.eval(actor, e, &mut vec![]))
            .transpose()?;
        let i = self
            .eval(actor, position, &mut vec![])?
            .as_f64()
            .filter(|n| *n >= 0. && n.fract() == 0.)
            .ok_or("invalid row index")? as usize;
        let plan = self.instances[index].plan.verified();
        let (&view, out) = plan
            .interface
            .outputs
            .iter()
            .find(|(_, o)| text(&o.name.current) == target.name)
            .ok_or("missing export")?;
        // A keyed view can explicitly export a row handle alongside its
        // display columns. Only a delivered reference to this row type fits.
        if !path.is_empty() {
            let sequence = plan.interface.sequences.contains(&view);
            let column = if sequence {
                let name = path.pop().unwrap();
                out.fields
                    .values()
                    .find(|column| text(&column.name.current) == *name)
            } else {
                out.fields
                    .values()
                    .find(|column| column.name.current == out.name.current)
            }
            .ok_or("expected an exported column")?;
            let field = column.field;
            let mut ty = column.ty.ty;
            if !sequence {
                let TypeDef::Array { element } = plan.types[ty.0 as usize] else {
                    return Err("expected an array export".into());
                };
                ty = element;
            }
            let mut indices = Vec::new();
            for name in path.into_iter().rev() {
                let TypeDef::Record { fields } = &plan.types[ty.0 as usize] else {
                    return Err("expected a record on the path to a row reference".into());
                };
                let id = plan
                    .interface
                    .record_names
                    .get(&ty)
                    .and_then(|names| names.iter().position(|n| text(n) == *name))
                    .ok_or("missing row reference field")? as u32;
                indices.push(id);
                ty = fields[&id].ty;
            }
            if !matches!(plan.types[ty.0 as usize], TypeDef::Reference {
                kind: RefKind::RowRef{row_type:ty}
            } if ty == row_type)
            {
                return Err("expected an exported row reference".into());
            }
            let (output, _) = self.query(actor, index, view, params)?;
            let row = output
                .rows
                .get(if sequence { i } else { 0 })
                .ok_or("missing row")?;
            let mut value = row.field(field).map_err(debug)?;
            let mut membership = self
                .labels
                .join_ids(&output.existence, &row.record.label)
                .map_err(debug)?;
            if !sequence {
                let Value::Array(items) = &*value.value else {
                    return Err("expected an array export".into());
                };
                membership = self
                    .labels
                    .join_ids(&membership, &value.label)
                    .map_err(debug)?;
                value = items.get(i).ok_or("missing row")?;
            }
            for id in indices {
                let Value::Record(fields) = &*value.value else {
                    return Err("expected a record on the path to a row reference".into());
                };
                membership = self
                    .labels
                    .join_ids(&membership, &value.label)
                    .map_err(debug)?;
                value = fields.get(&id).ok_or("missing row reference field")?;
            }
            let mut reference = value.clone();
            reference.label = self
                .labels
                .observe(&reference.label, &membership)
                .map_err(debug)?;
            return Ok(reference);
        }
        let view_def = &plan.views[&view];
        let scanned = (view_def.row_type == row_type).then(|| {
            let query = &plan.queries[&view_def.query];
            let commonfabric_core_ir::plan::ElementIdentity::Input { from: origin } =
                query.identity
            else {
                return None;
            };
            let Some(commonfabric_core_ir::plan::Operator::Scan { relation }) =
                query.nodes.get(origin.0 as usize).map(|n| &n.operator)
            else {
                return None;
            };
            if plan.relations[relation].row_type != row_type {
                return None;
            }
            let mut node = query.output.node;
            for _ in 0..=query.nodes.len() {
                if node == origin {
                    return Some(*relation);
                }
                let Some(entry) = query.nodes.get(node.0 as usize) else {
                    break;
                };
                match &entry.operator {
                    commonfabric_core_ir::plan::Operator::Filter { from, .. }
                    | commonfabric_core_ir::plan::Operator::Sort { from, .. }
                    | commonfabric_core_ir::plan::Operator::Window { from, .. }
                    | commonfabric_core_ir::plan::Operator::TextSearch { from, .. }
                    | commonfabric_core_ir::plan::Operator::Nearest { from, .. }
                    | commonfabric_core_ir::plan::Operator::RecomputedSearch { from, .. }
                    | commonfabric_core_ir::plan::Operator::Project {
                        from, filter: true, ..
                    }
                    | commonfabric_core_ir::plan::Operator::Map {
                        from,
                        sub_key: None,
                        ..
                    } => {
                        node = from.node;
                    }
                    _ => break,
                }
            }
            None
        });
        let field = out
            .fields
            .values()
            .next()
            .ok_or("missing output field")?
            .field;
        let (output, _) = self.query(actor, index, view, params)?;
        if let Some(Some(relation)) = scanned {
            let row = output.rows.get(i).ok_or("missing row")?;
            return Ok(Datum::new(
                Value::Reference(commonfabric_core_exec::Reference::Row(
                    commonfabric_core_exec::RowKey {
                        relation,
                        id: row.id,
                    },
                )),
                row.record.label.clone(),
            ));
        }
        if let [row] = output.rows.as_slice()
            && let Value::Array(rows) = &*row.field(field).map_err(debug)?.value
        {
            return rows.get(i).cloned().ok_or_else(|| "missing row".into());
        }
        Ok(output
            .rows
            .get(i)
            .ok_or("missing row")?
            .field(field)
            .map_err(debug)?
            .clone())
    }

    /// Runs a session's event, then the rules that its commit sets off.
    pub(super) fn send(
        &mut self,
        actor: usize,
        index: usize,
        handler: HandlerId,
        arg: Datum,
        cause: Cause<'_>,
    ) -> Result<Disposition> {
        self.rules.caused = false;
        let disposition = self.execute(actor, index, handler, arg, cause)?;
        if self.rules.caused
            && !matches!(
                disposition,
                Disposition::Refused { .. } | Disposition::Fault
            )
        {
            self.fire(actor, index, None)?;
        }
        Ok(disposition)
    }

    /// The label that the server gives to everything that a page sends for a
    /// person.
    pub(super) fn supplier(&mut self, actor: usize) -> Result<TimedLabel> {
        let person = &self.actors[self.session_principals[actor]].key;
        let label = client::supplied_label(person.did().to_string());
        self.labels.intern(label).map_err(debug)
    }

    /// Runs one event against the current snapshot and commits it. A rule's
    /// event commits together with its marker, or not at all.
    pub(super) fn execute(
        &mut self,
        actor: usize,
        index: usize,
        handler: HandlerId,
        mut arg: Datum,
        cause: Cause<'_>,
    ) -> Result<Disposition> {
        // The server gives all arguments of an event one label. It names the
        // person for an event of a page, and nobody for a call of a verb. What a
        // reviewed action shows comes from the view again and keeps its labels,
        // and a rule sends what it read.
        let supplied = match cause {
            Cause::Page => Some(self.supplier(actor)?),
            Cause::Verb => Some(self.labels.public()),
            Cause::Reviewed(_) | Cause::Rule(_) => None,
        };
        let from_view = matches!(
            &cause,
            Cause::Page | Cause::Reviewed(gesture::Surface::Template { .. })
        );
        let (review, firing) = match cause {
            Cause::Page | Cause::Verb => (None, None),
            Cause::Reviewed(review) => (Some(review), None),
            Cause::Rule(firing) => (None, Some(firing)),
        };
        let Some(role) = self.role(actor) else {
            return Ok(refused(ReasonClass::NotFound));
        };
        let plan = self.instances[index].plan.verified();
        let can_request = role.can_write()
            && firing.is_none_or(|f| self.role(f.cause) != Some(space::Role::Reader));
        let creator = firing.is_some_and(|f| !f.personal(&plan));
        let missing = |required| {
            if creator {
                ReasonClass::Role(required)
            } else {
                ReasonClass::missing_role(Some(role), required)
            }
        };
        let declared = space::declared_role(&plan, handler);
        if !space::admit_sender_verb(role, declared) {
            let required = declared.unwrap_or(space::Role::Reader);
            return Ok(refused(missing(required)));
        }
        // An event with an unavailable argument is refused (VIEW-84).
        if arg.reason().is_some() {
            return Ok(refused(ReasonClass::Invalid));
        }
        if let Some(label) = &supplied {
            value::relabel(&mut arg, label);
        }
        let mut snap = self.snapshot(actor, index)?;
        let plan = self.instances[index].plan.verified();
        let row = plan.handlers[&handler].argument_row_type;
        eval::event_fields(&plan, row, &mut arg, &mut self.labels).map_err(debug)?;
        // The creator signs nothing that a rule sends for them (VIEW-90).
        if firing.is_some_and(|firing| !firing.personal(&plan)) {
            snap.session.clear_session_key();
        }
        let mut edges = vec![];
        if commonfabric_core_exec::instances::visit_handles(
            &plan,
            plan.handlers[&handler].argument_row_type,
            &arg,
            &mut |id, interface| edges.push((id, interface)),
        )
        .is_err()
        {
            return Ok(refused(ReasonClass::Invalid));
        }
        for (id, interface) in edges {
            let Some(provider) = self.instances.iter().position(|i| i.id == *id.as_bytes()) else {
                return Ok(refused(ReasonClass::NotFound));
            };
            if !role.can_read() {
                return Ok(refused(ReasonClass::NotFound));
            }
            if self
                .project_instance(actor, index, &mut snap, provider, interface)
                .is_err()
            {
                return Ok(refused(ReasonClass::NotFound));
            }
        }
        if firing.is_none()
            && let Some(result) = self.dialog_command(actor, index, handler, &arg, &mut snap)?
        {
            return Ok(result);
        }
        let instance = &mut self.instances[index];
        let plan = instance.plan.verified();
        Frame::prepare_creations(&plan, &mut snap.world, &mut self.labels).map_err(debug)?;
        for id in plan.effects.keys() {
            snap.world
                .services
                .insert(*id, commonfabric_core_kernel::Recipient::Service);
        }
        let principal = self.actors[self.session_principals[actor]]
            .session
            .principal;
        let target = EventTarget {
            instance: instance.id,
            handler: handler.0,
            owning_row: firing.map(|f| f.marker()),
        };
        let positions = review
            .as_ref()
            .map(|_| self.store.reader()?.read(|s| s.image_positions()))
            .transpose()
            .map_err(debug)?;
        let nonce = positions.as_ref().map(|p| {
            commonfabric_core_identity::derive_child_seed(
                &self.seed,
                &format!("gesture/{actor}/{index}/{}/{}", p.generation, p.batch),
            )
        });
        let Admission::New(admission) = self
            .store
            .0
            .admission_mut()
            .admit(
                principal,
                target,
                nonce
                    .or_else(|| firing.map(|f| f.marker()))
                    .map(|n| n.to_vec()),
                self.time,
                self.time,
            )
            .map_err(debug)?
        else {
            if review.is_some() {
                return Ok(refused(ReasonClass::Evidence));
            }
            return Err("event admission failed".into());
        };
        let ingress = admission.ingress();
        let random =
            commonfabric_core_identity::derive_child_seed(&self.seed, &format!("random/{ingress}"));
        let definition = &plan.handlers[&handler];
        client::event_relations(&plan, definition.argument_row_type, &arg)
            .ok_or("invalid event arguments")?;
        let Value::Record(fields) = &*arg.value else {
            return Err("expected an event record".into());
        };
        let arguments = if firing.is_some() {
            vec![]
        } else {
            let wire = commonfabric_core_abi::Core::encode_event(&client::Event {
                subscription: 0,
                id: vec![],
                space: vec![],
                instance: instance.id.to_vec(),
                plan: plan.hash(),
                handler,
                target: None,
                causes: Default::default(),
                session_values: Default::default(),
                spare_values: Default::default(),
                created_at: self.time as f64,
                owning_row: None,
                provenance: Default::default(),
                arguments: fields.clone(),
                dependencies: vec![],
            })
            .ok_or("event encoding failed")?;
            let payload = argument_payload(&wire).ok_or("invalid event frame")?;
            // Check the wire shape before admission. The native runner supplies
            // the mock files themselves from the test's typed expressions.
            commonfabric_core_abi::Core::pending_arguments(payload, &self.labels.public())
                .ok_or("invalid event payload")?;
            vec![LoggedArgument {
                value: payload.to_vec(),
                label: self.public,
            }]
        };
        let mut shown = Vec::new();
        let evidence =
            if let (Some(surface), Some(nonce), Some(positions)) = (review, nonce, positions) {
                let signer = &self.actors[self.session_principals[actor]];
                use commonfabric_core_exec::cfc::ReviewTarget;
                let Ok(resolved) = ReviewTarget::resolve_row(&plan, handler, &snap.world) else {
                    self.store.0.admission_mut().release(&admission);
                    return Ok(refused(ReasonClass::Evidence));
                };
                let field = resolved.map(|(row, contract)| ReviewTarget {
                    plan: plan.hash(),
                    handler,
                    instance: instance.id,
                    row,
                    contract,
                    ingress,
                });
                let (binding, target, claimed) = match surface {
                    gesture::Surface::Template {
                        hash,
                        node,
                        owner,
                        contract,
                        mut disclosed,
                        acts,
                    } => {
                        // The test session signs the disclosure map. Bind the
                        // resolved acts too, including the identity of "here".
                        for (index, act) in acts.iter().enumerate() {
                            disclosed.insert(
                                format!("act-{index}"),
                                serde_json::to_string(&(act.space, act.verb, &act.terms))
                                    .map_err(debug)?,
                            );
                        }
                        shown = acts;
                        (
                            gesture::ActionTarget {
                                plan: plan.hash(),
                                handler,
                                instance: instance.id,
                                owner,
                                template: commonfabric_core_exec::cfc::review_hex(&hash),
                                action: node.to_string(),
                                disclosed,
                            },
                            gesture::Verification::Template(
                                Box::new(commonfabric_core_exec::cfc::TemplateTarget {
                                    plan: plan.hash(),
                                    handler,
                                    instance: instance.id,
                                    template: hash,
                                    node,
                                    owner,
                                    contract,
                                    ingress,
                                }),
                                field,
                            ),
                            None,
                        )
                    }
                    gesture::Surface::Named(surface) => {
                        let Some(target) = field else {
                            self.store.0.admission_mut().release(&admission);
                            return Ok(refused(ReasonClass::Evidence));
                        };
                        ((&target).into(), target.into(), Some(surface))
                    }
                };
                let mut challenge = gesture::Review::issue(
                    signer,
                    actor,
                    binding,
                    nonce,
                    &positions,
                    self.time as u64,
                    &arguments[0].value,
                );
                let signed = challenge.sign(signer, claimed)?;
                let evidence = signed.encode_evidence();
                if evidence.is_empty()
                    || challenge
                        .verify(signer, &mut snap.session, target, &signed, self.time as u64)
                        .is_err()
                {
                    self.store.0.admission_mut().release(&admission);
                    return Ok(refused(ReasonClass::Evidence));
                }
                Some(evidence)
            } else {
                None
            };
        let bindings = Default::default();
        let authority = Default::default();
        let mut eval = Evaluator::new(
            &plan,
            &snap.world,
            &snap.session,
            &snap.identity,
            &bindings,
            &authority,
        );
        let fuel = if let Some(firing) = firing {
            eval.trigger = Some(firing.label());
            eval.used = Some(&firing.used);
            firing.used.begin();
            plan.rules[&firing.rule].budget.fuel
        } else {
            eval.origin = EventOrigin::Session;
            eval.from_view = from_view;
            HANDLER_BASE_FUEL
        };
        let mut args = vec![arg];
        for &input in definition.state.values() {
            let value = eval.input(input, &mut self.labels);
            // A value that the test gives fails for another reason.
            if value.is_err()
                && !snap.world.inputs.contains_key(&input)
                && let Some(refusal) = eval.wish_refusal(input)
            {
                self.store.0.admission_mut().release(&admission);
                return Ok(refusal);
            }
            args.push(value.map_err(debug)?);
        }
        let mut cause = None;
        let mut returned = None;
        let (mut changes, mut disposition) = match eval.invoke(
            handler,
            args.clone(),
            ingress,
            &mut self.labels,
            fuel,
            &snap.display,
        ) {
            Ok((run, d)) => {
                if client::tab_lists::leaves_row(&plan, &run) {
                    self.store.0.admission_mut().release(&admission);
                    return Ok(refused(ReasonClass::Invalid));
                }
                if let Some(firing) = firing {
                    let result = commonfabric_core_exec::firing::returned(
                        &plan,
                        firing.rule,
                        &run,
                        &mut self.labels,
                    )
                    .map_err(debug)?;
                    returned = result
                        .map(|(value, label)| {
                            self.labels
                                .join_ids(firing.label(), &label)
                                .map(|label| (value, label))
                        })
                        .transpose()
                        .map_err(debug)?;
                }
                (run.changes, d)
            }
            Err(d) => {
                if (d == Disposition::Fault
                    || matches!(&d, Disposition::Refused { reason } if reason.class() == ReasonClass::Handler && reason.detail().is_none()))
                    && let Ok(run) =
                        eval.trace_handler(handler, args, ingress, &mut self.labels, fuel)
                    && let Err(error) = run.result
                {
                    cause = Some(debug(error.fault));
                }
                (vec![], d)
            }
        };
        let required = changes
            .iter()
            .filter_map(|entry| space::write_scope(&plan, &entry.change))
            .filter_map(|scope| space::needed_role(scope, declared))
            .fold(declared.unwrap_or(space::Role::Reader), space::Role::max);
        if role < required {
            self.store.0.admission_mut().release(&admission);
            return Ok(refused(missing(required)));
        }
        if firing.is_some() && !can_request {
            if firing.is_some_and(|f| {
                changes
                    .iter()
                    .any(|e| matches!(e.change, Change::Enqueue(id, _) if f.asks(&plan, id)))
            }) {
                self.store.0.admission_mut().release(&admission);
                return Ok(refused(ReasonClass::Budget));
            }
            changes.retain(|entry| !matches!(entry.change, Change::Enqueue(..)));
        }
        let mut creations = changes
            .iter()
            .filter(|e| matches!(e.change, Change::CreateInstance { .. }));
        let mut first = vec![];
        let child = if let Some(staged) = creations.next() {
            // The directory admits one checked creation per invocation, and
            // none for a rule's event.
            if firing.is_some() || creations.next().is_some() {
                changes.clear();
                disposition = refused(ReasonClass::Unsupported(Unsupported::Instance));
                None
            } else {
                let (mut pending, state) = instance
                    .stage_child(staged, &snap.world, &self.labels, &mut self.store)
                    .inspect_err(|_| self.store.0.admission_mut().release(&admission))?;
                let prepared = pending
                    .prepare(&mut self.store, principal)
                    .map_err(debug)
                    .inspect_err(|_| self.store.0.admission_mut().release(&admission))?;
                match prepared {
                    Ok(rows) => {
                        let labels = &mut self.labels;
                        let state =
                            children::Children::labeled(state, &pending, labels, &self.store)
                                .inspect_err(|_| {
                                    self.store.0.admission_mut().release(&admission)
                                })?;
                        first = rows;
                        Some((pending, state))
                    }
                    Err(class) => {
                        changes.clear();
                        disposition = refused(class);
                        None
                    }
                }
            }
        } else {
            None
        };
        if firing.is_some()
            && matches!(
                disposition,
                Disposition::Refused { .. } | Disposition::Fault
            )
        {
            self.store.0.admission_mut().release(&admission);
            return match cause {
                Some(cause) => Err(format!("fault: {cause}")),
                None => Ok(disposition),
            };
        }
        let mut membership = None;
        let mut space_changes = vec![];
        let mut touched = std::collections::BTreeSet::new();
        let mut initial_text = Map::new();
        let mut sends = vec![];
        for staged in &changes {
            // The durable edit consumes the preceding string. Seed the row
            // with that value even on the first write to a defaulted field.
            match (&staged.change, &staged.text) {
                (Change::Create(key, row), _) => {
                    for (&field, value) in &row.fields {
                        if plan.relations[&key.relation].fields[&field].storage
                            == StorageClass::CollaborativeText
                        {
                            initial_text.insert((key.clone(), field), value.clone());
                        }
                    }
                }
                (Change::Set(key, field, _), Some(TextWrite::Edit(_))) => {
                    if let Some(row) = snap.world.rows.get(key) {
                        initial_text.insert((key.clone(), *field), row.fields[field].clone());
                    }
                }
                _ => {}
            }
            let key = match &staged.change {
                Change::Set(k, ..)
                | Change::Remove(k)
                | Change::Create(k, _)
                | Change::MoveAfter(k, _) => k,
                Change::Space(action, subject) => {
                    let membership = membership.get_or_insert_with(|| {
                        space::HandlerMembership::new(
                            self.space_id,
                            false,
                            self.store.members(),
                            self.actors[self.session_principals[actor]].session,
                            Some(role),
                        )
                    });
                    match membership.prepare(*action, subject.as_ref(), &mut shown, nonce) {
                        Ok(change) => space_changes.push((plan.hash(), change)),
                        Err(reason) => {
                            self.store.0.admission_mut().release(&admission);
                            return Ok(Disposition::Refused { reason });
                        }
                    }
                    continue;
                }
                Change::CreateInstance { .. } => continue,
                Change::Enqueue(id, payload) if firing.is_some_and(|f| f.asks(&plan, *id)) => {
                    let (bytes, label) = match rules::agent_request(
                        &plan,
                        *id,
                        payload,
                        &snap.world,
                        &mut self.labels,
                        self.space_id,
                    ) {
                        Ok(request) => request,
                        Err(reason) => {
                            self.store.0.admission_mut().release(&admission);
                            return Ok(reason.disposition());
                        }
                    };
                    let label = self.labels.join_ids(&label, &staged.label).map_err(debug)?;
                    sends.push((*id, bytes, label, None));
                    continue;
                }
                Change::Enqueue(id, payload) => {
                    let origin = if firing.is_some() {
                        required.max(space::Role::Writer)
                    } else {
                        required
                    };
                    let needed = origin.max(space::response_role(&plan, plan.effects[id].receiver));
                    if role < needed {
                        continue;
                    }
                    let req = commonfabric_core_exec::outbox::native::Request::encode(
                        payload,
                        &mut self.labels,
                        None,
                    )
                    .ok_or("invalid fetch payload")?;
                    let label = self
                        .labels
                        .join_ids(&req.label, &staged.label)
                        .map_err(debug)?;
                    sends.push((*id, req.bytes, label, Some(needed)));
                    continue;
                }
                _ => return Err("unsupported non-row handler effect".into()),
            };
            touched.insert(key.clone());
        }
        let previous = snap.world.row_order.clone();
        apply_rows(&mut snap.world, &changes, &snap.partition.to_le_bytes());
        for (key, order) in &snap.world.row_order {
            if previous.get(key) != Some(order) {
                touched.insert(key.clone());
            }
        }
        let mut classes = LabelStore::open(&self.store).map_err(debug)?;
        // The synchronous driver admits no other step until commit. Durable
        // retry records take over once the event is queued.
        self.store.0.admission_mut().release(&admission);
        let refusal = match firing {
            Some(firing) => {
                let label = firing.refusal(&self.labels, principal)?;
                Some(self.labels.intern(label).map_err(debug)?)
            }
            None => None,
        };
        // The stored rows, because an event keeps each field that it does not
        // write, also one that it could not read (DATA-15).
        let written: std::collections::BTreeSet<_> = changes
            .iter()
            .filter_map(|entry| match &entry.change {
                Change::Set(key, field, _) => Some((key, *field)),
                _ => None,
            })
            .collect();
        let created: std::collections::BTreeSet<_> = changes
            .iter()
            .filter_map(|entry| match &entry.change {
                Change::Create(key, _) => Some(key),
                _ => None,
            })
            .collect();
        let mut prior = Map::new();
        for key in &touched {
            let def = &plan.relations[&key.relation];
            if def.scope == Scope::PerSession {
                continue;
            }
            let rel = RelationKey {
                lineage: plan.header.lineage,
                relation: key.relation,
            };
            let stored = self.store.read(|s| s.get(rel, key.id.as_bytes()));
            if let Some(mut stored) = stored.map_err(debug)? {
                stored.rewrite(def, created.contains(key));
                prior.insert(key.clone(), stored);
            }
        }
        let mut class = |v: &TimedLabel| -> Result<u32> {
            let label = self.labels.resolve(v).map_err(debug)?;
            if let Some(id) = classes.find_class(label) {
                return Ok(id);
            }
            classes
                .write(&mut self.store, |tx| tx.intern_class_shape(label))
                .map_err(debug)
        };
        let mut requests = vec![];
        for (id, bytes, label, response_role) in sends {
            let effect = &plan.effects[&id];
            let sink_id = content_hash(text(&effect.sink).as_bytes());
            requests.push(commonfabric_core_exec::outbox::OutboxRequest {
                sink_id,
                person: principal,
                site: commonfabric_core_ir::identity::SiteId(content_hash(&id.0.to_le_bytes())),
                ordinal: requests.len() as u64,
                payload_bytes: bytes,
                replay_key: Vec::new(),
                request_label: class(&label)?,
                expires_at_ms: i64::MAX,
                response_role,
                response_plan: None,
                response_target: EventTarget {
                    instance: instance.id,
                    handler: effect.receiver.0,
                    owning_row: firing.filter(|f| f.asks(&plan, id)).map(|f| f.marker()),
                },
            });
        }
        let mut records = vec![];
        let mut deletes = vec![];
        let public = self.public;
        let event = admission.queue(plan.hash().0, arguments, evidence, self.time, random);
        let mut edits = vec![];
        let mut columns = vec![];
        let mut flags = vec![];
        let mut personal_columns = vec![];
        let wished = directory::wish_columns(&plan, Some(&instance.source.lock));
        for key in touched {
            let rel = RelationKey {
                lineage: plan.header.lineage,
                relation: key.relation,
            };
            let def = &plan.relations[&key.relation];
            let part = partition(def.scope, snap.partition);
            let id = *key.id.as_bytes();
            let Some(row) = snap.world.rows.get(&key) else {
                if def.scope != Scope::PerSession {
                    deletes.push((rel, id));
                } else {
                    edits.push((key, None));
                }
                continue;
            };
            let order = snap.world.row_order.get(&key).cloned();
            if def.scope != Scope::PerSession {
                let prior = prior.remove(&key);
                let mut fields = Map::new();
                let mut field_labels = Map::new();
                let mut reference_labels = Map::new();
                let mut shared = false;
                let mut scoped = false;
                for (&k, v) in &row.fields {
                    let column = FieldUse {
                        relation: key.relation,
                        field: k,
                    };
                    let set = written.contains(&(&key, k));
                    if def.scope == Scope::PerSpace
                        && let Some(scope @ (Scope::PerUser | Scope::PerSession)) =
                            plan.interface.field_scopes.get(&column)
                    {
                        let field = &def.fields[&k];
                        let default = directory::column_default(&plan, field).map_err(debug)?;
                        if set || created.contains(&key) {
                            let value = directory::encode_column(&plan, field, v).map_err(debug)?;
                            if set || value != default || v.label != row.existence {
                                scoped = true;
                                let own = commonfabric_core_store::instances::Labeled {
                                    value,
                                    label: class(&v.label)?,
                                };
                                if *scope == Scope::PerSession {
                                    columns.push(((actor, key.clone(), k), own));
                                } else {
                                    personal_columns.push(((rel, id), snap.partition));
                                    flags.push((
                                        plan.header.lineage,
                                        directory::flag_key(&plan, &column),
                                        key.id,
                                        own,
                                    ));
                                }
                            }
                        }
                        directory::share_column(
                            (k, field),
                            (&mut fields, &mut field_labels),
                            &mut reference_labels,
                            default,
                            class(&row.existence)?,
                        );
                        continue;
                    }
                    shared |= set;
                    if !set
                        && let Some(stored) = &prior
                        && stored.has_stored(k.0, def.fields[&k].ty.optional)
                    {
                        if let Some(value) = stored.fields.get(&k.0) {
                            fields.insert(k.0, value.clone());
                        }
                        if let Some(&label) = stored.field_labels.get(&k.0) {
                            field_labels.insert(k.0, label);
                        }
                        if let Some(&labels) = stored.reference_labels.get(&k.0) {
                            reference_labels.insert(k.0, labels);
                        }
                        continue;
                    }
                    field_labels.insert(k.0, class(&v.label)?);
                    let v = initial_text.get(&(key.clone(), k)).unwrap_or(v);
                    if matches!(*v.value, Value::Undefined) {
                        continue;
                    }
                    fields.insert(
                        k.0,
                        client::encode_field(&plan, def.fields[&k].ty.ty, v).map_err(debug)?,
                    );
                }
                if scoped && !shared && !changes.iter().any(|e| matches!(&e.change, Change::Create(row, _) | Change::MoveAfter(row, _) if row == &key)) {
                    continue;
                }
                let labels = binding::RowLabels {
                    declared: public,
                    derived: public,
                    existence: class(&row.existence)?,
                    link: public,
                    integrity: public,
                };
                let mut stored = binding::Row {
                    id,
                    partition: part,
                    owner: owner(instance.id, principal.0, def.scope),
                    issuer: matches!(def.kind, RowKind::Statement { .. }).then_some(principal.0),
                    labels,
                    expiry: None,
                    version: ingress as i64,
                    occurrence: order.as_ref().map(|(n, _)| n.to_be_bytes().to_vec()),
                    fields,
                    field_labels,
                    reference_labels,
                    visibility: Default::default(),
                };
                let relation = key.relation;
                directory::label_absent(def, &mut stored, |field| {
                    let column = FieldUse { relation, field };
                    wished.contains(&column) || plan.interface.field_scopes.contains_key(&column)
                });
                records.push((rel, stored));
                continue;
            }
            edits.push((
                key,
                Some(SessionRow {
                    row: row.clone(),
                    order,
                }),
            ));
        }
        for entry in changes.iter().filter(|entry| entry.text.is_some()) {
            class(&entry.label)?;
        }
        let durable_change = !records.is_empty() || !deletes.is_empty() || !flags.is_empty();
        if let Some(firing) = firing {
            let outcome = match returned {
                Some((value, label)) => Outcome::Returned(value, class(&label)?),
                None if requests.is_empty() => {
                    let name = rules::call(&plan, firing.rule);
                    self.rules.note(format!("the event of {name} was refused"));
                    let label = refusal.as_ref().ok_or("missing refusal label")?;
                    let class_of_failure = match &disposition {
                        Disposition::Refused { reason } => reason.class(),
                        _ => ReasonClass::Unavailable,
                    };
                    Outcome::Failed(class_of_failure, class(label)?)
                }
                None => Outcome::Pending,
            };
            let mut request = None;
            for r in &requests {
                let id = commonfabric_core_exec::outbox::idempotency_key(
                    &snap.identity,
                    ingress,
                    r.site,
                    r.ordinal,
                );
                self.rules.wait(id, firing.cause);
                request.get_or_insert(id);
            }
            let relation = firing.relation(&plan);
            let marker = firing.record(
                &plan,
                instance.id,
                principal.0,
                self.time,
                class(firing.label())?,
                (request, outcome),
            );
            records.push((
                relation,
                marker.row(
                    &plan,
                    firing.rule,
                    self.store.indexes(relation).map_err(debug)?,
                ),
            ));
        }
        let owners = deletes.iter().map(|(_, id)| *id).collect();
        let markers = commonfabric_core_exec::firing::owned_markers(&plan, &owners, |marker| {
            let mut reader = self.store.reader()?;
            reader.read(|s| s.scan_relation(marker))
        })
        .map_err(debug)?;
        deletes.extend(markers);
        if !role.can_write()
            && (!flags.is_empty()
                || records
                    .iter()
                    .any(|(key, _)| plan.relations[&key.relation].scope == Scope::PerUser))
            && !self
                .store
                .reader()
                .map_err(debug)?
                .read(|s| {
                    directory::fits_personal(
                        s,
                        &plan,
                        (instance.id, false, principal),
                        &records,
                        &deletes,
                        &flags,
                    )
                })
                .map_err(debug)?
        {
            use commonfabric_core_store::schema::outcome::Limit;
            self.rules.storage_full = true;
            return Ok(Disposition::Refused {
                reason: Reason::limited(Limit::ValueBytes, binding::PERSONAL_BYTES),
            });
        }
        let mut sequencer = Sequencer::open(&mut self.store, Default::default()).map_err(debug)?;
        if let Disposition::Committed { positions, .. } = &mut disposition {
            let durable = sequencer.durable();
            let changed = |scope| {
                records
                    .iter()
                    .map(|(rel, _)| rel)
                    .chain(deletes.iter().map(|(rel, _)| rel))
                    .any(|r| plan.relations[&r.relation].scope == scope)
            };
            positions.space = durable.space_position
                + u64::from(
                    !space_changes.is_empty() || !first.is_empty() || changed(Scope::PerSpace),
                );
            positions.user = (changed(Scope::PerUser) || !flags.is_empty()).then(|| {
                durable
                    .partition_positions
                    .get(&snap.partition)
                    .copied()
                    .unwrap_or_default()
                    + 1
            });
        }
        let receipt = Receipt {
            not_kept: vec![],
            observation: None,
            event: None,
            request: None,
            generation: sequencer.durable().generation,
            disposition: disposition.clone(),
        };
        let mut overlay = EventOverlay::new(EventOutcome::Invocation {
            receipt: Box::new(receipt),
            applied: !matches!(
                disposition,
                Disposition::Refused { .. } | Disposition::Fault
            ),
        });
        let changes_members = !space_changes.is_empty();
        if changes_members {
            let previous = sequencer
                .store()
                .last_member_change()
                .map_err(debug)?
                .ok_or("missing founder")?
                .position;
            overlay
                .plane_records
                .push(commonfabric_core_store::log::PlaneRecord::Membership { previous });
        }
        overlay.personal_columns = personal_columns;
        for (lineage, site, owner, value) in flags {
            overlay
                .owned
                .push(commonfabric_core_store::sequencer::OwnedWrite {
                    lineage,
                    site,
                    owner,
                    value,
                });
        }
        overlay
            .remove_owned
            .extend(owners.iter().copied().map(Id::from_bytes));
        overlay.deletes = deletes;

        for (rel, mut stored) in records {
            stored.visibility = sequencer
                .store()
                .indexes(rel)
                .map_err(debug)?
                .into_iter()
                .map(|i| (i, stored.labels.existence))
                .collect();
            overlay.upserts.push((rel, stored));
        }
        overlay.upserts.extend(first);
        let mut options = BatchOptions {
            coarse_time_ms: self.time,
            ..Default::default()
        };
        let (child, created) = child.unzip();
        if changes_members || child.is_some() {
            options.write_plane = Some(Box::new(move |writer, _| {
                if let Some(batch) = writer.applied_batch(ingress, principal)? {
                    writer.apply_membership(principal, batch, &space_changes)?;
                }
                if let Some(child) = child {
                    child.commit(writer, ingress, principal)?;
                }
                Ok(())
            }));
        }
        self.rules.caused =
            changes_members || durable_change || !requests.is_empty() || created.is_some();
        let mut pending = Some(overlay);
        let report = commonfabric_core_exec::outbox::OutboxCheck {
            sinks: &self.effects.sinks,
        }
        .submit(
            &mut sequencer,
            vec![event],
            options,
            |_: &QueuedEvent, view: &mut OverlayView<'_>| {
                let mut overlay = pending.take().unwrap();
                for entry in &changes {
                    let (Change::Set(key, ..) | Change::Create(key, _)) = &entry.change else {
                        continue;
                    };
                    if entry.text.is_none()
                        || plan.relations[&key.relation].scope == Scope::PerSession
                        || !snap.world.rows.contains_key(key)
                    {
                        continue;
                    }
                    durable::stage(
                        view,
                        &mut overlay,
                        entry,
                        |address| Ok(text_field(plan.header.lineage, address)),
                        |label| {
                            self.labels
                                .resolve(label)
                                .ok()
                                .and_then(|shape| classes.find_class(shape))
                                .ok_or(binding::Error::Format("Missing text class"))
                        },
                    )?;
                }
                Ok((overlay, std::mem::take(&mut requests)))
            },
        )
        .map_err(|e| format!("commit: {e:?}"))?;
        if report.outcomes[0].1.applied() {
            if changes_members {
                self.members = self
                    .store
                    .members()
                    .snapshot()
                    .ok_or("missing members")?
                    .into_iter()
                    .map(Into::into)
                    .collect();
            }
            if let Some(state) = created {
                if instance.children.sends_events(&state) {
                    self.rules.note(
                        "`cf test` runs no event of an instance that a handler created, so its `once` and `agent` calls sent nothing"
                            .into(),
                    );
                }
                instance.children.insert(state);
            }
            instance
                .columns
                .retain(|(_, key, _), _| !owners.contains(key.id.as_bytes()));
            instance.columns.extend(columns);
            let rows = instance.sessions.entry(actor).or_default();
            let mut published = PlanKeys::new();
            for (k, edit) in edits {
                if plan.relations[&k.relation].presence() {
                    published.insert(k.relation);
                }
                if let Some(v) = edit {
                    rows.insert(k, v);
                } else {
                    rows.remove(&k);
                }
            }
            if !instance.rooms.is_empty() {
                if durable_change {
                    self.refresh_presence(index)?;
                }
                if !published.is_empty() {
                    self.publish_presence(actor, index, &published)?;
                }
            }
        }
        if let Some(cause) = cause {
            if disposition == Disposition::Fault {
                return Err(format!("fault: {cause}"));
            }
            self.handler_fault = Some(cause);
        }
        match &report.outcomes[0].1 {
            EventOutcome::Invocation { receipt, .. } => Ok(receipt.disposition.clone()),
            EventOutcome::Refused(reason) => Ok(reason.clone().disposition()),
            _ => Ok(disposition),
        }
    }
}
pub(super) fn refused(class: ReasonClass) -> Disposition {
    match Reason::from_class(class) {
        Some(reason) => Disposition::Refused { reason },
        None => Disposition::Fault,
    }
}

// The journal stores only the argument blob of a CRAB event. The native
// codec exports the frame encoder and argument decoder separately.
fn argument_payload(frame: &[u8]) -> Option<&[u8]> {
    fn blob<'a>(bytes: &mut &'a [u8]) -> Option<&'a [u8]> {
        let (length, tail) = bytes.split_at_checked(4)?;
        let (blob, rest) =
            tail.split_at_checked(u32::from_le_bytes(length.try_into().ok()?) as usize)?;
        *bytes = rest;
        Some(blob)
    }
    let mut body = frame.strip_prefix(b"CRAB\x01\x03")?.get(4..)?;
    for _ in 0..3 {
        blob(&mut body)?;
    }
    // Handler, creation time, and an absent owning row.
    let mut rest = body.get(4 + 8..)?.strip_prefix(&[0])?;
    blob(&mut rest)
}

#[cfg(test)]
fn compile_scenario(pattern: &str, test: &str) -> TestPlan {
    compile_modules(&[("main.tsx", pattern), ("main.test.ts", test)])
}

#[cfg(test)]
fn compile_modules(modules: &[(&str, &str)]) -> TestPlan {
    use commonfabric_core_compiler::{CompileRequest, LockMode, compile_test_bundle};

    compile_test_bundle(&CompileRequest {
        entry: "main.test.ts".into(),
        modules: modules
            .iter()
            .map(|&(path, source)| (path.into(), source.into()))
            .collect(),
        lock: None,
        lock_mode: LockMode::Init,
        edits: Default::default(),
        limits: Default::default(),
    })
    .unwrap()
}

#[test]
fn a_tested_pattern_has_evidence_for_the_functions_that_its_policy_names() {
    let plan = compile_scenario(
        include_str!("../../../server/tests/fixtures/released-total.tsx"),
        r#"import { test } from "@commonfabric/pattern-language/test";
import { Poll } from "./main.tsx";
export const total = test("total", t => {
  const ada = t.owner("Ada");
  const page = Poll({});
  return [ada.sees(page.total, "two")];
});"#,
    );
    let runner = setup::open(&plan, &plan.tests[0], [1; 32], None).unwrap();
    let plan = runner.instances[0].plan.verified();
    let named = plan.interface.transformations.iter();
    let endorsed = named.filter(|(id, _)| plan.endorsed_operation(**id).is_some());
    let endorsed: std::collections::BTreeSet<_> =
        endorsed.map(|(_, op)| op.symbol.clone()).collect();
    assert_eq!(endorsed, [Text::from("tally")].into());
}

#[cfg(test)]
fn check_created_titles(body: &str) {
    use commonfabric_core_reference::plan_exec as reference;

    let plan = compile_scenario(
        &r#"import { handler, pattern, PatternState } from "@commonfabric/pattern-language";
type State = { items: { titles: string[]; note?: string }[] };
const add = handler<{ note?: string }, State>((draft, s) => {
  BODY
});
export default pattern((s: PatternState<State>) => ({ add: add(s), items: s.items }));"#
            .replace("BODY", body),
        r#"import { test } from "@commonfabric/pattern-language/test";
import List from "./main.tsx";
export const add = test("create a row", t => {
  const ada = t.owner("Ada");
  const app = List({ items: [] });
  return [ada.sends(app.add, {})];
});"#,
    );
    let mut runner = setup::open(&plan, &plan.tests[0], [1; 32], None).unwrap();
    let snap = runner.snapshot(0, 0).unwrap();
    let decl = runner.instances[0].declaration(0).unwrap();
    let handler = decl.handler("add").unwrap();
    let items = decl.relation("items").unwrap();
    let titles = decl.field(items, "titles").unwrap();
    let labels = &mut runner.labels;
    let public = labels.public();

    // Only membership and `titles` have a write policy. Creating a row
    // without a note must succeed without consulting a policy for it.
    let write = WritePolicy {
        ceiling: public.clone(),
        integrity: None,
    };
    let world = World {
        destinations: [
            (Destination::Membership(items), write.clone()),
            (Destination::Field(items, titles), write),
        ]
        .into(),
        ..Default::default()
    };
    let write = reference::WritePolicy {
        ceiling: public.clone(),
        integrity: None,
    };
    let time = reference::Value::Time(super::START / 1000);
    let time = reference::Datum::new(time, public.clone());
    let oracle = reference::World {
        context: [(ContextValue::Time, time)].into(),
        destinations: [
            (reference::Destination::Membership(items), write.clone()),
            (reference::Destination::Field(items, titles), write),
        ]
        .into(),
        ..Default::default()
    };
    let event = Datum::new(Value::Record(Default::default()), public.clone());
    let input = reference::Datum::new(reference::Value::Record(Map::new()), public);
    let actual = Evaluator::new(
        &decl.plan,
        &world,
        &snap.session,
        &snap.identity,
        &Map::new(),
        &Map::new(),
    )
    .trace_handler(handler, vec![event], 1, labels, HANDLER_BASE_FUEL)
    .unwrap();
    let expected = reference::interpret_handler(
        decl.plan.executable(),
        handler,
        vec![input],
        &reference::Environment {
            delegate: None,
            origin: Default::default(),
            world: &oracle,
            clearance: snap.session.clearance(),
            reader: None,
            library: &Map::new(),
            identity: &snap.identity,
            ingress: 1,
        },
        labels,
        HANDLER_BASE_FUEL,
    )
    .unwrap();
    assert_eq!(actual.result.unwrap().label, expected.result.unwrap().label);
    assert_eq!(actual.changes.len(), 1);
    assert_eq!(expected.changes.len(), 1);
    assert_eq!(actual.changes[0].label, expected.changes[0].label);
    let (Change::Create(key, row), reference::Change::Create(other_key, other)) =
        (&actual.changes[0].change, &expected.changes[0].change)
    else {
        panic!("expected row creation");
    };
    assert_eq!(key.relation, items);
    assert_eq!(other_key.relation, items);
    assert_eq!(key.id, other_key.id);
    assert_eq!(row.existence, other.existence);
    assert_eq!(row.fields.len(), 1);
    assert_eq!(other.fields.len(), 1);
    assert_eq!(row.fields[&titles].label, other.fields[&titles].label);
    let (Value::Array(values), reference::Value::Array(others)) =
        (&*row.fields[&titles].value, &*other.fields[&titles].value)
    else {
        panic!("expected title arrays");
    };
    assert_eq!(values.len(), 1);
    assert_eq!(others.len(), 1);
    assert_eq!(values[0].label, others[0].label);
    assert_eq!(*values[0].value, Value::Text("open".into()));
    assert_eq!(*others[0].value, reference::Value::Text("open".into()));
    assert_eq!(actual.fuel_used, expected.fuel_used);
    assert_eq!(actual.fuel_label, expected.fuel_label);
}

// The executors stage the first rows as plain data. The host that commits the
// creation reads the lists from it (DATA-32).
#[test]
fn both_engines_stage_the_first_rows_of_a_new_instance() {
    for (body, created) in [
        ("CREATE", 1),
        (
            r#"for (const text of ["no", "yes", "no"]) { if (text === "yes") { CREATE break; } }"#,
            1,
        ),
        (
            "for (let i = 0; i < 9; i++) { if (i < 2) continue; CREATE return; }",
            1,
        ),
        (
            "let i = 0; while (i < 9) { i++; if (i === 4) { CREATE break; } }",
            1,
        ),
        ("do { CREATE } while (!more);", 1),
        ("for (const text of [\"a\", \"b\"]) { CREATE }", 2),
        ("let i = 0; do { i++; CREATE } while (i < 3);", 3),
    ] {
        stage_first_rows(body, created);
    }
}

#[cfg(test)]
fn stage_first_rows(body: &str, created: usize) {
    use commonfabric_core_ir::plan::LibraryOpId;
    use commonfabric_core_oplib::collections::Family;
    use commonfabric_core_reference::plan_exec as reference;
    use commonfabric_core_verify::BootstrapLibraryOp;

    macro_rules! shape {
        ($name:ident, $module:path) => {
            fn $name(value: &$module, public: &TimedLabel) -> String {
                use $module as V;
                let inner = |v: &V| $name(v, public);
                match value {
                    V::Record(fields) => fields
                        .iter()
                        .map(|(id, v)| {
                            assert_eq!(v.label, *public);
                            format!("{id}={}", inner(&v.value))
                        })
                        .collect::<Vec<_>>()
                        .join(" "),
                    V::Array(items) => items
                        .iter()
                        .map(|v| {
                            assert_eq!(v.label, *public);
                            format!("[{}]", inner(&v.value))
                        })
                        .collect(),
                    V::Text(v) => text(v),
                    V::Bool(v) => v.to_string(),
                    other => panic!("{other:?}"),
                }
            }
        };
    }
    shape!(actual_shape, Value);
    shape!(expected_shape, reference::Value);

    let source = r#"import { type Default, handler, type InstanceRef, pattern, type PatternState, UI } from "@commonfabric/pattern-language";
interface Line { text: string; done: Default<boolean, false>; by?: string }
export const Card = pattern((s: PatternState<{ lines: Default<Line[], []> }>) => ({ total: s.lines.length, [UI]: <p>card</p> }));
type Ref = InstanceRef<{ total: number }>;
type State = { cards: { card: Ref }[] };
const add = handler<{ more: boolean }, State>(({ more }, s) => { BODY });
export default pattern((s: PatternState<State>) => ({ add: add(s), totals: s.cards.map(c => c.card.total) }));"#
        .replace("BODY", body)
        .replace(
            "CREATE",
            r#"const card: Ref = Card({ lines: [{ text: "one" }, { text: "two", done: more, by: "Bo" }] }); s.cards.push({ card });"#,
        );
    // The host admits one creation in an event.
    let (refused, totals) = if created > 1 {
        (r#".refused("unsupported")"#, "[]")
    } else {
        ("", "[2]")
    };
    let test = r#"import { test } from "@commonfabric/pattern-language/test";
import List from "./main.tsx";
export const add = test("create a card", t => {
  const ada = t.owner("Ada");
  const app = List({ cards: [] });
  return [ada.sends(app.add, { more: true })REFUSED, ada.sees(app.totals, TOTALS)];
});"#
        .replace("REFUSED", refused)
        .replace("TOTALS", totals);
    let plan = compile_scenario(&source, &test);
    let mut runner = setup::open(&plan, &plan.tests[0], [1; 32], None).unwrap();
    for step in &plan.tests[0].steps {
        runner.step(&step.action).unwrap();
    }
    let snap = runner.snapshot(0, 0).unwrap();
    let decl = runner.instances[0].declaration(1).unwrap();
    let handler = decl.handler("add").unwrap();
    let cards = decl.relation("cards").unwrap();
    let card = decl.field(cards, "card").unwrap();
    let (&site, _) = decl.plan.sub_plans.first_key_value().unwrap();
    let argument = decl.plan.handlers[&handler].argument_row_type;
    let TypeDef::Row { fields } = &decl.plan.types[argument.0 as usize] else {
        panic!("expected an event row");
    };
    let more = fields.first_key_value().unwrap().0.0;
    let state: Vec<_> = decl.plan.handlers[&handler]
        .state
        .values()
        .copied()
        .collect();
    let labels = &mut runner.labels;
    let public = labels.public();

    let world = World {
        destinations: [
            Destination::Membership(cards),
            Destination::Field(cards, card),
            Destination::Instance(site),
        ]
        .map(|sink| {
            let ceiling = public.clone();
            let integrity = None;
            (sink, WritePolicy { ceiling, integrity })
        })
        .into(),
        inputs: snap.world.inputs.clone(),
        ..Default::default()
    };
    let time = reference::Value::Time(super::START / 1000);
    let time = reference::Datum::new(time, public.clone());
    let oracle = reference::World {
        context: [(ContextValue::Time, time)].into(),
        destinations: [
            reference::Destination::Membership(cards),
            reference::Destination::Field(cards, card),
            reference::Destination::Instance(site),
        ]
        .map(|sink| {
            let ceiling = public.clone();
            let integrity = None;
            (sink, reference::WritePolicy { ceiling, integrity })
        })
        .into(),
        ..Default::default()
    };
    // The handler receives its collection as a handle, which neither
    // executor reads for this body.
    let mut events = vec![Datum::new(
        Value::Record([(more, Datum::new(Value::Bool(true), public.clone()))].into()),
        public.clone(),
    )];
    let mut inputs = vec![reference::Datum::new(
        reference::Value::Record(
            [(
                more,
                reference::Datum::new(reference::Value::Bool(true), public.clone()),
            )]
            .into(),
        ),
        public.clone(),
    )];
    for input in state {
        let id = world.inputs[&input].0.id;
        events.push(Datum::new(
            Value::Reference(commonfabric_core_exec::Reference::Handle(id)),
            public.clone(),
        ));
        inputs.push(reference::Datum::new(
            reference::Value::Reference(reference::Reference::Handle(id)),
            public.clone(),
        ));
    }
    let actual = Evaluator::new(
        &decl.plan,
        &world,
        &snap.session,
        &snap.identity,
        &Map::new(),
        &Map::new(),
    )
    .trace_handler(handler, events, 1, labels, HANDLER_BASE_FUEL)
    .unwrap();
    // The library operations that the loops call.
    let library = Map::from(
        [
            (
                BootstrapLibraryOp::StringLess,
                reference::LibraryOp::String("less"),
            ),
            (
                BootstrapLibraryOp::StringGreater,
                reference::LibraryOp::String("greater"),
            ),
            (
                BootstrapLibraryOp::ArrayLength,
                reference::LibraryOp::Collection(Family::Array, "length"),
            ),
        ]
        .map(|(id, operation)| (LibraryOpId(id as u32), operation)),
    );
    let expected = reference::interpret_handler(
        decl.plan.executable(),
        handler,
        inputs,
        &reference::Environment {
            origin: Default::default(),
            delegate: None,
            world: &oracle,
            clearance: snap.session.clearance(),
            reader: None,
            library: &library,
            identity: &snap.identity,
            ingress: 1,
        },
        labels,
        HANDLER_BASE_FUEL,
    )
    .unwrap();
    assert_eq!(actual.result.unwrap().label, expected.result.unwrap().label);
    // Each creation is followed by the row that refers to the instance.
    assert_eq!(actual.changes.len(), 2 * created, "{body}");
    assert_eq!(expected.changes.len(), 2 * created, "{body}");
    let mut ids = std::collections::BTreeSet::new();
    let others = expected.changes.chunks(2);
    for (staged, others) in actual.changes.chunks(2).zip(others) {
        let (
            Change::CreateInstance { target, instance },
            reference::Change::CreateInstance {
                target: other,
                instance: created,
            },
        ) = (&staged[0].change, &others[0].change)
        else {
            panic!("expected an instance creation");
        };
        let (
            Value::Reference(commonfabric_core_exec::Reference::Pattern { bindings, .. }),
            reference::Value::Reference(reference::Reference::Pattern {
                bindings: others, ..
            }),
        ) = (&*target.value, &*other.value)
        else {
            panic!("expected a pattern reference");
        };
        assert_eq!((bindings.len(), others.len()), (1, 1));
        let (input, value) = bindings.first_key_value().unwrap();
        let first = actual_shape(&value.value, &public);
        assert_eq!(first, expected_shape(&others[input].value, &public));
        for part in ["[", "=one", "=false", "=two", "=true", "=Bo"] {
            assert!(first.contains(part), "{first}");
        }
        assert_eq!(target.label, other.label);
        assert_eq!(instance.label, created.label);
        let (
            Value::Reference(commonfabric_core_exec::Reference::Handle(id)),
            reference::Value::Reference(reference::Reference::Handle(other)),
        ) = (&*instance.value, &*created.value)
        else {
            panic!("expected an instance handle");
        };
        assert_eq!(id, other);
        ids.insert(id);
    }
    assert_eq!(ids.len(), created, "{body}");
    assert_eq!(actual.fuel_used, expected.fuel_used);
    assert_eq!(actual.fuel_label, expected.fuel_label);
}

#[test]
fn projection_faults_only_when_the_void_guard_throws() {
    let plan = compile_scenario(
        r#"import { pattern, PatternState } from "@commonfabric/pattern-language";
export default pattern((s: PatternState<{ bad: boolean }>) => {
  const guard = (bad: boolean): void => { if (bad) throw new Error("bad"); };
  guard(s.bad);
  return { ok: true };
});"#,
        r#"import { test } from "@commonfabric/pattern-language/test";
import App from "./main.tsx";
export const check = test("guard a projection", t => {
  const ada = t.owner("Ada");
  const good = App({ bad: false });
  const bad = App({ bad: true });
  return [ada.sees(good.ok, true), ada.sees(bad.ok, true)];
});"#,
    );
    let test = &plan.tests[0];
    let mut runner = setup::open(&plan, test, [1; 32], None).unwrap();
    runner.step(&test.steps[0].action).unwrap();
    assert_eq!(
        runner.step(&test.steps[1].action).unwrap_err(),
        "query refused: handler"
    );
}

#[test]
fn a_failed_value_carries_the_label_of_what_it_read() {
    use commonfabric_core_ir::plan::UnavailableReason;
    let plan = compile_scenario(
        r#"import { type Confidential, isUnavailable, pattern, type PatternState,
  type Principal, type UserRole } from "@commonfabric/pattern-language";
type State = {
  staff: Principal[];
  open: string;
  code: Confidential<string, readonly [UserRole<"staff">]>;
};
const first = (code: string): string => {
  if (code === "") throw new Error("empty");
  return code.slice(0, 1);
};
export default pattern((s: PatternState<State>) => ({
  code: first(s.code),
  state: isUnavailable(first(s.code)) ? "failed" : "fine",
  open: s.open.slice(0, 1),
}));"#,
        r#"import { test } from "@commonfabric/pattern-language/test";
import App from "./main.tsx";
export const check = test("read a code", t => {
  const ada = t.owner("Ada");
  const sam = t.writer("Sam");
  const lin = t.reader("Lin");
  const failed = App({ staff: [sam], open: "xy", code: "" });
  const fine = App({ staff: [sam], open: "xy", code: "ab" });
  return [
    sam.sees(failed.open, "x"),
    sam.sees(failed.state, "failed"),
    sam.sees(fine.code, "a"),
    lin.sees(failed.code, "a"),
    lin.sees(fine.code, "a"),
    lin.sees(failed.open, "x"),
    lin.sees(fine.open, "x"),
  ];
});"#,
    );
    let test = &plan.tests[0];
    let mut runner = setup::open(&plan, test, [1; 32], None).unwrap();
    for step in &test.steps[..3] {
        runner.step(&step.action).unwrap();
    }
    // A viewer who may not read the code is told the same in both cases
    // (VIEW-83).
    let refused = [3, 4].map(|step| runner.step(&test.steps[step].action).unwrap_err());
    assert_eq!(refused, ["query refused: label"; 2]);
    for step in [5, 6] {
        runner.step(&test.steps[step].action).unwrap();
    }
    let mut read = |index: usize| {
        let decl = runner.instances[index].declaration(0).unwrap();
        let view = decl.output("code").unwrap();
        let fields = &decl.plan.interface.outputs[&view].fields;
        let field = fields
            .values()
            .find(|f| f.name.current == Text::from("code"))
            .unwrap()
            .field;
        let (output, _) = runner.query(1, index, view, None).unwrap();
        output.rows[0].field(field).unwrap().clone()
    };
    let [failed, fine] = [read(0), read(1)];
    assert_eq!(*failed.value, Value::Reason(UnavailableReason::Error));
    assert_eq!(*fine.value, Value::Text("a".into()));
    let shown = |label| {
        runner
            .labels
            .resolve(label)
            .unwrap()
            .confidentiality()
            .to_vec()
    };
    assert_eq!(shown(&failed.label), shown(&fine.label));
    assert!(!shown(&failed.label).is_empty());
}

#[test]
fn a_guard_on_a_child_that_failed_as_a_whole_has_the_label_of_the_child() {
    let plan = compile_modules(&[
        (
            "door.tsx",
            r#"import { type Confidential, pattern, type PatternState,
  type Principal, type UserRole } from "@commonfabric/pattern-language";
type State = {
  staff: Principal[];
  code: Confidential<string, readonly [UserRole<"staff">]>;
};
const check = (code: string): void => {
  if (code === "") throw new Error("empty");
};
export const Door = pattern((s: PatternState<State>) => {
  check(s.code);
  return { ok: true };
});"#,
        ),
        (
            "main.tsx",
            r#"import { type InstanceRef, isUnavailable, pattern, type PatternState }
  from "@commonfabric/pattern-language";
type Door = { ok: boolean };
export default pattern((s: PatternState<{ door: InstanceRef<Door> }>) => ({
  state: isUnavailable(s.door.ok) ? "failed" : "fine",
}));"#,
        ),
        (
            "main.test.ts",
            r#"import { test } from "@commonfabric/pattern-language/test";
import { Door } from "./door.tsx";
import App from "./main.tsx";
export const check = test("ask about a door", t => {
  const ada = t.owner("Ada");
  const sam = t.writer("Sam");
  const shut = Door({ staff: [sam], code: "" });
  const open = Door({ staff: [sam], code: "ab" });
  const failed = App({ door: shut });
  const fine = App({ door: open });
  return [sam.sees(failed.state, "failed"), sam.sees(fine.state, "fine")];
});"#,
        ),
    ]);
    let test = &plan.tests[0];
    let mut runner = setup::open(&plan, test, [1; 32], None).unwrap();
    for step in &test.steps {
        runner.step(&step.action).unwrap();
    }
    let mut label = |index: usize| {
        let decl = runner.instances[index].declaration(0).unwrap();
        let view = decl.output("state").unwrap();
        let fields = &decl.plan.interface.outputs[&view].fields;
        let field = fields
            .values()
            .find(|f| f.name.current == Text::from("state"))
            .unwrap()
            .field;
        let (output, _) = runner.query(1, index, view, None).unwrap();
        let label = output.rows[0].field(field).unwrap().label.clone();
        let label = runner.labels.resolve(&label).unwrap();
        label.confidentiality().to_vec()
    };
    let [failed, fine] = [label(2), label(3)];
    assert_eq!(failed, fine);
    assert!(!failed.is_empty());
}

#[test]
fn a_guard_before_a_slice_can_refuse_the_page() {
    let plan = compile_scenario(
        r#"import { pattern, PatternState } from "@commonfabric/pattern-language";
interface State { bad: boolean; items: { title: string }[] }
export default pattern((s: PatternState<State>) => {
  const guard = (bad: boolean): void => { if (bad) throw new Error("bad"); };
  guard(s.bad);
  return { page: s.items.slice(0, 1) };
});"#,
        r#"import { test } from "@commonfabric/pattern-language/test";
import App from "./main.tsx";
export const check = test("guard a page", t => {
  const ada = t.owner("Ada");
  const good = App({ bad: false, items: [{ title: "first" }, { title: "second" }] });
  const bad = App({ bad: true, items: [{ title: "first" }, { title: "second" }] });
  return [
    ada.sees(good.page, [{ title: "first" }]),
    ada.sees(bad.page, [{ title: "first" }]),
  ];
});"#,
    );
    let test = &plan.tests[0];
    let mut runner = setup::open(&plan, test, [1; 32], None).unwrap();
    runner.step(&test.steps[0].action).unwrap();
    assert_eq!(
        runner.step(&test.steps[1].action).unwrap_err(),
        "query refused: handler"
    );
}

#[test]
fn collection_replay_shares_a_captured_set_across_filter_rows() {
    let pattern = r#"import { pattern, PatternState } from "@commonfabric/pattern-language";
interface State { items: { title: string }[] }
export default pattern((s: PatternState<State>) => {
  const seen = new Set<string>();
  const mark = (xs: Set<string>, title: string) => xs.add(title).size;
  return { page: s.items.filter(r => COUNT === 1) };
});"#;
    let scenario = r#"import { test } from "@commonfabric/pattern-language/test";
import App from "./main.tsx";
export const check = test("share the set across rows", t => {
  const ada = t.owner("Ada");
  const app = App({ items: [{ title: "x" }, { title: "y" }] });
  return [ada.sees(app.page, [{ title: "x" }])];
});"#;
    for count in ["seen.add(r.title).size", "mark(seen, r.title)"] {
        let plan = compile_scenario(&pattern.replace("COUNT", count), scenario);
        let test = &plan.tests[0];
        let mut runner = setup::open(&plan, test, [1; 32], None).unwrap();
        runner.step(&test.steps[0].action).unwrap();
    }
}

#[cfg(test)]
fn check_first_item_page(body: &str) {
    let pattern = r#"import { pattern, PatternState } from "@commonfabric/pattern-language";
interface State { items: { title: string }[] }
export default pattern((s: PatternState<State>) => {
  BODY
});"#;
    let scenario = r#"import { test } from "@commonfabric/pattern-language/test";
import App from "./main.tsx";
export const check = test("return only the first item", t => {
  const ada = t.owner("Ada");
  const app = App({ items: [{ title: "x" }, { title: "z" }] });
  return [ada.sees(app.page, [{ title: "x" }])];
});"#;
    let plan = compile_scenario(&pattern.replace("BODY", body), scenario);
    let test = &plan.tests[0];
    let mut runner = setup::open(&plan, test, [1; 32], None).unwrap();
    runner.step(&test.steps[0].action).unwrap();
}

#[test]
fn collection_replay_keeps_the_slice_bound_before_a_local_assignment() {
    check_first_item_page(
        "let limit = 1;
  const page = s.items.slice(0, limit);
  [2].forEach(n => { limit = n; });
  return { page };",
    );
}

#[test]
fn collection_replay_destructures_named_filter_parameters() {
    check_first_item_page(
        r#"const match = ({ title }: { title: string }) => title === "x";
  const page = s.items.filter(match);
  return { page };"#,
    );
}

#[test]
fn collection_replay_keeps_the_index_after_a_destructured_parameter() {
    check_first_item_page(
        r#"const match = ({ title }: { title: string }, i: number) => title === "x" && i === 0;
  return { page: s.items.filter(match) };"#,
    );
}

#[cfg(test)]
fn check_conditional_page(expression: &str) {
    let pattern = r#"import { pattern, PatternState } from "@commonfabric/pattern-language";
interface State { enabled: boolean; items: { title: string }[] }
export default pattern((s: PatternState<State>) => {
  const end = (enabled: boolean): number => {
    if (!enabled) throw new Error("off");
    return 1;
  };
  return { page: EXPRESSION };
});"#;
    let scenario = r#"import { test } from "@commonfabric/pattern-language/test";
import App from "./main.tsx";
export const check = test("slice only when enabled", t => {
  const ada = t.owner("Ada");
  const off = App({ enabled: false, items: [{ title: "x" }] });
  const on = App({ enabled: true, items: [{ title: "x" }, { title: "y" }] });
  return [ada.sees(off.page, []), ada.sees(on.page, [{ title: "x" }])];
});"#;
    let plan = compile_scenario(&pattern.replace("EXPRESSION", expression), scenario);
    let test = &plan.tests[0];
    let mut runner = setup::open(&plan, test, [1; 32], None).unwrap();
    for step in &test.steps {
        runner.step(&step.action).unwrap();
    }
}

#[test]
fn collection_replay_skips_the_slice_bound_when_disabled() {
    check_conditional_page("s.enabled ? s.items.slice(0, end(s.enabled)) : []");
}

#[test]
fn collection_replay_types_an_empty_consequent_from_the_slice() {
    check_conditional_page("!s.enabled ? [] : s.items.slice(0, 1)");
}

#[test]
fn collection_snapshot_widens_set_elements() {
    check_first_item_page(
        "const a = new Set<number>();
  a.add(1);
  const b = new Set<number | undefined>(a);
  return { page: s.items.slice(0, b.size) };",
    );
}

#[test]
fn collection_snapshot_widens_spread_elements() {
    check_first_item_page(
        "const a = new Set<number>();
  a.add(1);
  const b: (number | undefined)[] = [...a];
  return { page: s.items.slice(0, b.at(0) ?? 0) };",
    );
}

#[test]
fn collection_replay_preserves_slice_bound_writes_before_filtering() {
    check_first_item_page(
        r#"const seen = new Set<string>();
  seen.add("y");
  return { page: s.items.slice(0, seen.add("x").size).filter(r => seen.has(r.title)) };"#,
    );
}

#[test]
fn collection_replay_preserves_a_bound_that_reads_rows_and_writes_a_capture() {
    check_first_item_page(
        r#"const seen = new Set<string>();
  return { page: s.items.slice(0, seen.add(s.items.length === 2 ? "x" : "z").size).filter(r => seen.has(r.title)) };"#,
    );
}

#[test]
fn collection_replay_preserves_guard_writes_before_slicing() {
    check_first_item_page(
        r#"const seen = new Set<string>();
  return { page: seen.add("x").size === 1 ? s.items.slice(0, seen.size) : [] };"#,
    );
}

#[test]
fn collection_replay_preserves_a_named_filter_returned_by_alias() {
    check_first_item_page(
        r#"const match = (r: { title: string }) => r.title === "x";
  const page = s.items.filter(match);
  return { page };"#,
    );
}

#[test]
fn collection_replay_preserves_an_indexed_filter_returned_by_alias() {
    check_first_item_page("const page = s.items.filter((r, i) => i === 0); return { page };");
}

#[test]
fn collection_replay_renders_a_keyed_filter_after_an_earlier_add() {
    let plan = compile_scenario(
        r#"import { pattern, PatternState, UI } from "@commonfabric/pattern-language";
interface State { items: { title: string }[] }
export default pattern((s: PatternState<State>) => {
  const seen = new Set<string>();
  seen.add("x");
  const page = s.items.filter(r => seen.has(r.title));
  return { [UI]: <ul role="list" aria-label="Page">{page.map(r => <li>{r.title}</li>)}</ul> };
});"#,
        r#"import { test, control } from "@commonfabric/pattern-language/test";
import App from "./main.tsx";
export const check = test("filter after adding the title", t => {
  const ada = t.owner("Ada");
  const app = App({ items: [{ title: "y" }, { title: "x" }] });
  return [ada.sees(control("list", "Page").textContent, "x")];
});"#,
    );
    let test = &plan.tests[0];
    let mut runner = setup::open(&plan, test, [1; 32], None).unwrap();
    runner.step(&test.steps[0].action).unwrap();
}

#[test]
fn a_filtered_page_reads_a_captured_set_before_a_later_add() {
    let pattern = r#"import { pattern, PatternState } from "@commonfabric/pattern-language";
interface State { items: { title: string }[] }
export default pattern((s: PatternState<State>) => {
  const seen = new Set<string>();
  const page = s.items.filter(r => seen.has(r.title)).slice(0, 1);
  MUTATION
  return { page };
});"#;
    let scenario = r#"import { test } from "@commonfabric/pattern-language/test";
import App from "./main.tsx";
export const check = test("filter before adding the title", t => {
  const ada = t.owner("Ada");
  const app = App({ items: [{ title: "x" }] });
  return [ada.sees(app.page, [])];
});"#;
    for mutation in [
        r#"seen.add("x");"#,
        r#"const mark = (): void => { seen.add("x"); };
  if (s.items.length > 0) mark();"#,
    ] {
        let plan = compile_scenario(&pattern.replace("MUTATION", mutation), scenario);
        let test = &plan.tests[0];
        let mut runner = setup::open(&plan, test, [1; 32], None).unwrap();
        runner.step(&test.steps[0].action).unwrap();
    }
}

#[test]
fn both_engines_visit_appended_items_in_for_of() {
    check_created_titles(
        r#"const xs = [1];
  let seen = 0;
  for (const n of xs) {
    seen += n;
    if (n === 1) xs.push(2);
  }
  s.items.push({ titles: [seen === 3 ? "open" : "missing"] });"#,
    );
}

#[test]
fn both_engines_use_the_initial_length_for_array_map() {
    check_created_titles(
        r#"const xs = [1];
  const mapped = xs.map(n => { if (n === 1) xs.push(2); return n; });
  s.items.push({ titles: [xs.length === 2 && mapped.length === 1 ? "open" : "missing"] });"#,
    );
}

#[test]
fn both_engines_match_signed_zero_in_union_keyed_sets_and_maps() {
    check_created_titles(
        r#"const set = new Set<number | string>();
  const map = new Map<number | string, boolean>();
  set.add(-0);
  map.set(-0, true);
  const found = set.has(0) && map.has(0) && (map.get(0) ?? false);
  set.add(0);
  map.set(0, false);
  const updated = !(map.get(-0) ?? true);
  const removed = set.delete(0) && map.delete(0) && !set.has(-0) && !map.has(-0);
  s.items.push({ titles: [found && updated && removed ? "open" : "missing"] });"#,
    );
}

/// Only a division shows the sign of a zero.
#[test]
fn both_engines_keep_a_negative_zero_key_as_zero() {
    check_created_titles(
        r#"const zero = -0;
  const listed = new Set([zero, 0]);
  const added = new Set<number>();
  added.add(zero);
  const map = new Map<number, number>();
  map.set(zero, zero);
  const keys = [...listed, ...added, ...map.keys()];
  const kept = keys.length === 3 && keys.every(key => 1 / key > 0);
  const signed = [zero, ...map.values()].every(value => 1 / value < 0);
  const optional = new Set<number | undefined>();
  optional.add(zero);
  const present = [...optional];
  const nested = present.length === 1 && present.every(key => 1 / (key ?? -1) > 0);
  s.items.push({ titles: [kept && signed && nested ? "open" : "missing"] });"#,
    );
}

#[test]
fn both_engines_match_optional_scalar_keys_from_map_get() {
    check_created_titles(
        r#"const src = new Map<string, string>();
  src.set("k", "x");
  const key = src.get("k");
  const seen = new Map<string | undefined, boolean>();
  const set = new Set<string | undefined>();
  seen.set("x", true);
  set.add("x");
  const found = seen.has(key) && set.has(key) && (seen.get(key) ?? false);
  seen.set(key, false);
  set.add(key);
  const updated = !(seen.get("x") ?? true);
  const removed = seen.delete(key) && set.delete(key) && !seen.has("x") && !set.has("x");
  s.items.push({ titles: [found && updated && removed ? "open" : "missing"] });"#,
    );
}

#[test]
fn both_engines_preserve_the_array_selected_by_map_get() {
    check_created_titles(
        r#"let titles: string[] = [];
  const lookup = new Map<string, string[]>();
  lookup.set("key", titles);
  const selected = lookup.get("key") ?? ["fallback"];
  selected.push("open");
  s.items.push({ titles });"#,
    );
}

#[test]
fn both_engines_omit_undefined_fields_before_checking_create_policies() {
    check_created_titles(r#"s.items.push({ titles: ["open"], note: draft.note });"#);
}

#[cfg(test)]
fn check_optional_array_push(selection: &str) {
    let plan = compile_scenario(
        &r#"import { handler, pattern, PatternState } from "@commonfabric/pattern-language";
type State = { items: { title: string }[] };
const add = handler<{ mode: string }, State>(({ mode }, s) => {
  let titles: string[] = [];
  const lookup = new Map<string, string[]>();
  lookup.set("key", titles);
  const selected = SELECTION ?? ["fallback"];
  selected.push(mode);
  s.items.push({ title: titles.join(",") });
});
export default pattern((s: PatternState<State>) => ({ add: add(s), items: s.items }));"#
            .replace("SELECTION", selection),
        r#"import { test } from "@commonfabric/pattern-language/test";
import List from "./main.tsx";
export const add = test("push through an optional array", t => {
  const ada = t.owner("Ada");
  const app = List({ items: [] });
  return [
    ada.sends(app.add, { mode: "open" }),
    ada.sees(app.items, [{ title: "open" }]),
  ];
});"#,
    );
    let test = &plan.tests[0];
    let mut runner = setup::open(&plan, test, [1; 32], None).unwrap();
    for step in &test.steps {
        runner.step(&step.action).unwrap();
    }
}

#[test]
fn map_get_preserves_the_selected_array_for_push() {
    check_optional_array_push(r#"lookup.get("key")"#);
}

#[test]
fn array_at_preserves_the_selected_array_for_push() {
    check_optional_array_push("[titles].at(0)");
}

#[test]
fn array_spread_snapshots_membership_and_shares_nested_arrays() {
    let plan = compile_scenario(
        r#"import { handler, pattern, PatternState } from "@commonfabric/pattern-language";
type State = { found: { titles: string[]; groups: string[][] }[] };
const add = handler<{ mode: string }, State>((draft, s) => {
  const insert = (xs: string[], key: string): string => {
    xs.push(key);
    return "closed";
  };
  let titles: string[] = [];
  const groups = [titles];
  const copy = [...groups, ["last"]];
  s.found.push({ titles: [...titles, insert(titles, draft.mode)], groups: copy });
});
export default pattern((s: PatternState<State>) => ({ add: add(s), found: s.found }));"#,
        r#"import { test } from "@commonfabric/pattern-language/test";
import List from "./main.tsx";
export const add = test("shallow array spread", t => {
  const ada = t.owner("Ada");
  const app = List({ found: [] });
  return [
    ada.sends(app.add, { mode: "open" }),
    ada.sees(app.found, [{ titles: ["closed"], groups: [["open"], ["last"]] }]),
  ];
});"#,
    );
    let test = &plan.tests[0];
    let mut runner = setup::open(&plan, test, [1; 32], None).unwrap();
    for step in &test.steps {
        runner.step(&step.action).unwrap();
    }
}

#[test]
fn collection_snapshots_keep_scalar_keys_and_share_map_values() {
    let plan = compile_scenario(
        r#"import { handler, pattern, PatternState } from "@commonfabric/pattern-language";
type State = { found: {
  spread: string[]; copy: string[]; values: string[][]; pairs: string[][]; deleted: boolean[]
}[] };
const add = handler<{ mode: string }, State>((draft, s) => {
  let titles: string[] = [];
  const groups = new Set<string>();
  groups.add(draft.mode);
  const spread = [...groups, "last"];
  const copy = Array.from(new Set([draft.mode]));
  const lookup = new Map<string, string[]>();
  lookup.set("first", titles);
  const values = Array.from(lookup.values());
  const entries = [...lookup.entries()];
  groups.add("later");
  lookup.set("later", ["other"]);
  titles.push(draft.mode);
  const pairs = entries.map(([k, v]) => [k, ...v]);
  const deleted = [
    groups.delete(draft.mode), groups.has(draft.mode), groups.delete(draft.mode),
    lookup.delete("first"), lookup.has("first"), lookup.delete("first")
  ];
  s.found.push({ spread, copy, values, pairs, deleted });
});
export default pattern((s: PatternState<State>) => ({ add: add(s), found: s.found }));"#,
        r#"import { test } from "@commonfabric/pattern-language/test";
import List from "./main.tsx";
export const add = test("shallow collection snapshots", t => {
  const ada = t.owner("Ada");
  const app = List({ found: [] });
  return [
    ada.sends(app.add, { mode: "open" }),
    ada.sees(app.found, [{
      spread: ["open", "last"], copy: ["open"],
      deleted: [true, false, false, true, false, false],
      values: [["open"]], pairs: [["first", "open"]],
    }]),
  ];
});"#,
    );
    let test = &plan.tests[0];
    let mut runner = setup::open(&plan, test, [1; 32], None).unwrap();
    for step in &test.steps {
        runner.step(&step.action).unwrap();
    }
}

#[test]
fn local_and_inline_rows_commit_the_same_values_and_field_labels() {
    let pattern = r#"import {Confidential, Default, handler, MaxConfidentiality, pattern, PatternState, Principal, UserRole} from "@commonfabric/pattern-language";
type State = {
  recipient: Principal;
  secret: Confidential<string, readonly [UserRole<"recipient">]>;
  items: MaxConfidentiality<Default<{title:string; done:boolean}[], []>, readonly [UserRole<"recipient">]>;
};
const inline = handler<void, State>((_, s) => {
  s.items.push({title:s.secret, done:false});
});
const local = handler<void, State>((_, s) => {
  const next = {title:s.secret, done:false};
  s.items.push(next);
});
export default pattern((s:PatternState<State>) => ({
  inline:inline(s), local:local(s), items:s.items
}));"#;
    let test = r#"import {test} from "@commonfabric/pattern-language/test";
import List from "./main.tsx";
export const add = test("append", t => {
  const ada = t.owner("Ada");
  const ben = t.reader("Ben");
  const app = List({recipient:ada, secret:"draft"});
  return [
    ada.sends(app.inline, undefined),
    ada.sends(app.local, undefined),
    ada.sees(app.items, [{title:"draft",done:false},{title:"draft",done:false}]),
    ben.sees(app.items, []),
  ];
});"#;
    let plan = compile_scenario(pattern, test);
    let test = &plan.tests[0];
    let mut runner = setup::open(&plan, test, [1; 32], None).unwrap();
    let (denied, allowed) = test.steps.split_last().unwrap();
    for step in allowed {
        runner.step(&step.action).unwrap();
    }
    let refusal = runner.step(&denied.action).unwrap_err();
    assert_eq!(refusal, "query refused: label");
    let snap = runner.snapshot(0, 0).unwrap();
    let source = runner.instances[0].source;
    let rows: Vec<_> = snap
        .world
        .rows
        .iter()
        .filter(|(k, _)| source.names[&ScopeName::Field(k.relation.0)].contains_key("title"))
        .collect();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].1.existence, rows[1].1.existence);
    let columns = &source.names[&ScopeName::Field(rows[0].0.relation.0)];
    for name in ["title", "done"] {
        let field = FieldId(columns[name]);
        assert_eq!(
            rows[0].1.fields[&field].label,
            rows[1].1.fields[&field].label
        );
    }
    let title = &rows[0].1.fields[&FieldId(columns["title"])];
    assert!(
        !runner
            .labels
            .resolve(&title.label)
            .unwrap()
            .confidentiality()
            .is_empty()
    );
}

#[test]
fn an_event_keeps_the_reference_to_a_removed_row_that_it_does_not_write() {
    let plan = compile_scenario(
        r#"import { Default, handler, pattern, PatternState } from "@commonfabric/pattern-language";
interface Task { title: string }
interface Link { note: string; also?: Task }
type State = { tasks: Default<Task[], []>; links: Default<Link[], []> };
const add = handler<void, State>((_, s) => { s.tasks.push({ title: "A" }); });
const link = handler<{ task: Task }, State>(({ task }, s) => { s.links.push({ note: "old", also: task }); });
const remove = handler<{ task: Task }, State>(({ task }, s) => { s.tasks.remove(task); });
const rename = handler<void, State>((_, s) => { for (const l of s.links) l.note = "new"; });
const clear = handler<void, State>((_, s) => { for (const l of s.links) l.also = undefined; });
export default pattern((s: PatternState<State>) => ({
  tasks: s.tasks, notes: s.links.map((l) => l.note),
  add: add(s), link: link(s), remove: remove(s), rename: rename(s), clear: clear(s),
}));"#,
        r#"import { test } from "@commonfabric/pattern-language/test";
import List from "./main.tsx";
export const keep = test("a removed task", t => {
  const ada = t.owner("Ada");
  const app = List({});
  return [
    ada.sends(app.add, undefined),
    ada.sends(app.link, ({ read }) => ({ task: read(app.tasks)[0] })),
    ada.sends(app.remove, ({ read }) => ({ task: read(app.tasks)[0] })),
    ada.sends(app.rename, undefined),
    ada.sees(app.notes, ["new"]),
    ada.sends(app.clear, undefined),
  ];
});"#,
    );
    let test = &plan.tests[0];
    let mut runner = setup::open(&plan, test, [1; 32], None).unwrap();
    let source = runner.instances[0].source;
    let (relation, columns) = source
        .names
        .iter()
        .find_map(|(scope, names)| match scope {
            ScopeName::Field(id) if names.contains_key("also") => Some((RelationId(*id), names)),
            _ => None,
        })
        .unwrap();
    let key = RelationKey {
        lineage: runner.instances[0].plan.verified().header.lineage,
        relation,
    };
    let also = columns["also"];
    let stored = |runner: &Runner<'_>| {
        let rows = runner.store.read(|s| s.scan_relation(key)).unwrap();
        assert_eq!(rows.len(), 1);
        let row = &rows[0];
        let label = row.field_labels.get(&also).copied();
        let reference = row.reference_labels.get(&also).copied();
        (row.fields.get(&also).cloned(), label, reference)
    };
    let (clear, steps) = test.steps.split_last().unwrap();
    let mut linked = None;
    for (i, step) in steps.iter().enumerate() {
        runner.step(&step.action).unwrap();
        if i == 1 {
            let mut rows = runner.store.read(|s| s.scan_relation(key)).unwrap();
            let mut row = rows.pop().unwrap();
            let public = row.labels.existence;
            row.reference_labels.insert(
                also,
                binding::ReferenceLabels {
                    link: public,
                    supplier: public,
                    requirement: public,
                },
            );
            runner.store.write(|tx| tx.upsert(key, &row)).unwrap();
            linked = Some(stored(&runner));
        }
    }
    let linked = linked.unwrap();
    assert!(matches!(linked.0, Some(Stored::Ref(_))), "{linked:?}");
    assert!(linked.2.is_some());
    assert_eq!(stored(&runner), linked);
    // An event that writes the field replaces the reference.
    runner.step(&clear.action).unwrap();
    let (value, _, reference) = stored(&runner);
    assert_eq!((value, reference), (None, None));
}

#[test]
fn a_default_selected_by_confidential_absence_keeps_the_source_label() {
    let plan = compile_scenario(
        r#"import { Confidential, Default, handler, MaxConfidentiality, pattern, PatternState, Principal, UserRole } from "@commonfabric/pattern-language";
type Readers = readonly [UserRole<"recipient">];
type State = {
  recipient: Principal;
  secret?: Confidential<number, Readers>;
  items: MaxConfidentiality<Default<{ priority: Default<number, 1> }[], []>, Readers>;
};
const add = handler<void, State>((_, s) => {
  const next = { priority: s.secret };
  s.items.push(next);
});
export default pattern((s: PatternState<State>) => ({ add: add(s), items: s.items }));"#,
        r#"import { test } from "@commonfabric/pattern-language/test";
import List from "./main.tsx";
export const add = test("private priority", t => {
  const ada = t.owner("Ada");
  const app = List({ recipient: ada });
  return [
    ada.sends(app.add, undefined),
    ada.sees(app.items, [{ priority: 1 }]),
  ];
});"#,
    );
    let test = &plan.tests[0];
    let mut runner = setup::open(&plan, test, [1; 32], None).unwrap();
    for step in &test.steps {
        runner.step(&step.action).unwrap();
    }
    let snap = runner.snapshot(0, 0).unwrap();
    let source = runner.instances[0].source;
    let priority = snap
        .world
        .rows
        .iter()
        .find_map(|(key, row)| {
            let columns = &source.names[&ScopeName::Field(key.relation.0)];
            row.fields.get(&FieldId(*columns.get("priority")?))
        })
        .unwrap();
    assert!(
        !runner
            .labels
            .resolve(&priority.label)
            .unwrap()
            .confidentiality()
            .is_empty()
    );
}

#[test]
fn direct_row_exports_require_the_viewers_resolved_fields() {
    use commonfabric_core_ir::identity::Id;
    use commonfabric_core_server::exec_core::composition::State;

    let plan = compile_scenario(
        r#"import { Default, handler, pattern, PatternState, PerSession, PerUser } from "@commonfabric/pattern-language";
type Item = {
  title: string;
  note: PerUser<Default<string, "">>;
  draft?: PerSession<string>;
  tag?: PerUser<string>;
};
type State = { items: Item[] };
const add = handler<{}, State>((_, s) => {
  s.items.push({ title: "shared", note: "mine", draft: "editing" });
});
export default pattern((s: PatternState<State>) => ({ add: add(s), items: s.items }));"#,
        r#"import { test } from "@commonfabric/pattern-language/test";
import List from "./main.tsx";
export const notes = test("personal notes", t => {
  const ada = t.owner("Ada");
  const second = ada.session("second");
  const ben = t.reader("Ben");
  const app = List({ items: [] });
  return [
    ada.sends(app.add, {}),
    ada.sees(app.items, [{ title: "shared", note: "mine", draft: "editing" }]),
    second.sees(app.items, [{ title: "shared", note: "mine" }]),
    ben.sees(app.items, [{ title: "shared", note: "" }]),
  ];
});"#,
    );
    let mut runner = setup::open(&plan, &plan.tests[0], [1; 32], None).unwrap();
    let ada = runner.snapshot(0, 0).unwrap();
    let second = runner.snapshot(1, 0).unwrap();
    let ben = runner.snapshot(2, 0).unwrap();
    let instance = &runner.instances[0];
    let decl = instance.declaration(0).unwrap();
    let labels = &mut runner.labels;
    let mut state = State::new(&decl, Id::from_bytes(instance.id), Map::new(), labels).unwrap();
    let frame = state
        .snapshot_for(&decl, &ada.browser, &ada.policy, labels)
        .unwrap();
    let event = Datum::new(Value::Record(Default::default()), labels.public());
    let run = frame
        .run(
            &decl,
            &ada.identity,
            labels,
            decl.handler("add").unwrap(),
            event,
            1,
        )
        .unwrap();
    state.commit(&decl, frame, &run).unwrap();

    let relation = decl.relation("items").unwrap();
    let names = Map::from([
        ("title".into(), Shape::String),
        ("note".into(), Shape::String),
        ("draft".into(), Shape::Optional(Box::new(Shape::String))),
        ("tag".into(), Shape::Optional(Box::new(Shape::String))),
    ]);
    for (mut snap, expected) in [
        (
            ada,
            json!([{ "title": "shared", "note": "mine", "draft": "editing" }]),
        ),
        (second, json!([{ "title": "shared", "note": "mine" }])),
        (ben, json!([{ "title": "shared", "note": "" }])),
    ] {
        let frame = state
            .snapshot_for(&decl, &snap.browser, &snap.policy, labels)
            .unwrap();
        snap.world = frame.world;
        snap.session = frame.session;
        let key = snap
            .world
            .rows
            .keys()
            .find(|key| key.relation == relation)
            .unwrap();
        let mut project = |snapshot: &Snapshot| {
            RowProjection {
                snapshot,
                plan: &decl.plan,
                source: instance.source,
                labels,
                path: vec![],
            }
            .resolve(
                key,
                decl.plan.relations[&relation].row_type,
                &Shape::Record(names.clone()),
                &mut value::Budget::new(),
            )
        };
        assert_eq!(project(&snap).unwrap(), expected[0]);
        for name in ["note", "draft", "tag"] {
            let ids = &instance.source.names[&ScopeName::Field(relation.0)];
            let address = FieldUse {
                relation,
                field: FieldId(ids[name]),
            };
            assert!(snap.world.scoped_fields.remove(&address));
            assert_eq!(project(&snap).unwrap_err(), "field refused: unavailable");
            snap.world.scoped_fields.insert(address);
        }
    }
}

#[test]
fn stored_check_ins_project_nested_habits_for_each_reader() {
    let plan = compile_scenario(
        r#"import { Confidential, handler, pattern, PatternState, Principal, UserRole } from "@commonfabric/pattern-language";
interface Habit { title: string; note: Confidential<string, readonly [UserRole<"reader">]> }
interface CheckIn {
  habit: Habit;
  previous?: Habit;
  related: Habit[];
  detail: { kind: "selected"; chosen: Habit } | { kind: "none" };
}
type State = { reader: Principal; habits: Habit[]; checkIns: CheckIn[] };
const add = handler<{}, State>((_, s) => {
  s.habits.push({ title: "Walk", note: "private" });
});
const check = handler<{}, State>((_, s) => {
  const habit = s.habits.at(0);
  if (habit !== undefined) {
    s.checkIns.push({
      habit, previous: habit, related: [habit],
      detail: { kind: "selected", chosen: habit }
    });
  }
});
export default pattern((s: PatternState<State>) => ({
  add: add(s), check: check(s), checkIns: s.checkIns
}));"#,
        r#"import { test } from "@commonfabric/pattern-language/test";
import Habits from "./main.tsx";
export const check = test("read stored check-ins", t => {
  const ada = t.owner("Ada");
  const ben = t.reader("Ben");
  const app = Habits({ reader: ada, habits: [], checkIns: [] });
  return [
    ada.sends(app.add, {}),
    ada.sends(app.check, {}),
    ada.sees(app.checkIns, [
      {
        habit: { title: "Walk", note: "private" },
        previous: { title: "Walk", note: "private" },
        related: [{ title: "Walk", note: "private" }],
        detail: { kind: "selected", chosen: { title: "Walk", note: "private" } }
      },
    ]),
    ben.sees(app.checkIns, [])
  ];
});"#,
    );
    let test = &plan.tests[0];
    let mut runner = setup::open(&plan, test, [1; 32], None).unwrap();
    let (private_read, allowed) = test.steps.split_last().unwrap();
    for step in allowed {
        runner.step(&step.action).unwrap();
    }
    assert_eq!(
        runner.step(&private_read.action).unwrap_err(),
        "field refused: label"
    );
}

#[cfg(test)]
fn recursive_entries(body: &str, steps: &str) -> Result<()> {
    let plan = compile_scenario(
        &r#"import { handler, pattern, PatternState } from "@commonfabric/pattern-language";
interface Entry { text: string; parent?: Entry; links?: Entry[] }
type State = { entries: Entry[] };
const root = handler<{}, State>((_, s) => { s.entries.push({ text: "root" }); });
const add = handler<{text: string}, State>((event, s) => {
  const parent = s.entries.at(-1);
  if (parent !== undefined) {
    BODY
  }
});
export default pattern((s: PatternState<State>) => ({
  root: root(s), add: add(s), entries: s.entries
}));"#
            .replace("BODY", body),
        &r#"import { test } from "@commonfabric/pattern-language/test";
import Tree from "./main.tsx";
export const check = test("read recursive rows", t => {
  const ada = t.owner("Ada");
  const app = Tree({ entries: [] });
  return [
    ada.sends(app.root, {}),
    ada.sends(app.add, {text: "parent"}),
    STEPS
  ];
});"#
            .replace("STEPS", steps),
    );
    let test = &plan.tests[0];
    let mut runner = setup::open(&plan, test, [1; 32], None).unwrap();
    for step in &test.steps {
        runner.step(&step.action)?;
    }
    Ok(())
}

#[test]
fn recursive_rows_expand_a_parent_chain() {
    recursive_entries(
        "s.entries.push({ text: event.text, parent });",
        r#"ada.sends(app.add, {text: "child"}),
           ada.sees(app.entries, [
             {text: "root"},
             {text: "parent", parent: {text: "root"}},
             {text: "child", parent: {text: "parent", parent: {text: "root"}}}
           ])"#,
    )
    .unwrap();
}

#[test]
fn recursive_rows_refuse_an_actual_cycle() {
    assert_eq!(
        recursive_entries("parent.parent = parent;", "ada.sees(app.entries, [])").unwrap_err(),
        "cyclic or too deeply nested row reference"
    );
}

#[test]
fn repeated_sibling_references_share_one_projection_budget() {
    let links = ["parent"; 32].join(", ");
    let body = format!("s.entries.push({{ text: event.text, links: [{links}] }});");
    let steps = r#"ada.sends(app.add, {text: "child"}),"#.repeat(2);
    assert_eq!(
        recursive_entries(&body, &format!("{steps} ada.sees(app.entries, [])")).unwrap_err(),
        "projection node limit exceeded"
    );
}

// Creating the list passes no rows, and must accept that the row captured by
// `open` has no value yet. A test cannot supply a stored pattern, so it does
// not call `open`.
#[test]
fn a_pattern_with_a_captured_row_starts_from_its_defaults() {
    let plan = compile_scenario(
        r#"import {
  handler, pattern, type Default, type InstanceRef, type PatternRef, type PatternState, type Verb,
} from "@commonfabric/pattern-language";
interface Kind { finish: Verb<void> }
interface Item { name: string; done: boolean }
interface Entry { kind: PatternRef<Kind, {}> }
interface Made { one: InstanceRef<{}> }
type State = {
  items: Default<Item[], []>;
  entries: Default<Entry[], []>;
  made: Default<Made[], []>;
};
const finish = handler<void, { row: Item }>((_, s) => { s.row.done = true; });
const open = handler<{ entry: Entry }, State>(({ entry }, s) => {
  s.items.push({ name: "new", done: false });
  const row = s.items.at(-1);
  if (row === undefined) throw new Error("Missing row.");
  s.made.push({ one: entry.kind({ finish: finish({ row }) }) });
});
const add = handler<{ name: string }, State>(({ name }, s) => {
  s.items.push({ name, done: false });
});
export default pattern((s: PatternState<State>) => ({
  count: s.items.length, open: open(s), add: add(s),
}));"#,
        r#"import { test } from "@commonfabric/pattern-language/test";
import List from "./main.tsx";
export const add = test("add an item", t => {
  const ada = t.owner("Ada");
  const app = List({});
  return [ada.sends(app.add, {name: "first"}), ada.sees(app.count, 1)];
});"#,
    );
    let test = &plan.tests[0];
    let mut runner = setup::open(&plan, test, [1; 32], None).unwrap();
    for step in &test.steps {
        runner.step(&step.action).unwrap();
    }
}

#[cfg(test)]
#[test]
fn a_readers_selection_on_a_shared_list_follows_only_that_reader() {
    let plan = compile_scenario(
        r#"import { Default, handler, pattern, PatternState, PerSession, PerUser } from "@commonfabric/pattern-language";
type State = { items: { title:string; note:PerUser<Default<string,"">>; draft:PerSession<Default<string,"">> }[] };
const add = handler<{},State>((_,s)=>{s.items.push({title:"book"});});
const select = handler<{},State>((_,s)=>{
  for (const item of s.items) {item.note="selected";item.draft="open";}
});
export default pattern((s:PatternState<State>)=>({add:add(s),select:select(s),items:s.items}));"#,
        r#"import {test} from "@commonfabric/pattern-language/test";
import List from "./main.tsx";
export const select = test("personal selection",t=>{
  const ada=t.owner("Ada");
  const ben=t.reader("Ben");
  const second=ben.session("second");
  const app=List({items:[]});
  return [
    ada.sends(app.add,{}),
    ben.sends(app.select,{}),
    ben.sees(app.items,[{title:"book",note:"selected",draft:"open"}]),
    second.sees(app.items,[{title:"book",note:"selected",draft:""}]),
    ada.sees(app.items,[{title:"book",note:"",draft:""}]),
  ];
});"#,
    );
    let test = &plan.tests[0];
    let mut runner = setup::open(&plan, test, [1; 32], None).unwrap();
    for step in &test.steps {
        runner.step(&step.action).unwrap();
    }
}
