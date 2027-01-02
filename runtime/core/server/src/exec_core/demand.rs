//! Determines which stored relations a mounted view and its gestures use.

use super::*;
use commonfabric_core_exec::{Datum, Reference};

pub(super) struct Demand {
    pub subscription: BrowserSubscription,
    pub request_id: u32,
    pub join_responses: bool,
    pub missing_requests: Vec<crate::directory::application::Missing>,
    pub parameters: Vec<u8>,
    pub relations: BTreeSet<RelationId>,
    pub targets: BTreeSet<RelationId>,
    /// A tab can name a row whose absence it needs to know without receiving
    /// the row as support for a stored reference.
    pub tab_targets: BTreeSet<RelationId>,
    /// The relations whose rows an optional reference in a row of another one
    /// can name. Removing such a row changes what the reference reads.
    pub optional_targets: BTreeMap<RelationId, BTreeSet<RelationId>>,
    /// The same for the optional references in single values that a view reads.
    pub optional_values: BTreeMap<FieldUse, BTreeSet<RelationId>>,
    pub mounted: BTreeSet<ViewId>,
    // Only a selected arm in the renderer's checked walk needs these collections.
    pub deferred: BTreeMap<ViewId, BTreeSet<RelationId>>,
    /// The relations of `deferred` that nothing else on the page needs whole.
    pub optional: BTreeSet<RelationId>,
    pub children: BTreeSet<PlanHash>,
    pub project_children: bool,
    /// Whether the page shows instances and opens them itself (CLIENT-41).
    pub opens_parts: bool,
    pub captures: BTreeSet<RelationId>,
    // Dynamic providers in the last successfully released projection.
    pub applied: BTreeMap<Id, PlanHash>,
    /// Whether `applied` changed since the connection learned its session rows.
    pub members_changed: bool,
    pub member_interfaces: BTreeSet<InterfaceId>,
    pub slots: BTreeSet<views::Slot>,
    pub projected_editors: BTreeMap<InputId, ProjectedEditor>,
    pub display_views: BTreeSet<ViewId>,
    pub session_inputs: BTreeSet<[u8; 32]>,
    pub session_editors: BTreeMap<ViewId, BTreeMap<FieldId, FieldUse>>,
    pub text_properties: BTreeMap<ViewId, BTreeMap<FieldId, SinkClass>>,
    pub projected_only: bool,
    pub holds: holds::Holds,
    /// What the last projection looked up for the views that the page computes.
    pub known: commonfabric_core_exec::client::lookups::Known,
    pub prediction: BTreeSet<RelationId>,
    // A slow writer can lose the removal while this projection is unavailable.
    pub withdrawn: Option<Box<FirstMessage>>,
    pub remote: BTreeSet<ViewId>,
    /// The relations with the states of the calls that each view reads.
    pub calls: BTreeMap<ViewId, BTreeSet<RelationId>>,
    pub controls: BTreeMap<FieldUse, (u64, views::Field)>,
    /// The rows that the tab's values named when `removed` last ran.
    pub chosen: BTreeSet<[u8; 32]>,
    /// The rows that the values of the tab named which its last events carried
    /// or wrote.
    /// The tab can copy a reference without an event (CLIENT-52).
    pub carried: BTreeMap<FieldUse, BTreeSet<[u8; 32]>>,
    /// What the person could read when `removed` last held for the page.
    pub rights: Option<Box<Rights>>,
    /// Earliest expiry among the targets of the page and its tab.
    pub reference_expiry: ProviderExpiry,

    /// The removed rows that the rows of `relations`, their support and the values
    /// of the tab refer to. The lists in `holds` have their own.
    pub missing: Vec<Id>,
    /// The batch of the image that `removed` last looked at.
    pub loaded: u64,
    pub waiting: crate::directory::application::Waiting,
    pub position: commonfabric_core_kernel::MemoPosition,
    /// The labels of the policies in the last projection. They change with the
    /// people of a role, and that changes no position.
    pub policies: PlanTable<PolicyId, u32>,
    pub viewer_role: Option<Role>,
    pub role_revision: u64,
    pub links: links::LinkWindow,
    pub bindings: commonfabric_core_exec::eval::invalidation::Bindings,
    pub wishes: BTreeSet<InputId>,
    pub targets_read: BTreeSet<Target>,
    /// Whether the page or one of its parts shows a value of another instance, which
    /// can read further ones for it.
    pub shows_exports: bool,
    /// The same, for a page that itself reads the instances which its rows
    /// name. A page with a place for an instance that it cannot draw does not.
    pub reads_members: bool,
    /// The last second for which the time inputs and the rows of the last
    /// projection are current.
    pub expiry: ProviderExpiry,
    pub leaves: mounts::Leaves,
    /// What the last projection read. `None` if something else can change it.
    pub read: Option<Box<projection::Basis>>,
    pub cache: commonfabric_core_exec::demand::Views<
        Result<views::Output, commonfabric_core_exec::Refusal>,
    >,
}

pub(super) struct ProjectedEditor {
    field: FieldUse,
    copies: BTreeSet<(ViewId, FieldId)>,
}

impl Demand {
    /// Browser-only pages read their support rows without starting a view
    /// evaluation. Each walk replaces only the deadlines it observed.
    pub(super) fn next_expiry(&self) -> ProviderExpiry {
        let mut expiry = self.expiry;
        expiry.include(self.reference_expiry);
        expiry
    }

    /// Forgets what the previous projection read. Its cached results do not
    /// outlive its expiry, because a row expires with no change of position.
    pub(super) fn begin(&mut self, time: u64) {
        self.targets_read.clear();
        if std::mem::take(&mut self.expiry).passed(time as i64) {
            self.cache.park();
        }
    }

    /// The end of the period that the views of the page read at `time`. Every
    /// view counts if the server evaluates one of them, because the branch
    /// that shows a list can depend on a view that the browser evaluates.
    pub(super) fn period_end(&self, plan: &ExecutablePlan, time: u64) -> ProviderExpiry {
        if self.remote.is_empty() {
            return Default::default();
        }
        ProviderExpiry::views(plan, &self.mounted, time)
    }
}

impl ProjectedEditor {
    fn shown(&self, image: &views::Image, value: &Stored) -> bool {
        image.iter().any(|((view, _), output)| {
            output.rows.iter().any(|row| {
                row.fields.iter().any(|(&column, copy)| {
                    self.copies.contains(&(*view, FieldId(column)))
                        && copy.value.as_ref() == Some(value)
                })
            })
        })
    }
}

pub(super) fn checked_destinations(plan: &ExecutablePlan) -> bool {
    plan.templates
        .values()
        .flat_map(|t| t.holes.values())
        .any(|h| checked_destination(&h.sink))
}

/// Whether the server decides where a value of this sink may lead.
pub(super) fn checked_destination(sink: &SinkClass) -> bool {
    matches!(
        sink,
        SinkClass::InsideLink | SinkClass::OutsideLink | SinkClass::Title | SinkClass::BlobSource
    )
}

/// Returns whether `plan` shows an instance that a row of its own names. Such an
/// instance can have any plan, and the browser does not get it. The plans of the
/// items of a `Members` input are installed with the page, so the browser draws
/// those items itself.
///
/// `window::mounts_instances` asks a wider question: whether the page can mount
/// any instance. It also counts these items and a pattern that a value chooses,
/// whose plans the browser does get.
pub(crate) fn shows_members(plan: &ExecutablePlan) -> bool {
    member_places(plan).any(|items| !items)
}

/// Returns whether `plan` shows the items of a `Members` input.
fn shows_items(plan: &ExecutablePlan) -> bool {
    member_places(plan).any(|items| items)
}

/// Returns for each template that shows an instance whether that is an item of a
/// `Members` input.
fn member_places(plan: &ExecutablePlan) -> impl Iterator<Item = bool> {
    let templates = plan.templates.values();
    let templates = templates.filter(|t| client::projected::member_holes(t).next().is_some());
    templates.map(|template| {
        let view = template.view;
        let inputs = dependencies(plan, [ViewInput::View { view }]);
        inputs.iter().any(|input| {
            let ViewInput::Members { collection, .. } = input else {
                return false;
            };
            matches!(collection, CollectionSource::Binding { .. })
        })
    })
}

/// A row can select a declaration from the page, including one bound
/// in a handler. A site that only creates instances supplies no part.
fn choices<'a>(
    plan: &'a ExecutablePlan,
    made: &'a BTreeSet<SubPlanUseId>,
) -> impl Iterator<Item = PlanHash> + 'a {
    plan.sub_plans
        .iter()
        .filter_map(|(id, sub)| match sub.target {
            SubPlanTarget::Plan { hash } if !made.contains(id) => Some(hash),
            _ => None,
        })
}

/// The server composes parts that receive a collection, a writable stored
/// field or their own state. A projected value alone cannot supply the row
/// that the handler writes.
pub(crate) fn passes_storage<'a>(
    assets: &PlanAssets,
    plans: impl IntoIterator<Item = &'a ExecutablePlan>,
) -> bool {
    let mut passes = false;
    let mut local = false;
    let mut chosen = false;
    for plan in plans {
        for template in plan.templates.values() {
            for node in client::projected::sites(&template.root) {
                let TemplateNode::Application { sub_plan, bindings } = node else {
                    continue;
                };
                let site = &plan.sub_plans[sub_plan];
                passes |= site
                    .bindings
                    .values()
                    .chain(bindings.values())
                    .any(|binding| match binding {
                        Binding::Collection { .. } => true,
                        Binding::Input { input } => {
                            let ty = plan.inputs[input].ty;
                            let TypeDef::Reference {
                                kind: RefKind::Writable { row_type, field },
                            } = plan.types[ty.0 as usize]
                            else {
                                return false;
                            };
                            plan.relations.iter().any(|(&relation, def)| {
                                let column = FieldUse { relation, field };
                                def.row_type == row_type
                                    && plan
                                        .interface
                                        .field_scopes
                                        .get(&column)
                                        .copied()
                                        .unwrap_or(def.scope)
                                        != Scope::PerSession
                            })
                        }
                        _ => false,
                    });
                if let SubPlanTarget::Plan { hash } = site.target
                    && let Some(child) = assets.entries.get(&hash)
                {
                    let bound =
                        |id: &InputId| site.bindings.contains_key(id) || bindings.contains_key(id);
                    let child = child.installed.verified();
                    for scope in lookups::kept_fields(&child, bound) {
                        if scope == Scope::PerUser {
                            return false;
                        }
                        local = true;
                    }
                    passes |= part_state::keeps(assets, &child, false, bound);
                } else if !chosen && plan.interface.ref_sites.contains_key(sub_plan) {
                    chosen = choices(plan, &lookups::made(plan)).any(|hash| {
                        assets.entries.get(&hash).is_some_and(|child| {
                            part_state::keeps(assets, &child.installed.verified(), true, |_| false)
                        })
                    });
                }
            }
        }
    }
    // The server resolves a choice and its state together. In that case
    // the same walk has to bind the session fields of the other parts too.
    chosen || (passes && !local)
}

/// Why the server computes every view of a page, so that the browser gets
/// finished views and not the rows that they read.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Finished {
    /// A reviewed control needs confirmed view labels and provenance for its
    /// disclosure set, even on a locally editable root.
    ReviewedWriter,
    /// The page opens instances or the server composes its embedded patterns.
    Parts,
    /// The page or an embedded pattern shows a value of another instance, which
    /// the server reads.
    Instances,
    /// The instance was not created as the root of its space.
    NotRoot,
    /// A field has a scope of its own within a shared row, or a value that each
    /// person has declares its readers, or a stored singleton requires evidence.
    Private,
    /// The page has a link, a title or an image, and the kernel checks where
    /// its address leads.
    Destination,
    /// The page requires or provides text that several people edit.
    TextContract,
}

/// Lists the reasons that apply to a page of `plan`. Each is examined only when
/// the caller asks for it.
pub(super) fn finished(
    plan: &ExecutablePlan,
    policy: &BrowserPolicy,
    project_children: bool,
    reads_members: bool,
    directory: bool,
) -> impl Iterator<Item = Finished> {
    let applies = move |reason: &Finished| match reason {
        Finished::ReviewedWriter => !plan.interface.reviewed_writers.is_empty(),
        Finished::Parts => project_children,
        Finished::Instances => reads_members,
        Finished::NotRoot => directory,
        Finished::Private => {
            // A browser receives a whole row, including fields the page omits.
            columns::private(plan)
                || policy
                    .inputs
                    .values()
                    .any(|field| columns::requires_evidence(plan, &plan.relations[&field.relation]))
        }
        Finished::Destination => checked_destinations(plan),
        Finished::TextContract => !plan.interface.text_contracts.is_empty(),
    };
    let reasons = [
        Finished::ReviewedWriter,
        Finished::Parts,
        Finished::Instances,
        Finished::NotRoot,
        Finished::Private,
        Finished::Destination,
        Finished::TextContract,
    ];
    reasons.into_iter().filter(applies)
}

/// The directory resolves membership, checked destinations and the endpoints of
/// captured verbs in the mounted plan's own namespace.
pub(crate) fn needs_mounted_window(
    assets: &PlanAssets,
    parent: &ExecutablePlan,
    child: &commonfabric_core_exec::VerifiedPlan,
) -> bool {
    // The same child plan can appear in a direct slot and under another
    // parent. Only a direct slot has the root's event namespace.
    let made = lookups::made(child);
    let nested_verb = child.sub_plans.iter().any(|(id, site)| {
        if made.contains(id) {
            return false;
        }
        let receives_verb = |plan: &ExecutablePlan| {
            plan.inputs.values().any(|input| {
                matches!(
                    plan.types[input.ty.0 as usize],
                    TypeDef::Reference {
                        kind: RefKind::Verb { .. }
                    }
                )
            })
        };
        match site.target {
            SubPlanTarget::Plan { hash } => assets
                .entries
                .get(&hash)
                .is_none_or(|entry| receives_verb(&entry.installed.verified())),
            SubPlanTarget::Reference { interface } => assets.entries.values().any(|entry| {
                let plan = entry.installed.verified();
                plan.interface.provides.contains_key(&interface) && receives_verb(&plan)
            }),
        }
    });
    nested_verb
        || child.reads_membership()
        || !calls::read_by_views(child).is_empty()
        || !child.interface.reviewed_writers.is_empty()
        || checked_destinations(child)
        || child.templates.values().any(|template| {
            template.has_reviewed_event()
                || template
                    .holes
                    .values()
                    .any(|hole| matches!(hole.sink, SinkClass::Trusted { .. }))
        })
        || child.inputs.iter().any(|(&id, input)| {
            matches!(
                child.types[input.ty.0 as usize],
                TypeDef::Reference {
                    kind: RefKind::Verb { .. }
                }
            ) && client::projected::parent_verbs(parent, child.hash(), id)
                .is_none_or(|routes| reads_captured_list(parent, &routes))
        })
}

/// A repeated part that takes values from its row keeps the list on the
/// server (`holds::inputs()`). Its verb needs a mounted window when it
/// scans that list (CLIENT-50). A standalone button can take a value from
/// the page and still predict a press on a list the page holds.
fn reads_captured_list(plan: &ExecutablePlan, routes: &PlanTable<SiteId, HandlerId>) -> bool {
    plan.templates.values().any(|template| {
        client::projected::sites(&template.root)
            .into_iter()
            .any(|node| {
                let TemplateNode::Application { sub_plan, bindings } = node else {
                    return false;
                };
                let part = &plan.sub_plans[sub_plan];
                let Some(handler) = routes.get(&part.site) else {
                    return false;
                };
                if bindings
                    .values()
                    .chain(part.bindings.values())
                    .all(|b| matches!(b, Binding::Verb { .. }))
                {
                    return false;
                }
                let handler = &plan.handlers[handler];
                let reads = &handler.effects.reads.relations;
                let view = template.view;
                if !views::is_list_view(plan, view) {
                    return false;
                }
                let inputs = dependencies(plan, [ViewInput::View { view }]);
                if !reads
                    .iter()
                    .any(|&relation| inputs.contains(&ViewInput::Relation { relation }))
                {
                    return false;
                }
                let needs = commonfabric_core_compiler::needs::needs(plan, [handler.function]);
                needs.whole_list || needs.lookup
            })
    })
}

/// What the browser of a session can do that decides which rows a page gets.
#[derive(Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Abilities {
    /// It opens the instances that a page shows by itself.
    pub parts: bool,

    /// It learns which views it computes.
    pub computed_views: bool,

    /// It decides where the links of these views lead.
    pub computed_links: bool,

    /// It computes views from values that the server looked up.
    pub looked_up_values: bool,

    /// It learns which rows that the page refers to are removed.
    pub removed_rows: bool,
}

impl Demand {
    /// The relations of which the browser gets rows beside the finished views.
    pub fn released_relations(&self) -> impl Iterator<Item = RelationId> {
        let editors = self.projected_editors.values();
        self.prediction
            .iter()
            .copied()
            .chain(self.holds.relations())
            .chain(editors.map(|editor| editor.field.relation))
    }

    /// Whether the page edits a field of `relation` for this person, and gets
    /// only that field of the row.
    pub fn edits(&self, relation: RelationId) -> bool {
        let mut editors = self.projected_editors.values();
        editors.any(|editor| editor.field.relation == relation)
    }

    /// Hydrate response rows for the server-side join, keeping them out of
    /// the relations released to the browser, and the states of calls.
    pub fn include_responses(&self, plan: &ExecutablePlan, relations: &mut BTreeSet<RelationId>) {
        relations.extend(self.calls.values().flatten());
        if self.join_responses {
            for (&id, rule) in &plan.rules {
                if plan.response_field(id).is_some() {
                    relations.insert(RelationId(id.0));
                    relations.extend(collections(
                        plan,
                        plan.queries[&rule.query].inputs.iter().cloned(),
                    ));
                }
            }
        }
    }

    pub fn control_values(&self) -> crate::directory::application::Controls {
        self.controls
            .iter()
            .map(|(k, (_, v))| (k.clone(), v.clone()))
            .collect()
    }

    /// Takes the committed session fields of one instance of this session.
    /// `call` is the call that left them, if one did.
    pub fn commit_fields(
        &mut self,
        (instance, plan): ([u8; 32], PlanHash),
        batch: u64,
        fields: Option<&crate::directory::application::Controls>,
        call: Option<u64>,
    ) {
        if let Some(fields) = fields
            && self.subscription.instance == instance
            && self.subscription.plan == plan
        {
            self.commit_controls(batch, fields, call);
        } else {
            // An occurrence can be displayed through nested providers.
            self.cache.park();
        }
    }

    /// Writes the values of `call`, or of an event or a refresh.
    pub fn commit_controls(
        &mut self,
        batch: u64,
        edits: &crate::directory::application::Controls,
        call: Option<u64>,
    ) {
        self.cache.park();
        self.waiting.overwrite(edits, call);
        for (key, value) in edits {
            self.controls.insert(key.clone(), (batch, value.clone()));
        }
    }

    // A private editor needs its stored value for the browser to verify
    // the binding. Keep only direct copies already in the checked window.
    fn editor_rows(
        &self,
        plan: &ExecutablePlan,
        root: &image::Root,
        viewer: &columns::Viewer,
        policy: &BrowserPolicy,
        labels: &LabelStore,
        image: &views::Image,
    ) -> HostResult<Vec<ConfirmedRow>> {
        if self.projected_editors.is_empty() || policy.inputs.is_empty() {
            return Ok(vec![]);
        }
        let relations = self
            .projected_editors
            .values()
            .map(|editor| editor.field.relation)
            .collect::<BTreeSet<_>>();
        let mut rows = world::rows(root, plan, viewer.reader.clone(), relations.iter().copied())?;
        let defaults = viewer.user_defaults(plan, policy, labels, |r| {
            !relations.contains(&r) || rows.iter().any(|row| row.relation == r)
        })?;
        rows.extend(defaults);
        if let Some(directory) = &viewer.reader.selection.directory {
            directory.bind(plan, policy, &mut rows)?;
        }
        rows.retain_mut(|entry| {
            // The checked hole identifies the shared editor. Its content
            // is released only through the versioned stream.
            self.mask_editor(plan, &policy.inputs, entry);
            let row = &mut entry.row;
            // A sibling write must not change the browser's editor version.
            row.version = 0;
            row.fields.retain(|id, value| {
                self.projected_editors.values().any(|editor| {
                    editor.field.relation == entry.relation
                        && editor.field.field.0 == *id
                        && editor.shown(image, value)
                })
            });
            row.field_labels.retain(|id, _| row.fields.contains_key(id));
            !row.fields.is_empty()
        });
        Ok(rows)
    }

    /// A checked list can supply its storage keys only when the viewer can
    /// read the entire occurrence and the list released every stored value.
    /// Probe by the displayed IDs to bound work by the size of the window.
    pub fn prediction_rows(
        &self,
        release: Release,
        root: &image::Root,
        viewer: &columns::Viewer,
        labels: &LabelStore,
        image: &views::Image,
    ) -> HostResult<Vec<ConfirmedRow>> {
        let plan = release.plan.executable();
        let mut confirmed = self.editor_rows(plan, root, viewer, release.policy, labels, image)?;
        if self.prediction.is_empty() {
            return Ok(confirmed);
        }
        let (session, display) = checked(release.policy.session(
            release.session,
            0,
            labels.dictionary(),
        ))?;
        // Few pages have a row that a view shows in full, so this waits for one.
        let mut admission = None;
        let mut rows = BTreeMap::new();
        for &relation in self.prediction.difference(self.holds.complete()) {
            let Some(source) = root.relation(key(plan, relation)) else {
                continue;
            };
            for shown in image.values().flat_map(|output| &output.rows) {
                let Some(row) = source
                    .slot(shown.id.as_bytes())
                    .and_then(|slot| source.unindexed_row(slot))
                else {
                    continue;
                };
                if row.partition == 0
                    && viewer.reader.visible(plan, relation, &row)
                    && !row.fields.is_empty()
                    && row
                        .fields
                        .values()
                        .all(|v| shown.fields.values().any(|f| f.value.as_ref() == Some(v)))
                {
                    let entry = confirmed_row(relation, row);
                    let admission = match &mut admission {
                        Some(admission) => admission,
                        None => {
                            let clearances = [session.clearance(), &display];
                            let class = |id| portable_class(labels, id).ok();
                            admission.insert(checked(release.admission(clearances, class))?)
                        }
                    };
                    if admission.admits(&entry) {
                        rows.insert(entry.row.id, entry);
                    }
                }
            }
        }
        confirmed.extend(rows.into_values());
        Ok(confirmed)
    }

    pub fn empty_views(&self) -> views::Image {
        self.slots
            .iter()
            .map(|&slot| (slot, views::Output::default()))
            .collect()
    }

    pub fn new(
        assets: &PlanAssets,
        plan: &ExecutablePlan,
        subscription: BrowserSubscription,
        policy: &BrowserPolicy,
        directory: bool,
        abilities: Abilities,
    ) -> HostResult<Self> {
        let opens_parts = abilities.parts;
        let view = plan.views.get(&subscription.view).ok_or("Unknown view")?;
        // Every bound singleton is needed to resolve the browser's input table.
        let mut relations: BTreeSet<_> = policy.inputs.values().map(|f| f.relation).collect();
        let mut slots = BTreeSet::from([(subscription.view, 0)]);
        let mut mounted = BTreeSet::from([subscription.view]);
        let mut member_interfaces = BTreeSet::new();
        let mut projected_editors = BTreeMap::new();
        let mut display_views = BTreeSet::new();
        let mut session_editors = BTreeMap::<ViewId, BTreeMap<FieldId, FieldUse>>::new();
        let mut text_properties = BTreeMap::<ViewId, BTreeMap<FieldId, SinkClass>>::new();
        let verified = assets
            .root(subscription.plan)
            .ok_or("Unknown instance")?
            .installed
            .verified();
        let mut children_plans = BTreeSet::new();
        // The places in the page's own templates that draw a part.
        let mut places = BTreeSet::new();
        let made = lookups::made(plan);
        // The patterns that a value in a row chooses.
        let mut chosen = BTreeSet::new();
        let mut captures = BTreeSet::new();
        let mut templates = view.template.into_iter().collect::<Vec<_>>();
        let mut visited = BTreeSet::new();
        while let Some(id) = templates.pop() {
            if !visited.insert(id) {
                continue;
            }
            let template = &plan.templates[&id];

            // The server checks a text property against the display. A view
            // can replace it locally only with fully admitted inputs.
            for (&hole_id, hole) in &template.holes {
                if matches!(
                    hole.sink,
                    SinkClass::InsideLink | SinkClass::OutsideLink | SinkClass::Title
                ) {
                    display_views.insert(template.view);
                }
                if let Some(input) = plan.shared_editor(id, hole_id)
                    && let Some(field) = policy.inputs.get(&input)
                {
                    projected_editors
                        .entry(input)
                        .or_insert_with(|| ProjectedEditor {
                            field: field.clone(),
                            copies: Default::default(),
                        })
                        .copies
                        .insert((template.view, hole.field));
                }
                if let Some(editor) = verified.text_editor(id, hole_id) {
                    if let Some(field) = policy.inputs.get(&editor.input)
                        && field.field == editor.field
                    {
                        match plan.relations[&field.relation].scope {
                            Scope::PerUser => {
                                projected_editors
                                    .entry(editor.input)
                                    .or_insert_with(|| ProjectedEditor {
                                        field: field.clone(),
                                        copies: BTreeSet::new(),
                                    })
                                    .copies
                                    .insert((template.view, hole.field));
                            }
                            Scope::PerSession => {
                                session_editors
                                    .entry(template.view)
                                    .or_default()
                                    .insert(hole.field, field.clone());
                            }
                            Scope::PerSpace => {}
                        }
                    }
                    continue;
                }
                if let SinkClass::ComponentProperty { property } = &hole.sink
                    && property.index_key() == b"value"
                {
                    let mut ty = hole.ty;
                    while let TypeDef::Optional { value } = plan.types[ty.0 as usize] {
                        ty = value;
                    }
                    if matches!(plan.types[ty.0 as usize], TypeDef::String) {
                        text_properties
                            .entry(template.view)
                            .or_default()
                            .insert(hole.field, hole.sink.clone());
                    }
                }
            }
            let mut nodes = vec![&template.root];
            while let Some(node) = nodes.pop() {
                match node {
                    TemplateNode::Fragment { children } => nodes.extend(children),
                    TemplateNode::List {
                        view, item, window, ..
                    } => {
                        slots.insert((*view, checked(views::window_id(plan, window))?));
                        mounted.insert(*view);
                        templates.push(*item);
                    }
                    TemplateNode::Region { arms, default, .. } => {
                        templates.extend(arms.values());
                        templates.extend(default);
                    }
                    TemplateNode::Element { children, .. }
                    | TemplateNode::Component { children, .. } => nodes.extend(children),
                    TemplateNode::Application { sub_plan, bindings } => {
                        let sub = &plan.sub_plans[sub_plan];
                        places.insert(*sub_plan);
                        if plan.interface.ref_sites.contains_key(sub_plan) {
                            children_plans.extend(choices(plan, &made));
                        } else {
                            children_plans.insert(match sub.target {
                                SubPlanTarget::Plan { hash } => hash,
                                SubPlanTarget::Reference { interface } => {
                                    let hash = assets
                                        .provider(interface)
                                        .ok_or("Unresolved application")?;
                                    chosen.insert(hash);
                                    hash
                                }
                            });
                        }
                        for binding in sub.bindings.values().chain(bindings.values()) {
                            if let Binding::Collection { relation } = binding {
                                captures.insert(*relation);
                            }
                            if let Binding::Output { view, .. } = binding
                                && plan.views.contains_key(view)
                            {
                                mounted.insert(*view);
                            }
                        }
                    }
                    TemplateNode::MemberView { interface, .. } => {
                        // A reference that the person may not read leaves its
                        // own place empty.
                        display_views.insert(template.view);
                        // The page needs nothing of an instance that it opens
                        // itself.
                        if !opens_parts {
                            member_interfaces.insert(*interface);
                        }
                    }
                    TemplateNode::Guest { .. }
                    | TemplateNode::Text { .. }
                    | TemplateNode::Hole { .. } => {}
                }
            }
        }
        // A child has its own view and template IDs. Resolve its imports
        // without adding its slots to the parent's view namespace. The patterns
        // of which only a handler makes instances come last, because the page
        // does not compose them.
        let mut drawn = BTreeSet::new();
        for with_made in [false, true] {
            let mut pending = children_plans.iter().copied().collect::<Vec<_>>();
            while let Some(hash) = pending.pop() {
                let child = assets
                    .entries
                    .get(&hash)
                    .ok_or("Missing child plan")?
                    .installed
                    .verified()
                    .executable();
                let made = lookups::made(child);
                for (id, sub) in &child.sub_plans {
                    if !with_made && made.contains(id) {
                        continue;
                    }
                    let dependency = match sub.target {
                        SubPlanTarget::Plan { hash } => Some(hash),
                        SubPlanTarget::Reference { interface } => {
                            let provider = assets.provider(interface);
                            if !with_made {
                                chosen.extend(provider);
                            }
                            provider
                        }
                    };
                    if let Some(dependency) = dependency
                        && children_plans.insert(dependency)
                    {
                        pending.push(dependency);
                    }
                }
            }
            if !with_made {
                drawn = children_plans.clone();
            }
        }
        // The evaluator owns collection windows. A handler's effect set
        // describes potential work, never a license to send a collection.
        // Support rows follow references in stored singletons. A selection
        // kept by the tab adds no stored row to that search.
        let mut targets = relations
            .iter()
            .copied()
            .filter(|id| plan.relations[id].scope != Scope::PerSession)
            .collect::<BTreeSet<_>>();
        include_targets(plan, &mut targets);
        targets.retain(|r| !relations.contains(r));
        let mut remote: BTreeSet<_> = mounted
            .iter()
            .copied()
            .filter(|id| {
                let view = &plan.views[id];
                view.inputs.iter().any(|i| match i {
                    ViewInput::Relation { relation }
                    | ViewInput::BindingRelation { relation, .. }
                    | ViewInput::NextExpiry { relation } => !relations.contains(relation),
                    ViewInput::ThroughField { field, target } => {
                        !relations.contains(&field.relation) || !relations.contains(target)
                    }
                    ViewInput::Binding { input } => {
                        plan.inputs[input].wish.is_some() && !policy.inputs.contains_key(input)
                    }
                    ViewInput::View { .. } | ViewInput::Members { .. } => true,
                    _ => false,
                }) || plan.queries[&view.query].nodes.iter().any(|n| {
                    matches!(
                        n.operator,
                        Operator::PerRow { .. }
                            | Operator::PerRowRef { .. }
                            | Operator::Members { .. }
                            | Operator::Input { .. }
                            | Operator::TextSearch { .. }
                            | Operator::IndexedSearch { .. }
                            | Operator::RecomputedSearch { .. }
                    )
                })
            })
            .collect();
        // Keep the checked text for a page that loses an input hold.
        remote.extend(text_properties.keys());
        // A guest asks for a file by its place in a finished view.
        let templates = plan.templates.values();
        let files = templates.filter(|template| template.root.gives_files());
        let files = files.map(|template| template.view);
        remote.extend(files.filter(|view| mounted.contains(view)));
        let calls: BTreeMap<_, _> = (mounted.iter())
            .map(|&id| (id, calls::read_by(plan, id)))
            .filter(|(_, states)| !states.is_empty())
            .collect();
        let on_server = calls
            .iter()
            .filter(|(id, states)| calls::on_server(plan, **id, states));
        remote.extend(on_server.map(|(id, _)| *id));
        // A member's plan is selected by the released occurrence. Check
        // potential providers here without authorizing them as mounted.
        let providers = if member_interfaces.is_empty() {
            BTreeSet::new()
        } else {
            assets.part_hashes(assets.installed_plans().filter_map(|(&hash, asset)| {
                let plan = asset.installed.verified();
                member_interfaces
                    .iter()
                    .any(|id| plan.interface.provides.contains_key(id))
                    .then_some(hash)
            }))?
        };
        // Only the server has the values and the plans of the instances that
        // references name, and can resolve a wish that the page leaves to a part.
        let parts = || drawn.iter().chain(&providers);
        let keeps_field = |hash: &PlanHash| {
            let asset = &assets.entries[hash];
            asset.parts.keep_field
                || chosen.contains(hash)
                    && lookups::keeps_field(&asset.installed.verified(), |_| false)
        };
        let looks_up = |hash: &PlanHash| {
            let asset = &assets.entries[hash];
            !asset.parts.lookups.is_empty()
                || chosen.contains(hash)
                    && lookups::open(&asset.installed.verified(), |_| false)
                        .next()
                        .is_some()
        };
        let page = assets.entries.get(&subscription.plan).map(|a| &a.parts);
        let looks_up_in_parts =
            page.is_some_and(|page| !page.lookups.is_empty()) || parts().any(looks_up);
        let part = |hash: &PlanHash| assets.entries[hash].installed.verified().executable();
        let placed = drawn_parts(assets, &verified, places)?;
        // The browser draws the items of a `Members` input, and it does not do that
        // on a page whose children the server draws. A page that opens its instances
        // itself opens these items too.
        let shows_items = !opens_parts
            && (shows_items(plan) || placed.keys().any(|(hash, _)| shows_items(part(hash))));
        let keeps_field = page.is_some_and(|page| page.keep_field) || parts().any(keeps_field);
        let shows = |plan: &ExecutablePlan| {
            let mut templates = plan.templates.values();
            if opens_parts {
                templates.any(|t| client::projected::member_holes(t).next().is_some())
            } else {
                shows_members(plan)
            }
        };
        let shows_members =
            shows(plan) || parts().any(|hash| shows(&assets.entries[hash].installed.verified()));
        let shows_in_parts = placed
            .iter()
            .any(|((hash, _), views)| part(hash).shows_member_exports(views.iter().copied()));
        let reads_in_parts = shows_in_parts && !shows_items && !keeps_field;
        let project_children = !member_interfaces.is_empty() && checked_destinations(plan)
            || (looks_up_in_parts || shows_members || reads_in_parts) && !keeps_field
            || parts().any(|hash| {
                let child = assets.entries[hash].installed.verified();
                needs_mounted_window(assets, plan, &child)
                    || !child.interface.opened_handlers.is_empty()
            })
            || passes_storage(
                assets,
                std::iter::once(plan).chain(
                    drawn
                        .iter()
                        .map(|hash| assets.entries[hash].installed.verified().executable()),
                ),
            );
        let shows_in_page = plan.shows_member_exports(mounted.iter().copied());
        // The browser draws a page whose instances the server cannot draw because
        // a part keeps a field. The values of other instances are missing there.
        // A page that opens its instances itself needs no drawing for them.
        let reads_exports =
            shows_in_page && !shows_items && (opens_parts || !shows_members || project_children);
        let reads_members = reads_exports || reads_in_parts;
        let shows_exports =
            shows_in_page || shows_in_parts || shows_declared_instance(plan, &mounted, policy);
        let opens_parts = opens_parts && shows_members;
        let projected_only = finished(
            plan,
            policy,
            opens_parts || project_children,
            reads_members,
            directory,
        )
        .next()
        .is_some();
        if projected_only {
            // A local singleton can contain the source of a withheld URL.
            // Deliver only the checked outputs for every view of this plan.
            remote.extend(&mounted);
            targets.clear();
        } else {
            projected_editors.clear();
        }
        let join_responses = mounted.iter().any(|&id| window::needs_responses(plan, id));
        if join_responses
            || plan
                .shared_editors()
                .any(|(template, ..)| mounted.contains(&plan.templates[&template].view))
        {
            // The server joins responses for the viewer and delivers editor
            // columns as version steps. Every mounted reader uses that image.
            remote.extend(&mounted);
        }
        // The browser gets the states for the views that it computes.
        let held: BTreeSet<_> = (calls.iter())
            .filter(|(id, _)| !remote.contains(id))
            .flat_map(|(_, states)| states)
            .collect();
        if !held.is_empty() {
            targets.extend(held.iter().copied());
            include_targets(plan, &mut targets);
            relations.extend(held);
            targets.retain(|r| !relations.contains(r));
        }
        let wishes = dependencies(
            plan,
            mounted
                .iter()
                .flat_map(|v| plan.views[v].inputs.iter().cloned()),
        )
        .into_iter()
        .filter_map(|it| match it {
            ViewInput::Binding { input }
            | ViewInput::BindingRelation { input, .. }
            | ViewInput::MirrorPosition { input }
                if plan.inputs[&input].wish.is_some() =>
            {
                Some(input)
            }
            _ => None,
        })
        .collect();
        slots.retain(|(id, _)| remote.contains(id));
        let read = remote
            .iter()
            .flat_map(|id| plan.views[id].inputs.iter().cloned());
        let values = dependencies(plan, read.clone())
            .into_iter()
            .filter_map(|input| match input {
                ViewInput::Binding { input } => policy.inputs.get(&input).cloned(),
                _ => None,
            });
        let optional_values = values
            .map(|field| {
                let ty = &plan.relations[&field.relation].fields[&field.field].ty;
                let targets = client::optional_field_targets(plan, ty).collect();
                (field, targets)
            })
            .filter(|(_, targets): &(_, BTreeSet<_>)| !targets.is_empty())
            .collect();
        let optional_targets = collections(plan, read)
            .into_iter()
            .map(|relation| (relation, client::optional_targets(plan, relation)))
            .filter(|(_, targets)| !targets.is_empty())
            .collect();
        let tab_targets = relations
            .iter()
            .filter(|id| !projected_only && plan.relations[id].scope == Scope::PerSession)
            .flat_map(|&id| client::optional_targets(plan, id))
            .collect();
        let mut demand = Self {
            holds: Default::default(),
            known: Default::default(),
            join_responses,
            missing_requests: vec![],
            wishes,
            children: children_plans,
            project_children,
            opens_parts,
            captures,
            applied: BTreeMap::new(),
            members_changed: false,
            member_interfaces,
            slots,
            mounted,
            deferred: BTreeMap::new(),
            optional: BTreeSet::new(),
            targets,
            tab_targets,
            optional_targets,
            optional_values,
            projected_editors,
            display_views,
            session_inputs: policy
                .inputs
                .values()
                .filter(|field| plan.relations[&field.relation].scope == Scope::PerSession)
                .map(|field| {
                    *client::session_key(policy.instance, field.relation, policy.partition)
                        .id
                        .as_bytes()
                })
                .collect(),
            session_editors,
            text_properties,
            remote,
            calls,
            projected_only,
            prediction: if projected_only
                && !directory
                && plan.relations.values().any(|r| !r.indexes.is_empty())
            {
                crate::directory::application::prediction_windows(plan, subscription.view)
            } else {
                BTreeSet::new()
            },
            withdrawn: None,
            controls: Default::default(),
            chosen: Default::default(),
            carried: Default::default(),
            rights: None,
            reference_expiry: Default::default(),
            missing: vec![],
            loaded: 0,
            waiting: Default::default(),
            position: policy.position,
            policies: policy.bindings.clone(),
            viewer_role: policy.viewer_role,
            role_revision: 0,
            links: Default::default(),
            bindings: Default::default(),
            targets_read: Default::default(),
            shows_exports,
            reads_members,
            expiry: Default::default(),
            leaves: Default::default(),
            read: None,
            cache: commonfabric_core_exec::demand::Views::new(0, 0),
            subscription,
            request_id: 0,
            parameters: Vec::new(),
            relations: if projected_only {
                Default::default()
            } else {
                relations
            },
        };
        demand.holds = holds::Holds::new(&verified, policy, &demand, abilities);
        Ok(demand)
    }
}

/// Whether a page shows a field of an instance that one of its inputs declares.
/// Such a field is an input of the page too, and it has no stored column.
fn shows_declared_instance(
    plan: &ExecutablePlan,
    mounted: &BTreeSet<ViewId>,
    policy: &BrowserPolicy,
) -> bool {
    provider::declares_instances(plan)
        && dependencies(plan, mounted.iter().map(|&view| ViewInput::View { view }))
            .iter()
            .any(|dependency| match dependency {
                ViewInput::Binding { input } | ViewInput::BindingRelation { input, .. } => {
                    plan.inputs[input].wish.is_none() && !policy.inputs.contains_key(input)
                }
                _ => false,
            })
}

/// The parts that a page draws at `places` and the parts that those draw. Each has
/// the view that is drawn of it and all the views that this one can show.
fn drawn_parts(
    assets: &PlanAssets,
    page: &commonfabric_core_exec::VerifiedPlan,
    places: BTreeSet<SubPlanUseId>,
) -> HostResult<BTreeMap<(PlanHash, ViewId), BTreeSet<ViewId>>> {
    let mut drawn = BTreeMap::new();
    let mut pending = Vec::new();
    for place in places {
        pending.extend(drawn_at(assets, page, place)?);
    }
    while let Some((hash, root)) = pending.pop() {
        if drawn.contains_key(&(hash, root)) {
            continue;
        }
        let part = assets.entries[&hash].installed.verified();
        let plan = part.executable();
        let views = cursor::mounted(plan, root, false).map(|(mut views, _)| {
            views.insert(root);
            views
        });
        let views = views.unwrap_or_else(|| plan.views.keys().copied().collect());
        for node in sites(plan, &views) {
            if let TemplateNode::Application { sub_plan, .. } = node {
                pending.extend(drawn_at(assets, &part, *sub_plan)?);
            }
        }
        drawn.insert((hash, root), views);
    }
    Ok(drawn)
}

/// The patterns that a page can draw at one place, each with its view there.
fn drawn_at(
    assets: &PlanAssets,
    plan: &commonfabric_core_exec::VerifiedPlan,
    place: SubPlanUseId,
) -> HostResult<Vec<(PlanHash, ViewId)>> {
    let mut drawn = Vec::new();
    // A value in a row chooses among the patterns of such a place. One of which
    // only a handler makes instances is not among them.
    let chosen = plan.interface.ref_sites.contains_key(&place);
    let made = lookups::made(plan);
    for (&id, sub) in &plan.sub_plans {
        let hash = match sub.target {
            _ if !chosen && id != place || made.contains(&id) => None,
            SubPlanTarget::Plan { hash } => Some(hash),
            SubPlanTarget::Reference { interface } => assets.provider(interface),
        };
        let Some(hash) = hash else {
            continue;
        };
        let part = assets.entries.get(&hash).ok_or("Missing child plan")?;
        let part = part.installed.verified();
        drawn.extend(mounts::drawn_view(plan, place, &part).map(|view| (hash, view)));
    }
    Ok(drawn)
}

/// The places in the templates of `views` that apply a part or draw an instance.
fn sites<'a>(
    plan: &'a ExecutablePlan,
    views: &'a BTreeSet<ViewId>,
) -> impl Iterator<Item = &'a TemplateNode> {
    let templates = plan.templates.values();
    templates
        .filter(|template| views.contains(&template.view))
        .flat_map(|template| client::projected::sites(&template.root))
}

// Row references can be nested in a compound value. Their targets must arrive
// in the same checked image even when the query never follows the reference.
pub(crate) fn include_targets(plan: &ExecutablePlan, relations: &mut BTreeSet<RelationId>) {
    let fields = |id: &RelationId| plan.relations[id].fields.values().map(|f| f.ty.ty);
    let work = relations.iter().flat_map(fields).collect::<Vec<_>>();
    if include_type_targets(plan, work, relations).is_none() {
        relations.extend(plan.relations.keys().copied());
    }
}

/// Adds the relations whose rows a value of one of `work`'s types can
/// reference, and the relations those rows can reference in turn.
pub(crate) fn include_type_targets(
    plan: &ExecutablePlan,
    work: Vec<TypeId>,
    relations: &mut BTreeSet<RelationId>,
) -> Option<()> {
    type_targets(plan, work, Some(relations)).map(|_| ())
}

/// Whether a stored field can supply a provider handle, including a handle
/// nested inside a compound value. Row references name separate relations.
pub(super) fn carries_instances(plan: &ExecutablePlan, relation: &RelationDef) -> Option<bool> {
    type_targets(
        plan,
        relation.fields.values().map(|f| f.ty.ty).collect(),
        None,
    )
}

fn type_targets(
    plan: &ExecutablePlan,
    mut work: Vec<TypeId>,
    mut relations: Option<&mut BTreeSet<RelationId>>,
) -> Option<bool> {
    let fields = |id: &RelationId| plan.relations[id].fields.values().map(|f| f.ty.ty);
    let mut instances = false;
    let mut seen = BTreeSet::new();
    while let Some(ty) = work.pop() {
        if !seen.insert(ty) {
            continue;
        }
        match plan.types.get(ty.0 as usize)? {
            TypeDef::Optional { value }
            | TypeDef::Available { value }
            | TypeDef::Set { element: value }
            | TypeDef::Array { element: value } => work.push(*value),
            TypeDef::Map { key, value } => work.extend([*key, *value]),
            TypeDef::Row { fields } => work.extend(fields.values().map(|f| f.ty)),
            TypeDef::Union { cases } => work.extend(cases.values()),
            TypeDef::Record { fields } => work.extend(fields.values().map(|f| f.ty)),
            TypeDef::Reference {
                kind:
                    RefKind::RowRef { row_type }
                    | RefKind::Writable { row_type, .. }
                    | RefKind::FieldRef { row_type, .. },
            } => {
                let Some(relations) = relations.as_deref_mut() else {
                    continue;
                };
                let mut found = false;
                for (&id, relation) in &plan.relations {
                    if relation.row_type == *row_type {
                        found = true;
                        if relations.insert(id) {
                            work.extend(fields(&id));
                        }
                    }
                }
                if !found {
                    return None;
                }
            }
            TypeDef::Reference {
                kind:
                    RefKind::Collection { .. }
                    | RefKind::Output { .. }
                    | RefKind::Query { .. }
                    | RefKind::Members { .. }
                    | RefKind::PerRowRef { .. }
                    | RefKind::PatternRef { .. }
                    | RefKind::Verb { .. },
            } => {}
            TypeDef::Reference {
                kind: RefKind::Instance { .. },
            } => instances = true,
            TypeDef::Signature { .. } => return None,
            TypeDef::Unit
            | TypeDef::Null
            | TypeDef::Bool
            | TypeDef::Number
            | TypeDef::Int
            | TypeDef::Decimal { .. }
            | TypeDef::String
            | TypeDef::Bytes
            | TypeDef::Principal
            | TypeDef::Time
            | TypeDef::Date
            | TypeDef::Opaque
            | TypeDef::Enum { .. }
            | TypeDef::UnavailableReason
            | TypeDef::Vector { .. }
            | TypeDef::Blob => {}
        }
    }
    Some(instances)
}

/// Maximum number of relation and row lookups in one support walk.
pub(super) const SUPPORT_LOOKUPS: usize = 1024;

impl Demand {
    /// Follow only references reachable from the local handler image.
    /// Merely declaring a reference does not subscribe to every target.
    /// The page has every row of a complete input already.
    pub fn support(
        &mut self,
        root: &image::Root,
        plan: &ExecutablePlan,
        reader: Reader,
        knows: impl Fn(&image::Row) -> bool,
        rows: &[ConfirmedRow],
    ) -> HostResult<Vec<ConfirmedRow>> {
        self.reference_expiry = ProviderExpiry::default();
        let targets = self.targets.difference(self.holds.complete());
        let targets: Vec<_> = targets.copied().collect();
        if targets.is_empty() {
            return Ok(vec![]);
        }
        let mut pending = BTreeSet::new();
        for row in rows {
            for value in row.row.fields.values() {
                collect(value, &mut pending)
            }
        }
        let mut seen = rows.iter().map(|row| row.row.id).collect::<BTreeSet<_>>();
        let mut result = Vec::new();
        let mut remaining = SUPPORT_LOOKUPS;
        while let Some(id) = pending.pop_first() {
            if !seen.insert(id) {
                continue;
            }
            for &relation in &targets {
                remaining = remaining
                    .checked_sub(1)
                    .ok_or("Support lookup limit exceeded")?;
                let source = root
                    .relation(key(plan, relation))
                    .ok_or("Missing support relation")?;
                if let Some(row) = source.slot(&id).and_then(|slot| source.row(slot))
                    && reader.visible(plan, relation, &row)
                    && knows(&row)
                {
                    for value in row.fields.values() {
                        collect(value, &mut pending)
                    }
                    self.reference_expiry.include(ProviderExpiry(row.expiry));
                    result.push(confirmed_row(relation, row));
                    break;
                }
            }
        }
        Ok(result)
    }

    /// Gives `policy` every removed row that a value of the page refers to.
    pub fn add_removed(&self, policy: &mut BrowserPolicy) {
        policy.removed.clone_from(&self.missing);
        policy.removed.extend(self.holds.removed());
        policy.removed.sort_unstable();
        policy.removed.dedup();
    }

    /// The rows that optional references in the values of the tab name.
    pub fn chosen(&self, plan: &ExecutablePlan) -> BTreeSet<[u8; 32]> {
        let controls = self.controls.iter();
        let optional = controls.filter(|(field, _)| can_be_absent(plan, field));
        let named = optional.flat_map(|(_, (_, value))| value.references.keys());
        let carried = self.carried.values().flatten();
        named.chain(carried).copied().collect()
    }

    /// Whether this reader finds the row `id` through a reference.
    fn finds(
        &mut self,
        root: &image::Root,
        plan: &ExecutablePlan,
        reader: &Reader,
        knows: &impl Fn(&image::Row) -> bool,
        id: &[u8; 32],
    ) -> HostResult<bool> {
        for &relation in self
            .targets
            .iter()
            .chain(&self.tab_targets)
            .chain(&self.relations)
        {
            // The tab supplies its own lists. They have no committed table.
            if plan.relations[&relation].scope == Scope::PerSession {
                continue;
            }
            let source = root
                .relation(key(plan, relation))
                .ok_or("Missing support relation")?;
            let row = source.slot(id).and_then(|slot| source.row_header(slot));
            if let Some(row) = row
                && reader.visible(plan, relation, &row)
                && knows(&row)
            {
                self.reference_expiry.include(ProviderExpiry(row.expiry));
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Finds the rows that optional references in `rows` and in the values of the
    /// tab name and that this reader does not find. Only the browser evaluates
    /// some views, and it lacks a row for other reasons too.
    ///
    /// A tab can name any row. So a row that the reader may not know of is among
    /// them, like one that is not there (DATA-15). `knows` decides that from the
    /// label class of a row's existence.
    pub fn removed<'a>(
        &mut self,
        root: &image::Root,
        plan: &ExecutablePlan,
        reader: &Reader,
        knows: impl Fn(&image::Row) -> bool,
        rows: impl IntoIterator<Item = &'a ConfirmedRow>,
    ) -> HostResult<Vec<Id>> {
        if self.targets.is_empty() && self.tab_targets.is_empty() {
            return Ok(vec![]);
        }
        self.chosen = self.chosen(plan);
        let mut named = self.chosen.clone();
        optional_references(plan, rows, &mut named);
        let mut removed = vec![];
        for id in named {
            if !self.finds(root, plan, reader, &knows, &id)? {
                removed.push(Id::from_bytes(id));
            }
        }
        Ok(removed)
    }
}

/// Adds the rows that optional references in `rows` name.
pub(super) fn optional_references<'a>(
    plan: &ExecutablePlan,
    rows: impl IntoIterator<Item = &'a ConfirmedRow>,
    named: &mut BTreeSet<[u8; 32]>,
) {
    for row in rows {
        for (&field, value) in &row.row.fields {
            let (relation, field) = (row.relation, FieldId(field));
            if can_be_absent(plan, &FieldUse { relation, field }) {
                collect(value, named);
            }
        }
    }
}

/// What decides, beside the row itself, whether a reader may know of a row. The
/// time is not part of it, because no reader gets a row whose label has a deadline
/// at present. If such rows become readable, the first deadline belongs in here.
#[derive(PartialEq)]
pub struct Rights {
    /// With the time 0 and no removed rows.
    pub policy: BrowserPolicy,
    pub grants: (usize, usize),
    pub roles: u64,
}

/// The rows that optional references in the values of a tab name, for each
/// field that has a value here. A field of a list has a value in each row.
pub(crate) fn named_rows<'a>(
    plan: &ExecutablePlan,
    values: impl IntoIterator<Item = (FieldUse, &'a Datum)>,
) -> BTreeMap<FieldUse, BTreeSet<[u8; 32]>> {
    fn collect(value: &Datum, ids: &mut BTreeSet<[u8; 32]>) {
        if let Value::Reference(Reference::Row(row) | Reference::Field { row, .. }) = &*value.value
        {
            ids.insert(*row.id.as_bytes());
        }
        value.children().for_each(|child| collect(child, ids));
    }
    let mut named = BTreeMap::new();
    for (field, value) in values {
        if can_be_absent(plan, &field) {
            collect(value, named.entry(field).or_default());
        }
    }
    named
}

/// As `named_rows`, for the values that an event states. A list without rows
/// names none, so that `carry` replaces what an earlier event named there.
pub(crate) fn stated_rows(
    plan: &ExecutablePlan,
    values: &client::TabValues,
) -> BTreeMap<FieldUse, BTreeSet<[u8; 32]>> {
    let mut named = named_rows(plan, values.iter());
    for (&relation, rows) in &values.lists {
        // A nonempty list states only the fields the handler read.
        if !rows.is_empty() {
            continue;
        }
        for &field in plan.relations[&relation].fields.keys() {
            let field = FieldUse { relation, field };
            if can_be_absent(plan, &field) {
                named.entry(field).or_default();
            }
        }
    }
    named
}

/// Whether an optional reference to a row can be in the field.
fn can_be_absent(plan: &ExecutablePlan, field: &FieldUse) -> bool {
    // A row can carry fields declared by another version of the plan.
    let Some(def) = plan.relations[&field.relation].fields.get(&field.field) else {
        return false;
    };
    client::optional_field_targets(plan, &def.ty)
        .next()
        .is_some()
}

/// Resolves transitive query dependencies from verified input summaries.
pub(crate) fn collections(
    plan: &ExecutablePlan,
    inputs: impl IntoIterator<Item = ViewInput>,
) -> BTreeSet<RelationId> {
    let mut relations = BTreeSet::new();
    for input in dependencies(plan, inputs) {
        match input {
            ViewInput::Relation { relation }
            | ViewInput::BindingRelation { relation, .. }
            | ViewInput::NextExpiry { relation }
            | ViewInput::Members {
                collection: CollectionSource::Relation { relation },
                ..
            } => {
                relations.insert(relation);
            }
            ViewInput::ThroughField { field, target } => relations.extend([field.relation, target]),
            ViewInput::Override { field } => {
                relations.insert(field.relation);
            }
            _ => {}
        }
    }
    relations
}

/// A nested view carries its own wish and clock dependencies. Its consumer
/// must advance on changes to those inputs even without a local batch.
pub(crate) fn dependencies(
    plan: &ExecutablePlan,
    inputs: impl IntoIterator<Item = ViewInput>,
) -> BTreeSet<ViewInput> {
    let mut pending = inputs.into_iter().collect::<Vec<_>>();
    let mut visited = BTreeSet::new();
    while let Some(input) = pending.pop() {
        if !visited.insert(input.clone()) {
            continue;
        }
        match input {
            ViewInput::View { view } => {
                let v = &plan.views[&view];
                pending.extend(
                    v.inputs
                        .iter()
                        .chain(&plan.queries[&v.query].inputs)
                        .cloned(),
                );
            }
            ViewInput::Members {
                collection: CollectionSource::Query { query },
                ..
            } => pending.extend(plan.queries[&query].inputs.iter().cloned()),
            _ => {}
        }
    }
    visited
}

/// The views that a page of `root` evaluates, if one of them reads the rows of
/// an input: the members of a collection, or a list over an array field. The
/// evaluator needs a provider for them.
pub(crate) fn input_views(plan: &ExecutablePlan, root: ViewId) -> Option<BTreeSet<ViewId>> {
    let is_collection = |input: &InputId| {
        matches!(
            plan.types[plan.inputs[input].ty.0 as usize],
            TypeDef::Reference {
                kind: RefKind::Members { .. }
            }
        )
    };
    let is_stored = |input: &InputId| plan.inputs[input].wish.is_none();
    let collections = plan.inputs.keys().any(is_collection);
    let lists = |input: &InputId| is_stored(input) && plan.is_list(plan.inputs[input].ty);
    if !collections && !plan.inputs.keys().any(lists) {
        return None;
    }
    let (mut views, _) = super::cursor::mounted(plan, root, false)?;
    views.insert(root);
    let reads_rows = views.iter().any(|id| {
        let query = &plan.queries[&plan.views[id].query];
        query.nodes.iter().any(|node| {
            matches!(&node.operator, Operator::Input { input, arguments }
                if arguments.is_empty() && is_stored(input))
        })
    });
    let reads_members = || {
        let views = views.iter().map(|&view| ViewInput::View { view });
        dependencies(plan, views).iter().any(|input| match input {
            ViewInput::Binding { input }
            | ViewInput::Members {
                collection: CollectionSource::Binding { input },
                ..
            } => is_collection(input),
            _ => false,
        })
    };
    (reads_rows || collections && reads_members()).then_some(views)
}

/// Adds every row and instance identifier in `value`.
pub(super) fn collect(value: &Stored, ids: &mut BTreeSet<[u8; 32]>) {
    collect_up_to(value, ids, usize::MAX);
}

/// Stops as soon as the pending identifiers exceed the lookup budget.
pub(super) fn collect_up_to(value: &Stored, ids: &mut BTreeSet<[u8; 32]>, limit: usize) -> bool {
    match value {
        Stored::Ref(id) => {
            ids.insert(*id);
            ids.len() <= limit
        }
        Stored::Array(items) => items
            .iter()
            .flatten()
            .all(|item| collect_up_to(item, ids, limit)),
        Stored::Record(fields) => fields.values().all(|item| collect_up_to(item, ids, limit)),
        Stored::Union(_, Some(item)) => collect_up_to(item, ids, limit),
        _ => true,
    }
}
