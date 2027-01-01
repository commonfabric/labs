//! Chooses the complete inputs that can replace a checked view on the wire.
//! The server keeps its own projection for the next change of the page.

use super::*;
use commonfabric_core_compiler::needs::needs;

/// Bound on the combined input rows that the browser draws for one page.
pub(crate) const MAX_ROWS: usize = 50;

/// A short list can still contain large values outside the view. Leave room
/// for the plan, finished windows and the other subscriptions in the frame.
const MAX_INPUT_BYTES: usize = 512 * 1024;

/// The complete relations that the page gets beside its finished views.
#[derive(Clone, Default)]
pub(crate) struct Holds {
    /// For each view that the browser computes, the relations that it reads. A
    /// view can leave this set during a subscription, but cannot enter it again.
    /// A finished window on the wire has no edit that turns it back into a query.
    views: BTreeMap<ViewId, BTreeSet<RelationId>>,

    /// The relations with the inputs of the handlers on the page.
    handlers: BTreeSet<RelationId>,

    /// The relations of the last delivery.
    complete: BTreeSet<RelationId>,

    /// Whether the page learns which views it computes.
    told: bool,

    // Last complete list sent to this recipient, by generation, batch and owner.
    lists: BTreeMap<RelationId, (u64, u64, [u8; 32])>,
}

impl Holds {
    pub(super) fn new(
        verified: &commonfabric_core_exec::VerifiedPlan,
        policy: &BrowserPolicy,
        demand: &Demand,
        abilities: demand::Abilities,
    ) -> Self {
        let plan = verified.executable();
        let told = abilities.computed_views;
        if plan.views[&demand.subscription.view].template.is_none() {
            return Self::default();
        }
        let mut browser = cursor::BrowserInputs::default();
        cursor::inspect(plan, demand.subscription.view, false, &mut browser);
        if demand.text_properties.is_empty() && browser.predicted.is_empty() {
            return Self::default();
        }
        let mut holds = BTreeMap::new();
        let affected = affected_views(plan, policy, demand, &browser.handlers);
        let links = told && abilities.computed_links;
        let checked = checked_views(verified, policy, demand, links);
        for &id in demand.remote.difference(&checked) {
            // Keep unrelated lists as windows. A control can change several
            // views, including a list outside the template of the button.
            let predicts =
                affected.contains(&id) || demand.projected_only && browser.predicted.contains(&id);
            if !predicts && !demand.text_properties.contains_key(&id) {
                continue;
            }
            if let Some(inputs) = inputs(plan, policy, demand, id) {
                holds.insert(id, inputs);
            }
        }
        let handlers = if told && demand.projected_only {
            handler_inputs(plan, policy, demand, &browser.handlers)
        } else {
            BTreeSet::new()
        };
        if !told {
            keep_controls(plan, policy, demand, &mut holds);
        }
        Self {
            views: holds,
            handlers,
            told,
            ..Default::default()
        }
    }

    pub fn is_empty(&self) -> bool {
        self.views.is_empty() && self.handlers.is_empty()
    }

    #[cfg(feature = "measure")]
    pub fn contains(&self, view: ViewId) -> bool {
        self.views.contains_key(&view)
    }

    /// The relations that the page needs, those of its views first.
    pub fn relations(&self) -> impl Iterator<Item = RelationId> + '_ {
        let views = self.views.values().flatten();
        views.chain(&self.handlers).copied()
    }

    /// The relations of which the last delivery had every row.
    pub fn complete(&self) -> &BTreeSet<RelationId> {
        &self.complete
    }

    /// The views that the browser computes.
    pub fn views(&self) -> impl Iterator<Item = ViewId> + '_ {
        self.views.keys().copied()
    }

    /// The views of the last delivery that the page computes, if it is told.
    pub fn computed(&self) -> PlanKeys<ViewId> {
        self.views().filter(|_| self.told).collect()
    }

    /// Whether a view that the browser computes has a link to a row or an
    /// instance. Only the server knows the address of one.
    pub fn links_inside(&self, plan: &ExecutablePlan) -> bool {
        let templates = plan.templates.values();
        let mut computed = templates.filter(|t| self.views.contains_key(&t.view));
        computed.any(|t| t.holes.values().any(|h| h.sink == SinkClass::InsideLink))
    }

    pub fn omit(&self, image: &mut views::Image) {
        image.retain(|(view, _), _| !self.views.contains_key(view));
    }

    /// Rechecks the complete input set at the same cut as the finished views.
    /// A missing input withdraws the views that read it.
    pub(super) fn deliver(
        &mut self,
        read: &projection::Read,
        verified: &commonfabric_core_exec::VerifiedPlan,
        image: &mut views::Image,
        withdrawn: bool,
        previous: Option<(&Recipient, u32)>,
        worlds: &Worlds,
    ) -> HostResult<Vec<ConfirmedRow>> {
        if withdrawn {
            self.views.clear();
            self.lists.clear();
        }
        if withdrawn || self.is_empty() {
            self.complete.clear();
            return Ok(vec![]);
        }
        let policy = read.policy;
        let plan = verified.executable();
        let reader = read.host.reader(read.actor.principal, policy.instance);
        let directory = reader.selection.directory.as_ref();
        let release = Release {
            plan: verified,
            policy,
            session: read.session,
        };
        let (viewer, display) = checked(policy.session(read.session, 0, read.labels.dictionary()))?;
        let classes = |id| portable_class(read.labels, id).ok();
        let mut admission = checked(release.admission([viewer.clearance(), &display], classes))?;
        let mut admits = |entry: &ConfirmedRow| admission.admits(entry);
        let prior = std::mem::take(&mut self.lists);
        let mut lists = BTreeMap::new();
        let rows = self.fill(
            plan,
            policy,
            image,
            &mut admits,
            |relation, remaining, admits| {
                let singleton = policy.inputs.values().any(|f| f.relation == relation);
                if directory.is_some_and(|d| {
                    d.borrowed.contains_key(&relation)
                        || singleton && !d.gives_values(relation, &policy.inputs)
                }) {
                    return Ok(None);
                }
                // The recipient already has every stored field of an unchanged
                // list. Check those rows against the current labels and size limits.
                // A singleton needs its original absence labels before binding.
                let revision = directory.filter(|_| !singleton).map(|d| {
                    (
                        read.root.positions().generation,
                        read.revision(plan, relation),
                        d.instance,
                    )
                });
                let mut rows = if plan.relations[&relation].scope == Scope::PerUser {
                    // Only the current projection knows that it has seen every
                    // row of this person. Never count or scan other owners to
                    // decide whether this input fits.
                    if directory.is_none() {
                        return Ok(None);
                    }
                    let Some(world::Collection::Complete(rows)) =
                        worlds.collection(read, verified, relation, remaining)
                    else {
                        return Ok(None);
                    };
                    rows
                } else if let Some((recipient, sub)) = previous
                    && let Some(revision) = revision
                    && prior.get(&relation) == Some(&revision)
                {
                    recipient
                        .confirmed_rows(sub)
                        .filter(|r| r.relation == relation)
                        .cloned()
                        .collect()
                } else if !singleton
                    && let Some(collection) = worlds.collection(read, verified, relation, remaining)
                {
                    match collection {
                        world::Collection::Complete(rows) => rows,
                        world::Collection::TooLong => return Ok(None),
                    }
                } else if let Some(rows) = collect(read, plan, &reader, relation, remaining)? {
                    rows
                } else {
                    return Ok(None);
                };
                if let Some(revision) = revision {
                    if !rows.iter().all(|r| reader.visible(plan, relation, &r.row)) {
                        return Ok(None);
                    }
                    lists.insert(relation, revision);
                }
                if singleton && let Some(directory) = directory {
                    // Filling a default can erase the stored absence label. Both
                    // the stored field and the bound value must be readable.
                    if !rows.iter().all(admits) || directory.bind(plan, policy, &mut rows).is_err()
                    {
                        return Ok(None);
                    }
                    rows.retain(|entry| entry.relation == relation);
                }
                Ok(Some(rows))
            },
        )?;
        self.lists = lists;
        Ok(rows)
    }

    /// Chooses the relations that the page gets, each with all of its rows.
    /// `find` returns nothing for a relation that the page cannot have whole.
    /// It gets the number of rows that still fit, and `admits` says whether the
    /// person and the display may read each field of a row.
    // SPEC-PENDING https://github.com/commonfabric/specs/pull/143
    fn fill(
        &mut self,
        plan: &ExecutablePlan,
        policy: &BrowserPolicy,
        image: &mut views::Image,
        admits: &mut dyn FnMut(&ConfirmedRow) -> bool,
        mut find: impl FnMut(
            RelationId,
            usize,
            &mut dyn FnMut(&ConfirmedRow) -> bool,
        ) -> HostResult<Option<Vec<ConfirmedRow>>>,
    ) -> HostResult<Vec<ConfirmedRow>> {
        self.complete.clear();
        // Without an output, a page that is not told which views it computes
        // takes the view for one in a closed region.
        let told = self.told;
        self.views
            .retain(|view, _| told || image.keys().any(|(id, _)| id == view));
        let mut available = BTreeMap::new();
        let mut remaining = MAX_ROWS;
        let mut bytes = MAX_INPUT_BYTES;
        let mut requested = BTreeSet::new();
        for relation in self.relations() {
            if !requested.insert(relation) {
                continue;
            }
            let Some(mut rows) = find(relation, remaining, admits)? else {
                continue;
            };
            let singleton = policy.inputs.values().any(|f| f.relation == relation);
            let fields = &plan.relations[&relation].fields;
            if rows.len() > remaining || singleton && rows.len() != 1 {
                continue;
            }
            if !rows.iter().all(|entry| {
                let row = &entry.row;
                // A newer installation can have fields this plan cannot check.
                row.fields
                    .keys()
                    .chain(row.field_labels.keys())
                    .all(|id| fields.contains_key(&FieldId(*id)))
                    && admits(entry)
            }) {
                continue;
            }
            // Size affects the choice only after every field is readable.
            let size = rows
                .iter()
                .flat_map(|r| r.row.fields.values())
                .map(Stored::decoded_bytes)
                .sum::<usize>();
            let Some(left) = bytes.checked_sub(size) else {
                continue;
            };
            bytes = left;
            remaining -= rows.len();
            // Stored positions span other owners. Only the order of this
            // complete collection belongs on the page (LABEL-81).
            rows.sort_unstable_by(|a, b| {
                (&a.row.occurrence, a.row.id).cmp(&(&b.row.occurrence, b.row.id))
            });
            for (index, entry) in rows.iter_mut().enumerate() {
                entry.row.version = 0;
                if entry.row.occurrence.is_some() {
                    entry.row.occurrence = Some((index as u64).to_be_bytes().to_vec());
                }
            }
            available.insert(relation, rows);
        }
        self.views.retain(|view, inputs| {
            inputs.iter().all(|id| available.contains_key(id))
                && image
                    .iter()
                    .all(|((id, _), output)| id != view || output.reason.is_none())
        });
        self.omit(image);
        let needed: BTreeSet<_> = self.relations().collect();
        available.retain(|id, _| needed.contains(id));
        self.complete.extend(available.keys());
        Ok(available.into_values().flatten().collect())
    }

    /// Chooses the views that the browser computes on a page that the directory
    /// evaluates. `draws_parts` says whether the server draws the parts there.
    pub(crate) fn of_directory(
        assets: &PlanAssets,
        request: &BrowserSubscription,
        policy: &BrowserPolicy,
        abilities: demand::Abilities,
        draws_parts: bool,
    ) -> HostResult<Self> {
        let asset = assets.root(request.plan).ok_or("Unknown instance")?;
        let verified = asset.installed.verified();
        let plan = verified.executable();
        let mut demand = Demand::new(assets, plan, request.clone(), policy, true, abilities)?;
        demand.project_children |= draws_parts;
        Ok(Self::new(&verified, policy, &demand, abilities))
    }

    /// Delivers the relations that a page of the directory has read whole.
    pub(crate) fn deliver_read(
        &mut self,
        plan: &ExecutablePlan,
        policy: &BrowserPolicy,
        image: &mut views::Image,
        mut read: WholeRows,
        admits: &mut dyn FnMut(&ConfirmedRow) -> bool,
    ) -> HostResult<Vec<ConfirmedRow>> {
        self.fill(plan, policy, image, admits, |relation, _, admits| {
            let mut stored = read.stored.iter().filter(|r| r.relation == relation);
            Ok(stored
                .all(admits)
                .then(|| read.rows.remove(&relation))
                .flatten())
        })
    }
}

/// The rows that a page of the directory has read, for its [`Holds`].
#[derive(Default)]
pub(crate) struct WholeRows {
    /// The relations of which the page has read every row.
    pub rows: BTreeMap<RelationId, Vec<ConfirmedRow>>,

    /// The rows of the inputs as the store has them. In `rows` they have the
    /// values that the instance was given, and a filled field no longer says who
    /// may know that it was empty.
    pub stored: Vec<ConfirmedRow>,
}

/// The views with a value that only the server checks or adds, such as a file.
/// The browser gets them finished. Another view can still get the rows that
/// such a view reads, because each of these rows needs the clearance of the
/// person and of the display. `links` says whether the browser can decide where
/// a link leads.
fn checked_views(
    verified: &commonfabric_core_exec::VerifiedPlan,
    policy: &BrowserPolicy,
    demand: &Demand,
    links: bool,
) -> BTreeSet<ViewId> {
    let plan = verified.executable();
    let templates = plan.templates.iter().filter(|&(&id, template)| {
        template.has_reviewed_event()
            || template.holes.keys().any(|&hole| plan.shared_editor(id, hole).is_some())
            || template.holes.values().any(|hole| match &hole.sink {
                SinkClass::Trusted { .. } => true,
                SinkClass::ComponentProperty { property } => {
                    commonfabric_core_verify::emptied_property(property.index_key())
                }
                SinkClass::InsideLink | SinkClass::OutsideLink => !links,
                sink => *sink == SinkClass::BlobSource,
            })
            || checked_value(&template.root, &|hole| {
                // A verified draft is read only from this session.
                !verified.text_editor(id, hole).is_some_and(|editor| {
                    policy.inputs.get(&editor.input).is_some_and(|field| {
                        field.field == editor.field
                            && plan.relations[&field.relation].scope == Scope::PerSession
                    })
                })
            })
            // The server draws the parts of this page, or the browser opens
            // each of them by itself.
            || (demand.project_children || demand.opens_parts)
                && !client::projected::sites(&template.root).is_empty()
    });
    let mut views: BTreeSet<_> = templates.map(|(_, template)| template.view).collect();
    let mounted = demand.mounted.iter().copied();
    views.extend(mounted.filter(|&id| window::needs_responses(plan, id)));
    views.extend(plan.interface.text_editors.keys());
    views
}

/// The stored values that a handler can change.
#[derive(Default)]
pub(super) struct Written {
    fields: BTreeSet<FieldUse>,
    /// The relations to which it adds rows, or from which it removes some.
    rows: BTreeSet<RelationId>,
}

impl Written {
    fn touches(&self, relation: RelationId) -> bool {
        self.rows.contains(&relation) || self.fields.iter().any(|f| f.relation == relation)
    }

    fn changes(&self, field: &FieldUse) -> bool {
        self.rows.contains(&field.relation) || self.fields.contains(field)
    }

    #[cfg(feature = "measure")]
    pub(super) fn relations(&self) -> impl Iterator<Item = RelationId> {
        let fields = self.fields.iter().map(|field| field.relation);
        self.rows.iter().copied().chain(fields)
    }
    pub(super) fn of(
        plan: &ExecutablePlan,
        policy: &BrowserPolicy,
        handler: &HandlerDef,
    ) -> Written {
        let effects = &handler.effects;
        let mut written = Written {
            fields: effects.writes.iter().cloned().collect(),
            rows: effects
                .creates
                .iter()
                .chain(&effects.removes)
                .copied()
                .collect(),
        };
        for (parameter, fields) in &effects.writes_through_parameters {
            let Some(input) = handler.state.get(parameter) else {
                continue;
            };
            if let Some(field) = policy.inputs.get(input) {
                written.fields.insert(field.clone());
                continue;
            }
            // The input refers to rows that the page does not name.
            if let TypeDef::Reference {
                kind:
                    RefKind::RowRef { row_type }
                    | RefKind::FieldRef { row_type, .. }
                    | RefKind::Writable { row_type, .. },
            } = &plan.types[plan.inputs[input].ty.0 as usize]
            {
                let relations = plan.relations.iter();
                let named = relations.filter(|(_, def)| def.row_type == *row_type);
                written.fields.extend(named.flat_map(|(&relation, _)| {
                    fields
                        .iter()
                        .map(move |&field| FieldUse { relation, field })
                }));
            }
        }
        written
    }

    pub(super) fn affects(
        &self,
        plan: &ExecutablePlan,
        policy: &BrowserPolicy,
        view: ViewId,
    ) -> bool {
        demand::dependencies(plan, [ViewInput::View { view }])
            .iter()
            .any(|input| match input {
                ViewInput::Relation { relation }
                | ViewInput::BindingRelation { relation, .. }
                | ViewInput::NextExpiry { relation }
                | ViewInput::Members {
                    collection: CollectionSource::Relation { relation },
                    ..
                } => self.touches(*relation),
                ViewInput::ThroughField { field, target } => {
                    self.changes(field) || self.touches(*target)
                }
                ViewInput::Binding { input } => policy
                    .inputs
                    .get(input)
                    .is_some_and(|field| self.changes(field)),
                ViewInput::Override { field } => self.changes(field),
                _ => false,
            })
    }
}

/// Includes the summaries and lists that change with a predicted control.
fn affected_views(
    plan: &ExecutablePlan,
    policy: &BrowserPolicy,
    demand: &Demand,
    handlers: &BTreeSet<HandlerId>,
) -> BTreeSet<ViewId> {
    let mut edits = Written::default();
    for id in handlers {
        let written = Written::of(plan, policy, &plan.handlers[id]);
        edits.fields.extend(written.fields);
        edits.rows.extend(written.rows);
    }
    demand
        .remote
        .iter()
        .copied()
        .filter(|&id| edits.affects(plan, policy, id))
        .collect()
}

/// Takes out of `holds` the views whose controls a page would not send, because
/// it does not learn that it computes them. A withdrawal must see the selection
/// that the tab has then.
fn keep_controls(
    plan: &ExecutablePlan,
    policy: &BrowserPolicy,
    demand: &Demand,
    holds: &mut BTreeMap<ViewId, BTreeSet<RelationId>>,
) {
    let root = demand.subscription.view;
    let controllers = views::controllers(plan, root, demand.remote.iter().copied());
    let controls = views::session_fields(plan, policy, controllers.into_iter());
    loop {
        let finished = demand.remote.iter().copied();
        let finished = finished.filter(|id| !holds.contains_key(id));
        let known = views::browser_controllers(plan, policy, root, finished);
        let known = views::session_fields(plan, policy, known.into_iter());
        if controls.iter().all(|field| known.contains(field)) {
            break;
        }
        let count = holds.len();
        holds.retain(|&id, _| {
            views::session_fields(plan, policy, std::iter::once(id))
                .iter()
                .all(|field| known.contains(field))
        });
        if holds.len() == count {
            // No view reads the control itself. It selects a region with a
            // list, and only a window says that the list is there.
            holds.clear();
            break;
        }
    }
}

/// The relations with the inputs of `handlers`, other than those of the tab.
/// An input is a field of a row of the instance, so each relation has one row.
fn handler_inputs(
    plan: &ExecutablePlan,
    policy: &BrowserPolicy,
    demand: &Demand,
    handlers: &BTreeSet<HandlerId>,
) -> BTreeSet<RelationId> {
    handlers
        .iter()
        .flat_map(|id| plan.handlers[id].state.values())
        .filter_map(|input| Some(policy.inputs.get(input)?.relation))
        .filter(|id| {
            plan.relations[id].scope != Scope::PerSession && whole(plan, policy, demand, *id)
        })
        .collect()
}

/// Whether the page can get whole rows of a relation. No row refers to another
/// one or to an instance, which the browser would not have.
fn whole(
    plan: &ExecutablePlan,
    policy: &BrowserPolicy,
    demand: &Demand,
    relation: RelationId,
) -> bool {
    // The page gets some rows of these relations by another way, and its
    // copy of a row can lack fields.
    if demand.targets.contains(&relation) || demand.edits(relation) {
        return false;
    }
    let def = &plan.relations[&relation];
    let personal = def.scope == Scope::PerUser
        && policy
            .inputs
            .values()
            .any(|field| field.relation == relation)
        && !columns::limits_a_person(plan, def);
    if !(def.scope == Scope::PerSpace || personal)
        || def.source != RelationSource::Stored
        || plan
            .interface
            .field_scopes
            .keys()
            .any(|field| field.relation == relation)
        || demand::carries_instances(plan, def) != Some(false)
        || def
            .fields
            .values()
            .any(|field| field.storage == StorageClass::CollaborativeText)
    {
        return false;
    }
    let mut targets = BTreeSet::new();
    let types = def.fields.values().map(|field| field.ty.ty).collect();
    demand::include_type_targets(plan, types, &mut targets).is_some() && targets.is_empty()
}

/// A mounted list can use a different hold from its parent. A top-level
/// scan with a client-supplied window stays with the server.
fn inputs(
    plan: &ExecutablePlan,
    policy: &BrowserPolicy,
    demand: &Demand,
    id: ViewId,
) -> Option<BTreeSet<RelationId>> {
    let mut relations = BTreeSet::new();
    let mut tab = false;
    for input in demand::dependencies(plan, [ViewInput::View { view: id }]) {
        let relation = match input {
            ViewInput::View { view } => {
                // The inputs of a view omit the states of its calls. A
                // browser that gets only these inputs would show a finished
                // call as pending.
                if demand.calls.contains_key(&view) {
                    return None;
                }
                // A later installation can replace the index while this
                // instance keeps its plan. Both paths must send the same
                // window, including its labels.
                let query = plan.views[&view].query;
                if plan.interface.index_reads.contains_key(&query) {
                    return None;
                }
                let query = &plan.queries[&query];
                if query.nodes.iter().any(|node| {
                    matches!(
                        node.operator,
                        Operator::PerRow { .. }
                            | Operator::PerRowRef { .. }
                            | Operator::Members { .. }
                            | Operator::Input { .. }
                            | Operator::TextSearch { .. }
                            | Operator::Nearest { .. }
                            | Operator::IndexedSearch { .. }
                            | Operator::RecomputedSearch { .. }
                    )
                }) {
                    return None;
                }
                let functions = needs(plan, query.dependencies(plan).functions);
                if functions.elsewhere || functions.server {
                    return None;
                }
                continue;
            }
            ViewInput::Relation { relation } | ViewInput::NextExpiry { relation } => relation,
            ViewInput::Binding { input } if plan.inputs[&input].wish.is_none() => {
                let relation = policy.inputs.get(&input)?.relation;
                // A tab already has its own drafts and selections. They
                // require neither a stored singleton nor its support rows.
                if plan.relations[&relation].scope == Scope::PerSession {
                    tab = true;
                    continue;
                }
                relation
            }
            ViewInput::PolicyPosition
            | ViewInput::GrantPosition
            | ViewInput::Viewer
            | ViewInput::CurrentDate
            | ViewInput::TimeBucket { .. } => continue,
            _ => return None,
        };
        if !whole(plan, policy, demand, relation) {
            return None;
        }
        if !demand.relations.contains(&relation) {
            relations.insert(relation);
        }
    }
    // The browser has all that a view needs which reads only values of the tab.
    let of_tab = demand.projected_only && tab;
    if relations.is_empty() && !of_tab && !demand.text_properties.contains_key(&id) {
        return None;
    }
    if id == demand.subscription.view {
        let query = &plan.queries[&plan.views[&id].query];
        if matches!(query.nodes.first()?.operator, Operator::Scan { .. })
            && !views::single_summary(plan, id)
        {
            return None;
        }
    }
    if plan
        .templates
        .values()
        .filter(|t| t.view == id)
        .flat_map(|t| client::projected::sites(&t.root))
        .any(|site| {
            // A button bound to the page's own handler adds no source of
            // rows or checked text. Other captures stay with the server.
            let TemplateNode::Application { sub_plan, bindings } = site else {
                return true;
            };
            let part = &plan.sub_plans[sub_plan];
            let SubPlanTarget::Plan { hash } = part.target else {
                return true;
            };
            if bindings.is_empty() && part.bindings.is_empty() {
                return true;
            }
            part.bindings
                .iter()
                .chain(bindings)
                .any(|(&input, binding)| {
                    !matches!(binding, Binding::Verb { .. })
                        || client::projected::parent_verbs(plan, hash, input).is_none()
                })
        })
    {
        return None;
    }
    Some(relations)
}

/// An unbound component can require a public string even when the
/// display can read a private one. Keep its blank replacement on the server.
fn checked_value(node: &TemplateNode, checked: &impl Fn(HoleId) -> bool) -> bool {
    let children = match node {
        TemplateNode::Fragment { children } => children,
        TemplateNode::Element {
            tag,
            attributes,
            children,
            ..
        }
        | TemplateNode::Component {
            component: tag,
            properties: attributes,
            children,
            ..
        } => {
            if (!node.uses_native_properties() || tag.index_key().contains(&b'-'))
                && attributes.iter().any(|(name, value)| {
                    name.index_key() == b"value" && value.hole().is_some_and(checked)
                })
            {
                return true;
            }
            children
        }
        TemplateNode::Guest { .. } => return true,
        _ => return false,
    };
    children.iter().any(|child| checked_value(child, checked))
}

/// Reads just the instance's rows. A directory can serve a window without
/// installing the relation in the sequencer. Count that collection before
/// reading any values so a long list stays a window.
fn collect(
    read: &projection::Read,
    plan: &ExecutablePlan,
    reader: &Reader,
    relation: RelationId,
    limit: usize,
) -> HostResult<Option<Vec<ConfirmedRow>>> {
    let key = key(plan, relation);
    let directory = reader.selection.directory.as_ref();
    let mut rows = vec![];
    if let Some(source) = read.root.relation(key) {
        let mut slots = source.slots();
        // Without the configured projection, a limit on all the row
        // headers would let sibling owners affect the choice of hold.
        if directory.is_none() && !reader.selection.excluded.is_empty() {
            return Ok(None);
        }
        for slot in slots.by_ref().take(limit) {
            let header = source.row_header(slot).ok_or("Missing row header")?;
            if reader.visible(plan, relation, &header) {
                if rows.len() == limit {
                    return Ok(None);
                }
                let Some(row) = source.unindexed_row(slot) else {
                    return Ok(None);
                };
                rows.push(confirmed_row(relation, row));
            }
        }
        if slots.next().is_none() {
            return Ok(Some(rows));
        }
        // Even excluded slots count toward the scan limit. Seek this
        // owner if the installation has an owner index.
        rows.clear();
    }
    if let Some(directory) = directory {
        let complete = read.store.read_accounted(|snapshot| {
            let owner = directory.collection_scope(
                relation,
                plan.relations[&relation].scope,
                read.actor.principal,
            );
            let count = read.collection_len(snapshot, key, owner)?;
            if count > limit {
                return Ok(false);
            }
            snapshot.scan_selected(key, Some(owner), |batch| {
                rows.extend(
                    batch
                        .into_iter()
                        .map(|row| confirmed_row(relation, row.into())),
                );
                Ok(())
            })?;
            Ok(rows.len() == count && rows.iter().all(|r| reader.visible(plan, relation, &r.row)))
        })?;
        if !complete {
            return Ok(None);
        }
    } else {
        return Ok(None);
    }
    Ok(Some(rows))
}
