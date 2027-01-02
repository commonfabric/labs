//! Chooses the complete inputs that can replace a checked view on the wire.
//! The server keeps its own projection for the next change of the page.

use super::*;
use commonfabric_core_compiler::needs::{member_fields, needs};
use commonfabric_core_exec::client::lookups::{self, Lookup};

/// Bound on the combined input rows that the browser draws for one page.
pub(crate) const MAX_ROWS: usize = 50;

/// A short list can still contain large values outside the view. Leave room
/// for the plan, finished windows and the other subscriptions in the frame.
const MAX_INPUT_BYTES: usize = 512 * 1024;

/// The complete relations that the page gets beside its finished views.
#[derive(Clone, Default)]
pub(crate) struct Holds {
    /// For each view that the browser can compute, what it reads.
    views: BTreeMap<ViewId, Inputs>,

    /// Those of them that the browser computes since the last delivery.
    computed: BTreeSet<ViewId>,

    /// The relations with the inputs of the handlers on the page. Each comes with
    /// those that its rows refer to.
    handlers: BTreeSet<BTreeSet<RelationId>>,

    /// The inputs of these handlers whose values a wish finds.
    handler_wishes: BTreeSet<InputId>,

    /// The relations of the last delivery.
    complete: BTreeSet<RelationId>,

    /// The rows that optional references in these relations name and that the page
    /// does not find there (DATA-15).
    removed: Vec<Id>,

    /// Whether the page learns which rows are removed.
    names_removed: bool,

    /// Whether the page learns which views it computes.
    told: bool,

    /// Whether the browser can compute a view again that came finished. It then
    /// drops the finished window. Another browser keeps the window for the rest
    /// of the subscription.
    returns: bool,

    // Last complete list sent to this recipient, by generation, batch and owner.
    lists: BTreeMap<RelationId, (u64, u64, [u8; 32])>,
}

/// What views look up: the inputs with a wish, and the fields of other instances.
type Lookups = (BTreeSet<InputId>, PlanKeys<(InterfaceId, ExportFieldId)>);

/// What the page needs to compute a view.
#[derive(Clone, Default)]
struct Inputs {
    relations: BTreeSet<RelationId>,

    /// The inputs whose values a wish finds.
    wishes: BTreeSet<InputId>,

    /// The fields that the view reads of other instances.
    members: PlanKeys<(InterfaceId, ExportFieldId)>,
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
        let lookups = told && abilities.looked_up_values;
        let checked = checked_views(plan, demand, abilities);
        for &id in demand.remote.difference(&checked) {
            // Keep unrelated lists as windows. A control can change several
            // views, including a list outside the template of the button.
            let predicts =
                affected.contains(&id) || demand.projected_only && browser.predicted.contains(&id);
            if !predicts && !demand.text_properties.contains_key(&id) {
                continue;
            }
            if let Some(inputs) = inputs(plan, policy, demand, id, lookups) {
                holds.insert(id, inputs);
            }
        }
        let handlers = if told && demand.projected_only {
            handler_inputs(plan, policy, demand, &browser.handlers, lookups)
        } else {
            BTreeSet::new()
        };
        let handler_wishes = if lookups {
            handler_wishes(plan, &browser.handlers)
        } else {
            BTreeSet::new()
        };
        if !told {
            keep_controls(plan, policy, demand, &mut holds);
        }
        Self {
            computed: holds.keys().copied().collect(),
            views: holds,
            handlers,
            handler_wishes,
            told,
            names_removed: abilities.removed_rows,
            returns: lookups,
            ..Default::default()
        }
    }

    pub fn is_empty(&self) -> bool {
        self.views.is_empty() && self.handlers.is_empty() && self.handler_wishes.is_empty()
    }

    pub fn contains(&self, view: ViewId) -> bool {
        self.computed.contains(&view)
    }

    /// The relations that the page can need, those of its views first.
    pub fn relations(&self) -> impl Iterator<Item = RelationId> + '_ {
        let views = self.views.values().map(|inputs| &inputs.relations);
        views.chain(&self.handlers).flatten().copied()
    }

    /// The relations of which the last delivery had every row.
    pub fn complete(&self) -> &BTreeSet<RelationId> {
        &self.complete
    }

    /// The removed rows that the rows of the last delivery refer to.
    pub fn removed(&self) -> &[Id] {
        &self.removed
    }

    /// The views that the browser can compute.
    pub fn views(&self) -> impl Iterator<Item = ViewId> + '_ {
        self.views.keys().copied()
    }

    /// The views of the last delivery that the page computes, if it is told.
    pub fn computed(&self) -> PlanKeys<ViewId> {
        let computed = self.computed.iter().filter(|_| self.told);
        computed.copied().collect()
    }

    pub fn omit(&self, image: &mut views::Image) {
        image.retain(|(view, _), _| !self.contains(*view));
    }

    /// Rechecks the complete input set at the same cut as the finished views.
    /// Without an input, the views that read it come finished.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn deliver(
        &mut self,
        read: &projection::Read,
        verified: &commonfabric_core_exec::VerifiedPlan,
        image: &mut views::Image,
        withdrawn: bool,
        previous: Option<(&Recipient, u32)>,
        worlds: &Worlds,
        known: &lookups::Known,
    ) -> HostResult<(Vec<ConfirmedRow>, lookups::LookedUp)> {
        if withdrawn {
            self.computed.clear();
            self.lists.clear();
            self.keep_computed();
        }
        if withdrawn || self.is_empty() {
            self.complete.clear();
            self.removed.clear();
            return Ok(Default::default());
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
        let delivered = self.fill(
            plan,
            policy,
            image,
            known,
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
                    if singleton && directory.is_none() {
                        return Ok(None);
                    }
                    // Only the current projection knows that it has seen every
                    // row of this person. Never count or scan other owners to
                    // decide whether this input fits.
                    let found = match worlds.collection(read, verified, relation, remaining) {
                        Some(world::Collection::Complete(rows)) => Some(rows),
                        // The page of an instance reads a list after it opens. The
                        // store finds the rows by their owner.
                        None if !singleton && directory.is_some() => {
                            owned(read, plan, &reader, relation, remaining)?
                        }
                        _ => None,
                    };
                    let Some(rows) = found else {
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
        // The recipient has no copy of a list that did not go to the page.
        lists.retain(|relation, _| self.complete.contains(relation));
        self.lists = lists;
        Ok(delivered)
    }

    /// Chooses the relations that the page gets, each with all of its rows, and
    /// the `known` values that its views read. `find` returns nothing for a
    /// relation that the page cannot have whole. It gets the number of rows that
    /// still fit, and `admits` says whether the person and the display may read
    /// each field of a row.
    // SPEC-PENDING https://github.com/commonfabric/specs/pull/143
    fn fill(
        &mut self,
        plan: &ExecutablePlan,
        policy: &BrowserPolicy,
        image: &mut views::Image,
        known: &lookups::Known,
        admits: &mut dyn FnMut(&ConfirmedRow) -> bool,
        mut find: impl FnMut(
            RelationId,
            usize,
            &mut dyn FnMut(&ConfirmedRow) -> bool,
        ) -> HostResult<Option<Vec<ConfirmedRow>>>,
    ) -> HostResult<(Vec<ConfirmedRow>, lookups::LookedUp)> {
        self.complete.clear();
        // Without an output, a page that is not told which views it computes
        // takes the view for one in a closed region.
        if !self.told {
            self.views
                .retain(|view, _| image.keys().any(|(id, _)| id == view));
        }
        let mut available = BTreeMap::new();
        let mut remaining = MAX_ROWS;
        let mut bytes = MAX_INPUT_BYTES;
        let mut requested = BTreeSet::new();
        // Without the value of a wish the view comes finished, so its rows take no
        // room.
        let finds = |inputs: &&Inputs| {
            let mut wishes = inputs.wishes.iter().map(|&id| Lookup::Wish(id));
            wishes.all(|wish| known.get(wish).is_some())
        };
        let views = self.views.values().filter(finds);
        let relations = views.map(|inputs| &inputs.relations).chain(&self.handlers);
        for &relation in relations.flatten() {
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
        let whole = self.views.iter().filter(|(view, inputs)| {
            let mut relations = inputs.relations.iter();
            relations.all(|id| available.contains_key(id))
                && image
                    .iter()
                    .all(|((id, _), output)| id != *view || output.reason.is_none())
        });
        self.computed = whole.map(|(view, _)| *view).collect();
        let looked_up = self.look_up(plan, known, &available, (bytes, remaining));
        self.keep_computed();
        self.omit(image);
        let found = |ids: &&BTreeSet<_>| ids.iter().all(|id| available.contains_key(id));
        let handlers = self.handlers.iter().filter(found);
        let views = self.computed.iter().map(|view| &self.views[view].relations);
        let needed = views.chain(handlers).flatten().copied();
        let needed: BTreeSet<_> = needed.collect();
        available.retain(|id, _| needed.contains(id));
        self.complete.extend(available.keys());
        self.removed.clear();
        if self.names_removed {
            // A relation comes with those that its rows refer to, each with every
            // row. So only a removed row is missing.
            let rows = || available.values().flatten();
            let mut named = BTreeSet::new();
            demand::optional_references(plan, rows(), &mut named);
            for row in rows() {
                named.remove(&row.row.id);
            }
            self.removed = named.into_iter().map(Id::from_bytes).collect();
        }
        Ok((available.into_values().flatten().collect(), looked_up))
    }

    /// Lets a view that comes finished stay so, if the browser cannot drop the
    /// window later.
    fn keep_computed(&mut self) {
        if !self.returns {
            let computed = &self.computed;
            self.views.retain(|view, _| computed.contains(view));
        }
    }

    /// Chooses the `known` values that the views and handlers read besides their
    /// `rows`. The page computes only the views for which it gets them all. `left`
    /// is the size that is left for them, and the number of items in their lists.
    fn look_up(
        &mut self,
        plan: &ExecutablePlan,
        known: &lookups::Known,
        rows: &BTreeMap<RelationId, Vec<ConfirmedRow>>,
        mut left: (usize, usize),
    ) -> lookups::LookedUp {
        let mut looked_up = lookups::LookedUp::new();
        let views = &self.views;
        self.computed.retain(|view| {
            let Inputs {
                relations,
                wishes,
                members,
            } = &views[view];
            let read = |(id, interface): (Id, InterfaceId)| {
                let fields = members.iter().filter(move |field| field.0 == interface);
                fields.map(move |&(_, field)| Lookup::Member(id, interface, field))
            };
            let mut pending: Vec<_> = wishes.iter().copied().map(Lookup::Wish).collect();
            if !members.is_empty() {
                let named = relations.iter();
                let named = named.flat_map(|id| lookups::instances(plan, *id, &rows[id]));
                pending.extend(named.flat_map(read));
            }
            let mut own = BTreeMap::new();
            let (mut bytes, mut items) = left;
            while let Some(lookup) = pending.pop() {
                if own.contains_key(&lookup) {
                    continue;
                }
                let Some((found, instances)) = known.get(lookup) else {
                    return false;
                };
                if !looked_up.contains_key(&lookup) {
                    let (size, length) = found.size();
                    let rest = bytes.checked_sub(size).zip(items.checked_sub(length));
                    let Some(rest) = rest else {
                        return false;
                    };
                    (bytes, items) = rest;
                }
                // The value can name other instances, whose fields the view reads
                // too.
                pending.extend(instances.iter().copied().flat_map(read));
                own.insert(lookup, Some(found.clone()));
            }
            left = (bytes, items);
            looked_up.extend(own);
            true
        });
        // A press whose handler lacks one of these waits for the server.
        for lookup in self.handler_wishes.iter().copied().map(Lookup::Wish) {
            let Some((found, _)) = known.get(lookup) else {
                continue;
            };
            if looked_up.contains_key(&lookup) {
                continue;
            }
            let (size, length) = found.size();
            let rest = left.0.checked_sub(size).zip(left.1.checked_sub(length));
            if let Some(rest) = rest {
                left = rest;
                looked_up.insert(lookup, Some(found.clone()));
            }
        }
        looked_up
    }

    /// What the views and handlers look up, or nothing if none looks up a value.
    pub fn lookups(&self) -> Option<Lookups> {
        let wishes = self.views.values().flat_map(|inputs| &inputs.wishes);
        let wishes = wishes.chain(&self.handler_wishes);
        let members = self.views.values().flat_map(|inputs| &inputs.members);
        let (wishes, members): (BTreeSet<_>, PlanKeys<_>) =
            (wishes.copied().collect(), members.copied().collect());
        (!wishes.is_empty() || !members.is_empty()).then_some((wishes, members))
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

    /// Delivers the relations that a page of the directory has read whole, and
    /// the looked-up values.
    pub(crate) fn deliver_read(
        &mut self,
        plan: &ExecutablePlan,
        policy: &BrowserPolicy,
        image: &mut views::Image,
        mut read: WholeRows,
        known: &lookups::Known,
        admits: &mut dyn FnMut(&ConfirmedRow) -> bool,
    ) -> HostResult<(Vec<ConfirmedRow>, lookups::LookedUp)> {
        self.fill(plan, policy, image, known, admits, |relation, _, admits| {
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

/// The views with a value that only the server checks or adds, such as the text
/// of an editor. The browser gets them finished. Another view can still get the
/// rows that such a view reads, because each of these rows needs the clearance
/// of the person and of the display. A browser that cannot decide where a link
/// leads takes the title of the page only from a finished view too.
fn checked_views(
    plan: &ExecutablePlan,
    demand: &Demand,
    abilities: demand::Abilities,
) -> BTreeSet<ViewId> {
    let links = abilities.computed_views && abilities.computed_links;
    let files = abilities.computed_views && abilities.computed_files;
    let templates = plan.templates.iter().filter(|&(&id, template)| {
        template.has_reviewed_event()
            || template.holes.keys().any(|&hole| plan.shared_editor(id, hole).is_some())
            || template.holes.values().any(|hole| match &hole.sink {
                SinkClass::Trusted { .. } => true,
                SinkClass::ComponentProperty { property } => {
                    commonfabric_core_verify::emptied_property(property.index_key())
                }
                SinkClass::InsideLink | SinkClass::OutsideLink | SinkClass::Title => !links,
                sink => *sink == SinkClass::BlobSource && !files,
            })
            || template.root.gives_files()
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
    holds: &mut BTreeMap<ViewId, Inputs>,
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
/// An input is a field of a row of the instance, so each relation has one row,
/// which comes with the relations that it refers to.
fn handler_inputs(
    plan: &ExecutablePlan,
    policy: &BrowserPolicy,
    demand: &Demand,
    handlers: &BTreeSet<HandlerId>,
    lookups: bool,
) -> BTreeSet<BTreeSet<RelationId>> {
    handlers
        .iter()
        .flat_map(|id| plan.handlers[id].state.values())
        .filter_map(|input| Some(policy.inputs.get(input)?.relation))
        .filter(|id| plan.relations[id].scope != Scope::PerSession)
        .filter_map(|id| with_targets(plan, policy, demand, id, lookups))
        .collect()
}

/// The inputs of `handlers` whose values a wish finds.
fn handler_wishes(plan: &ExecutablePlan, handlers: &BTreeSet<HandlerId>) -> BTreeSet<InputId> {
    let inputs = handlers.iter();
    let inputs = inputs.flat_map(|id| plan.handlers[id].state.values());
    inputs
        .copied()
        .filter(|id| plan.inputs[id].wish.is_some())
        .collect()
}

/// The relation with those that its rows refer to, or nothing if the page cannot
/// get the whole rows of one of them. The browser reads no row with a reference
/// to one that it lacks.
fn with_targets(
    plan: &ExecutablePlan,
    policy: &BrowserPolicy,
    demand: &Demand,
    relation: RelationId,
    lookups: bool,
) -> Option<BTreeSet<RelationId>> {
    let mut relations = BTreeSet::from([relation]);
    let fields = plan.relations[&relation].fields.values();
    let types = fields.map(|field| field.ty.ty).collect();
    demand::include_type_targets(plan, types, &mut relations)?;
    let mut all = relations.iter();
    all.all(|&id| whole(plan, policy, demand, id, lookups))
        .then_some(relations)
}

/// Whether the page can get whole rows of a relation, apart from what they refer
/// to. A row can refer to an instance only if the page gets looked-up values.
fn whole(
    plan: &ExecutablePlan,
    policy: &BrowserPolicy,
    demand: &Demand,
    relation: RelationId,
    lookups: bool,
) -> bool {
    // The page's copy of such a row can lack fields.
    if demand.edits(relation) {
        return false;
    }
    let def = &plan.relations[&relation];
    // A field that each person has can start with a default whose readers the
    // declaration limits. Only the server checks that default.
    let checked = columns::limits_a_person(plan, def)
        && policy
            .inputs
            .values()
            .any(|field| field.relation == relation);
    (def.scope != Scope::PerSession && !checked)
        && def.source == RelationSource::Stored
        && plan
            .interface
            .field_scopes
            .keys()
            .all(|field| field.relation != relation)
        && demand::carries_instances(plan, def).is_some_and(|instances| !instances || lookups)
        && def
            .fields
            .values()
            .all(|field| field.storage != StorageClass::CollaborativeText)
}

/// A mounted list can use a different hold from its parent. A top-level
/// scan with a client-supplied window stays with the server.
fn inputs(
    plan: &ExecutablePlan,
    policy: &BrowserPolicy,
    demand: &Demand,
    id: ViewId,
    lookups: bool,
) -> Option<Inputs> {
    let mut found = Inputs::default();
    let relations = &mut found.relations;
    let mut tab = false;
    let mut tab_instance = false;
    let mut own_instance = false;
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
                let functions = query.dependencies(plan).functions;
                let needs = needs(plan, functions.iter().copied());
                if needs.elsewhere || needs.server || needs.members && !lookups {
                    return None;
                }
                if needs.members {
                    found.members.extend(member_fields(plan, functions));
                }
                continue;
            }
            ViewInput::Relation { relation } | ViewInput::NextExpiry { relation } => relation,
            ViewInput::Binding { input } if plan.inputs[&input].wish.is_some() => {
                if !lookups {
                    return None;
                }
                found.wishes.insert(input);
                continue;
            }
            ViewInput::Binding { input } => {
                let relation = policy.inputs.get(&input)?.relation;
                // A tab already has its own drafts and selections. They
                // require neither a stored singleton nor its support rows.
                if plan.relations[&relation].scope == Scope::PerSession {
                    tab = true;
                    tab_instance |= plan.holds_instance(plan.inputs[&input].ty, None);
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
        let needed = with_targets(plan, policy, demand, relation, lookups)?;
        // The page has these rows already.
        let (own, needed): (Vec<_>, Vec<_>) =
            (needed.into_iter()).partition(|id| demand.relations.contains(id));
        own_instance |= own
            .iter()
            .any(|id| demand::carries_instances(plan, &plan.relations[id]) != Some(false));
        relations.extend(needed);
    }
    // Only the rows that come with the views say which instances the page needs.
    // A tab can also keep an instance that no row names any longer.
    if (tab_instance || own_instance) && !found.members.is_empty() {
        return None;
    }
    // A view that reads only values of the tab or of a wish needs no rows.
    let no_rows = demand.projected_only && tab || !found.wishes.is_empty();
    if relations.is_empty() && !no_rows && !demand.text_properties.contains_key(&id) {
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
    if embeds(plan, id) {
        return None;
    }
    Some(found)
}

/// Whether a view shows something that the browser does not draw from the values
/// of the view: a view of another instance, or a pattern that a value chooses.
///
/// A press in a pattern names the row that shows it. The browser and the server
/// have the same identifiers for these rows, because a list has patterns only for
/// stored rows, or for the values of an array, which comes finished.
pub(super) fn embeds(plan: &ExecutablePlan, id: ViewId) -> bool {
    let templates = plan.templates.values().filter(|t| t.view == id);
    let mut sites = templates.flat_map(|t| client::projected::sites(&t.root));
    sites.any(|site| {
        let TemplateNode::Application { sub_plan, .. } = site else {
            return true;
        };
        !matches!(plan.sub_plans[sub_plan].target, SubPlanTarget::Plan { .. })
    })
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
    }
    owned(read, plan, reader, relation, limit)
}

/// Reads the rows that belong to the page of an instance, and of a list that each
/// person has only those of the reader. No other row affects the result.
fn owned(
    read: &projection::Read,
    plan: &ExecutablePlan,
    reader: &Reader,
    relation: RelationId,
    limit: usize,
) -> HostResult<Option<Vec<ConfirmedRow>>> {
    let Some(directory) = reader.selection.directory.as_ref() else {
        return Ok(None);
    };
    let key = key(plan, relation);
    let mut rows = vec![];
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
    Ok(complete.then_some(rows))
}
