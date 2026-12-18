//! Projects only the selected application and provider windows. Captured
//! collections stay in the authenticated host world, including their order,
//! membership labels and per-user columns.

use super::*;
use crate::http::{PlanAssets, root_view};
use commonfabric_core_exec::{
    Datum, Reference, Value, VerifiedPlan,
    client::{BrowserSubscription, projected, views},
    eval::{Evaluator, OutputRow},
};
use commonfabric_core_kernel::Clearance;

#[derive(Default)]
pub(super) struct Windows {
    branch: Option<u64>,
    pub origins: BTreeMap<SubPlanUseId, pattern::Origin>,
    assets: BTreeMap<PlanHash, std::sync::Arc<PlanAssets>>,
    pub mounts: Vec<views::Mount>,
    pub reads_membership: bool,
    needs_roster: BTreeMap<PlanHash, bool>,
    pub plans: BTreeMap<PlanHash, Vec<u8>>,
    pub dependencies: std::collections::BTreeSet<[u8; 32]>,
    pub providers: BTreeMap<[u8; 32], PlanHash>,
}

impl Windows {
    pub(super) fn new(installed: &InstancePlan) -> Self {
        Self {
            branch: installed.branch.as_ref().map(|(view, _)| view.branch_id),
            ..Default::default()
        }
    }

    pub(super) fn assets(
        &mut self,
        live: &Live,
        hash: PlanHash,
    ) -> Option<std::sync::Arc<PlanAssets>> {
        if let Some(assets) = self.assets.get(&hash) {
            return Some(assets.clone());
        }
        let assets = live.application.assets(live.core.store(), hash).ok()?;
        for key in assets.entries.keys() {
            self.assets.insert(*key, assets.clone());
        }
        Some(assets)
    }
    #[allow(clippy::too_many_arguments)]
    pub fn collect<'a>(
        &mut self,
        live: &Live,
        peer: &Peer,
        eval: &Evaluator,
        request: &BrowserSubscription,
        display: &Clearance,
        image: &views::Image,
        labels: &mut LabelDictionary,
        parent: u32,
        depth: usize,
        audience: views::LinkAudience,
        with_members: &impl Fn(&LabelDictionary) -> Option<&'a commonfabric_core_exec::cfc::Session>,
    ) -> Option<()> {
        let host = eval.plan();
        if !host
            .templates
            .values()
            .any(|t| !projected::sites(&t.root).is_empty())
        {
            return Some(());
        }
        if depth >= 12 {
            return None;
        }
        let owners = projected::owners(eval, request, display.clone(), image, labels).ok()?;
        let mut audiences = BTreeMap::new();
        for (template, row) in owners {
            let selected = *audiences.entry(template).or_insert_with(|| {
                let path = review_path(host, request.view, template);
                audience.for_mount(
                    host,
                    path.map_or_else(|| image.keys().map(|k| k.0).collect(), |(_, views)| views),
                )
            });
            let def = &host.templates[&template];
            for (slot, node) in projected::sites(&def.root).into_iter().enumerate() {
                let (hash, instance, view, world, assets) = match node {
                    TemplateNode::MemberView {
                        member,
                        interface,
                        view,
                    } => {
                        let value = row.field(def.holes[member].field).ok()?;
                        if *value.value == Value::Undefined {
                            continue;
                        }
                        let id = projected::member(value)?;
                        let mut installed =
                            live.instance_with_asset(peer, *id.as_bytes(), self.branch, |hash| {
                                self.assets.get(&hash)?.installed_plan(hash)
                            })?;
                        let hash = installed.hash;
                        let contract = host.interface.requires.get(interface)?;
                        let query = contract.queries.get(&ExportQueryId(view.0))?;
                        let assets = self.assets(live, hash)?;
                        let asset = assets.installed_plan(hash)?;
                        let provider = asset.installed.verified();
                        if !inputs::accepts(host, contract, &provider)
                            || !query.parameters.is_empty()
                        {
                            return None;
                        }
                        if query.name.current.index_key() != b"[UI]" {
                            return None;
                        }
                        let view = root_view(&provider)?;
                        installed.ui = Some(Ui::load(
                            live.core.store(),
                            &installed.plan,
                            *id.as_bytes(),
                        )?);
                        let mut execution = live.execution();
                        execution.member_asset = Some(asset);
                        let projection = execution.composed(
                            peer,
                            *id.as_bytes(),
                            &installed,
                            true,
                            std::mem::take(labels),
                            depth + 1,
                        )?;
                        self.dependencies.insert(*id.as_bytes());
                        self.dependencies.extend(projection.dependencies);
                        *labels = projection.labels;
                        (hash, id, view, projection.world, assets)
                    }
                    TemplateNode::Application { sub_plan, bindings } => {
                        let site = &host.sub_plans[sub_plan];
                        let mut captures = site.bindings.clone();
                        captures.extend(bindings.clone());
                        let mut configured = BTreeMap::new();
                        let hash = match site.target {
                            SubPlanTarget::Plan { hash } => hash,
                            SubPlanTarget::Reference { interface } => {
                                let commonfabric_core_ir::plan::Binding::Column { field } =
                                    host.interface.ref_sites[sub_plan]
                                else {
                                    return None;
                                };
                                let value = row.field(field).ok()?;
                                let value = match &*value.value {
                                    Value::Some(v) => v,
                                    _ => value,
                                };
                                let Value::Reference(Reference::Pattern { use_id, .. }) =
                                    &*value.value
                                else {
                                    continue;
                                };
                                let origin = self
                                    .origins
                                    .get(use_id)
                                    .map(|o| *o.id.as_bytes())
                                    .unwrap_or(request.instance.as_slice().try_into().ok()?);
                                let Some(source) = live.instance_plan(peer, origin, self.branch)
                                else {
                                    continue;
                                };
                                let Some(program) = compose::Program::load(live, &source) else {
                                    continue;
                                };
                                let d = program.declaration();
                                let Some(SubPlanTarget::Plan { hash }) =
                                    d.plan.sub_plans.get(use_id).map(|s| &s.target)
                                else {
                                    continue;
                                };
                                let assets = self.assets(live, source.hash)?;
                                let Some(asset) = assets.entries.get(hash) else {
                                    continue;
                                };
                                let provider = asset.installed.verified();
                                if !host.accepts_slot(interface, &provider) {
                                    continue;
                                }
                                let mut mapped = BTreeMap::new();
                                for (id, binding) in &captures {
                                    let input = &host.interface.requires[&interface].inputs
                                        [&ExportFieldId(id.0)];
                                    let name =
                                        String::from_utf16(&input.name.current.to_utf16()).ok()?;
                                    let mut ids =
                                        d.lock.exports.active.iter().filter_map(|(path, n)| {
                                            let id = InputId(*n);
                                            (path.starts_with("input:")
                                                && path.ends_with(&format!(".{name}"))
                                                && provider.inputs.contains_key(&id))
                                            .then_some(id)
                                        });
                                    let Some(input) = ids.next() else {
                                        break;
                                    };
                                    if ids.next().is_some() {
                                        break;
                                    }
                                    mapped.insert(input, binding.clone());
                                }
                                if mapped.len() != captures.len() {
                                    continue;
                                }
                                captures = mapped;
                                if let Some(v) = eval.world.configured.get(&(interface, *use_id))
                                    && let Value::Reference(Reference::Pattern { bindings, .. }) =
                                        &*v.value
                                {
                                    configured = bindings.clone();
                                }
                                self.dependencies.insert(origin);
                                *hash
                            }
                        };
                        let assets = self.assets(
                            live,
                            if matches!(site.target, SubPlanTarget::Plan { .. }) {
                                host.hash()
                            } else {
                                hash
                            },
                        )?;
                        let child = assets.entries.get(&hash)?.installed.verified();
                        let Some(world) =
                            application(eval, &child, &row, &captures, &configured, labels)
                        else {
                            if matches!(site.target, SubPlanTarget::Reference { .. }) {
                                continue;
                            }
                            return None;
                        };
                        let view = if host.interface.ref_outputs.contains_key(sub_plan) {
                            let Some((view, _)) = host.slot_output(*sub_plan, &child) else {
                                continue;
                            };
                            view
                        } else {
                            let Some(view) = root_view(&child) else {
                                continue;
                            };
                            view
                        };
                        (
                            hash,
                            Id::from_bytes(request.instance.as_slice().try_into().ok()?),
                            view,
                            world,
                            assets,
                        )
                    }
                    _ => return None,
                };
                let verified = assets.entries.get(&hash)?.installed.verified();
                // Register even a refused child so a grant can make it visible.
                let needs_roster = *self.needs_roster.entry(hash).or_insert_with(|| {
                    let roster = verified.reads_space_members();
                    self.reads_membership |= roster || verified.reads_viewer_role();
                    roster
                });
                let session = if needs_roster {
                    with_members(labels)?
                } else {
                    eval.session
                };
                let bindings = Default::default();
                let authority = Default::default();
                let mut child = Evaluator::new(
                    &verified,
                    &world,
                    session,
                    eval.identity,
                    &bindings,
                    &authority,
                );
                let sub = BrowserSubscription {
                    id: request.id,
                    space: request.space.clone(),
                    instance: instance.as_bytes().to_vec(),
                    plan: hash,
                    view,
                    params: vec![],
                    window: Default::default(),
                };
                let member = matches!(node, TemplateNode::MemberView { .. });
                let dynamic = matches!(node,TemplateNode::Application{sub_plan,..} if host.interface.ref_sites.contains_key(sub_plan));
                let arrays;
                if member {
                    arrays = crate::exec_core::Provider::arrays(&child, &assets, instance, labels)
                        .ok()?;
                    child.query_bindings = Some(&arrays);
                }
                let mut image = match window(&child, &sub, display, labels) {
                    Ok(image) => image,
                    Err(commonfabric_core_exec::Refusal::Refused) if member => continue,
                    Err(_) if dynamic => continue,
                    Err(_) => return None,
                };
                views::release_links(
                    &verified,
                    selected,
                    &mut image,
                    |id| live.link_address(peer, id, &mut self.dependencies),
                    outside_url,
                );
                if member || dynamic {
                    if member {
                        self.providers.insert(*instance.as_bytes(), hash);
                    }
                    for h in assets.delivery_hashes([hash]).ok()? {
                        let asset = &assets.entries[&h];
                        if let std::collections::btree_map::Entry::Vacant(entry) =
                            self.plans.entry(h)
                        {
                            entry.insert(
                                encode_executable(asset.installed.verified().executable()).ok()?,
                            );
                        }
                    }
                }
                if self.mounts.len() >= 65536 {
                    return None;
                }
                self.mounts.push(views::Mount {
                    parent,
                    template,
                    row: row.id,
                    slot: slot as u32,
                    instance,
                    plan: hash,
                    view,
                    changes: views::diff(&Default::default(), &image),
                });
                if verified.views[&view].template.is_none() {
                    continue;
                }
                self.collect(
                    live,
                    peer,
                    &child,
                    &sub,
                    display,
                    &image,
                    labels,
                    self.mounts.len() as u32,
                    depth + 1,
                    selected,
                    with_members,
                )?;
            }
        }
        Some(())
    }
}

fn window(
    eval: &Evaluator,
    sub: &BrowserSubscription,
    display: &Clearance,
    labels: &mut LabelDictionary,
) -> Result<views::Image, commonfabric_core_exec::Refusal> {
    let plan = eval.plan();
    let mut image = views::Image::new();
    let mut counters = Default::default();
    views::walk(plan, sub, |id, nested| {
        let mut out = eval.read_display(id, display, &[], labels, 16_777_216, &mut counters)?;
        let slot = if let Some(w) = nested {
            out = eval.template_window(
                plan.views[&id].query,
                w,
                &[],
                &out,
                labels,
                16_777_216,
                &mut counters,
            )?;
            views::window_id(plan, w)?
        } else {
            0
        };
        let packed = views::pack_window(eval, display, id, &out, labels)?;
        image.insert((id, slot), packed);
        Ok(out.rows)
    })?;
    let check = Evaluator::new(
        plan,
        eval.world,
        eval.session,
        eval.identity,
        eval.bindings,
        eval.writer_authority,
    );
    views::check_window(check, sub, display.clone(), &image, labels)?;
    Ok(image)
}

fn application(
    eval: &Evaluator,
    child: &VerifiedPlan,
    row: &OutputRow,
    captures: &BTreeMap<InputId, commonfabric_core_ir::plan::Binding>,
    configured: &BTreeMap<InputId, Datum>,
    labels: &mut LabelDictionary,
) -> Option<World> {
    use commonfabric_core_ir::plan::Binding as Capture;
    let mut relations = std::collections::BTreeSet::new();
    let mut values = configured.clone();
    for (&id, binding) in captures {
        let value = match *binding {
            Capture::Column { field } => row.field(field).ok()?.clone(),
            Capture::Input { input } => {
                let value = eval.input(input, labels).ok()?;
                if let Value::Reference(Reference::Field { row, field, .. }) = &*value.value
                    && !matches!(
                        child.types[child.inputs.get(&id)?.ty.0 as usize],
                        TypeDef::Reference { .. }
                    )
                {
                    let mut datum = eval.world.rows.get(row)?.fields.get(field)?.clone();
                    datum.label = labels.join_ids(&datum.label, &value.label).ok()?;
                    datum
                } else {
                    value
                }
            }
            Capture::Constant { constant } => eval.constant(constant, labels).ok()?,
            Capture::Compute { function } => {
                eval.computed_capture(function, Some(row), labels, 16_777_216)
                    .ok()?
                    .0
            }
            Capture::Collection { relation } => {
                relations.insert(relation);
                continue;
            }
            Capture::Verb { handler, .. } => {
                // The browser resolves the endpoint from the verified site.
                // A query can forward the handle but never choose its state.
                let endpoint = projected::endpoint(row.id, handler, id);
                Datum::new(
                    Value::Reference(Reference::Handle(endpoint)),
                    row.record.label.clone(),
                )
            }
            _ => return None,
        };
        if values.insert(id, value).is_some() {
            return None;
        }
    }
    let mut parameters = BTreeMap::new();
    for (id, value) in values {
        if let Value::Reference(Reference::Row(key)) = &*value.value {
            relations.insert(key.relation);
        }
        for (&q, query) in &child.queries {
            for param in &query.parameters {
                if matches!(param.source,ParameterSource::Input{input} if input==id) {
                    parameters.insert((q, param.id), value.clone());
                }
            }
        }
    }
    relations.retain(|id| child.relations.contains_key(id));
    let mut world = captured_world(eval.world, &relations);
    world.query_parameters = parameters;
    Some(world)
}

/// A mounted child inherits the authenticated context. Copy row values and
/// occurrence labels only for relations selected by its bindings.
fn captured_world(parent: &World, relations: &std::collections::BTreeSet<RelationId>) -> World {
    let mut world = World {
        issue_instance: parent.issue_instance,
        issues: None,
        presence: Default::default(),
        instance_members: parent.instance_members.clone(),
        instance_roles: parent.instance_roles.clone(),
        references: parent.references.clone(),
        deferred: parent.deferred.clone(),
        configured: parent.configured.clone(),
        listing_omissions: parent.listing_omissions.clone(),
        scoped_fields: parent.scoped_fields.clone(),
        member_writers: parent.member_writers.clone(),
        reviewed_events: parent.reviewed_events.clone(),
        member_unavailable: parent.member_unavailable.clone(),
        member_values: parent.member_values.clone(),
        member_text: parent.member_text.clone(),
        borrowed_text: parent.borrowed_text.clone(),
        positions: parent.positions.clone(),
        text: parent.text.clone(),
        wishes: parent.wishes.clone(),
        inputs: Default::default(),
        embeddings: parent.embeddings.clone(),
        partitions: parent.partitions.clone(),
        policies: parent.policies.clone(),
        rows: Default::default(),
        tombstones: parent.tombstones.clone(),
        existence: parent.existence.clone(),
        existence_ceilings: parent.existence_ceilings.clone(),
        row_order: Default::default(),
        append_positions: Default::default(),
        cursors: parent.cursors.clone(),
        query_parameters: Default::default(),
        field_labels: parent.field_labels.clone(),
        context: parent.context.clone(),
        reasons: parent.reasons.clone(),
        destinations: parent.destinations.clone(),
        integrity: parent.integrity.clone(),
    };
    for &relation in relations {
        let start = commonfabric_core_exec::RowKey {
            relation,
            id: Id::from_bytes([0; 32]),
        };
        for (key, row) in parent
            .rows
            .range(start.clone()..)
            .take_while(|(k, _)| k.relation == relation)
        {
            world.rows.insert(key.clone(), row.clone());
        }
        for (key, order) in parent
            .row_order
            .range(start..)
            .take_while(|(k, _)| k.relation == relation)
        {
            world.row_order.insert(key.clone(), order.clone());
        }
    }
    world
}

/// Rebuilds only bindings of a currently mounted control under the viewer's display ceiling.
pub(in crate::directory) struct Action {
    pub disclosed: BTreeMap<String, String>,
    pub bindings: BTreeMap<String, (Vec<u8>, Vec<u8>)>,
    pub inputs: BTreeMap<u32, String>,
    pub input_wrappers: BTreeMap<u32, u32>,
    pub captures: BTreeMap<u32, Datum>,
    pub positions: Positions,
}

pub(super) enum Review<'a> {
    Fresh(&'a mut LabelDictionary),
    Shared(PlanHash, &'a mut Projection),
}

// The wire slot is the ordinal of the containing list window. Region
// templates inherit their parent's slot and the subscription root uses zero.
fn review_slot(plan: &ExecutablePlan, root: ViewId, target: TemplateId) -> Option<views::Slot> {
    review_path(plan, root, target).map(|p| p.0)
}

/// Returns the unique window and all views that can select its template.
pub(super) fn review_path(
    plan: &ExecutablePlan,
    root: ViewId,
    target: TemplateId,
) -> Option<(views::Slot, std::collections::BTreeSet<ViewId>)> {
    let mut work = vec![(
        plan.views.get(&root)?.template?,
        0,
        std::collections::BTreeSet::from([root]),
    )];
    let mut paths = BTreeMap::new();
    let mut found = None;
    while let Some((id, slot, mut path)) = work.pop() {
        let template = plan.templates.get(&id)?;
        path.insert(template.view);
        // A shared list can inherit additional selectors after its first
        // visit. Propagate each new dependency through its descendants.
        let selectors = paths
            .entry((id, slot))
            .or_insert_with(std::collections::BTreeSet::new);
        if path.is_subset(selectors) {
            continue;
        }
        selectors.extend(path);
        if id == target {
            if found.is_some_and(|other| other != slot) {
                return None;
            }
            found = Some(slot);
            continue;
        }
        let mut nodes = vec![&template.root];
        while let Some(node) = nodes.pop() {
            match node {
                TemplateNode::Element { children, .. }
                | TemplateNode::Component { children, .. }
                | TemplateNode::Fragment { children } => nodes.extend(children),
                TemplateNode::List { window, item, .. } => work.push((
                    *item,
                    views::window_id(plan, window).ok()?,
                    selectors.clone(),
                )),
                TemplateNode::Region { arms, default, .. } => work.extend(
                    arms.values()
                        .chain(default)
                        .map(|id| (*id, slot, selectors.clone())),
                ),
                _ => {}
            }
        }
    }
    let slot = found?;
    Some((
        (plan.templates[&target].view, slot),
        paths.remove(&(target, slot))?,
    ))
}

impl Live {
    pub(in crate::directory) fn template_action(
        &self,
        peer: &Peer,
        instance: [u8; 32],
        handler: HandlerId,
        action: &commonfabric_core_abi::space::TemplateReview,
        dictionary: &mut LabelDictionary,
    ) -> Option<Action> {
        self.review_action(peer, instance, handler, action, Review::Fresh(dictionary))
    }

    /// Reconstructs a refused disclosure for audit only. It cannot authorize an event.
    pub(super) fn original_action(
        &self,
        peer: &Peer,
        instance: [u8; 32],
        handler: HandlerId,
        action: &commonfabric_core_abi::space::TemplateReview,
        installed: &InstancePlan,
    ) -> Option<Action> {
        let mut execution = self.execution();
        execution.render_positions = Some(action.positions);
        let mut original =
            execution.composed(peer, instance, installed, true, LabelDictionary::new(), 0)?;
        self.review_action(
            peer,
            instance,
            handler,
            action,
            Review::Shared(installed.hash, &mut original),
        )
    }

    pub(super) fn review_action(
        &self,
        peer: &Peer,
        instance: [u8; 32],
        handler: HandlerId,
        action: &commonfabric_core_abi::space::TemplateReview,
        source: Review<'_>,
    ) -> Option<Action> {
        let mut installed = self.instance_plan(peer, instance, None)?;
        let plan = &installed.plan;
        let (&id, template) = plan
            .templates
            .iter()
            .find(|(_, t)| template_hash(t).ok() == Some(action.template_hash))?;
        let event = template.reviewed(action.action_node)?;
        let EventBindingTarget::Reviewed {
            handler: writer,
            discloses,
            ..
        } = &event.target
        else {
            return None;
        };
        if *writer != handler {
            return None;
        }
        installed.ui = Some(Ui::load(self.core.store(), plan, instance)?);
        let mut fresh;
        let (projection, dictionary) = match source {
            Review::Fresh(dictionary) => {
                fresh = self.execution().composed(
                    peer,
                    instance,
                    &installed,
                    true,
                    std::mem::take(dictionary),
                    0,
                )?;
                (&mut fresh, Some(dictionary))
            }
            Review::Shared(hash, projection) => {
                if installed.hash != hash || projection.policy.instance != instance {
                    return None;
                }
                (projection, None)
            }
        };
        let assets = self
            .application
            .assets(self.core.store(), installed.hash)
            .ok()?;
        let verified = assets.root(installed.hash)?.installed.verified();
        let request = BrowserSubscription {
            id: 1,
            space: self.core.space_id().to_vec(),
            instance: instance.to_vec(),
            plan: installed.hash,
            view: root_view(plan)?,
            params: vec![],
            window: Default::default(),
        };
        let labels = &mut projection.labels;
        let controls = self
            .application
            .mounts
            .borrow()
            .get(peer, 0, instance, installed.hash)?;
        let saved = ui::apply_controls(
            &controls,
            plan,
            &projection.policy,
            &mut projection.world,
            labels,
        )?;
        let (caller, display) = projection
            .policy
            .session(&projection.session, 0, labels)
            .ok()?;
        let bindings = Default::default();
        let authority = Default::default();
        let mut eval = Evaluator::new(
            &verified,
            &projection.world,
            &caller,
            &self.application.identity,
            &bindings,
            &authority,
        );
        let (_, selected) = review_path(plan, request.view, id)?;
        let members = ui::collection(
            &projection.classes,
            &selected,
            self,
            peer,
            &installed,
            labels,
            &eval,
            &assets,
            projection
                .member_branch
                .as_ref()
                .map(|b| (b, &projection.contextual)),
            projection.historical.as_deref_mut(),
            &mut projection.dependencies,
        )?;
        let mut scoped;
        if let Some(ui::Members::Configured(provider)) = &members
            && !provider.deferred.is_empty()
        {
            scoped = eval.world.clone();
            scoped.deferred.extend_from_slice(&provider.deferred);
            eval.world = &scoped;
        }
        if let Some(members) = &members {
            eval.query_bindings = Some(members.bindings());
        }
        let image = projection
            .mounted
            .image(
                self,
                &request,
                &eval,
                &display,
                labels,
                (ui::is_directory(&installed), None),
                Some(&selected),
            )?
            .ok()?;
        let owners = projected::owners(&eval, &request, display, &image, labels).ok()?;
        let mut selected = owners.iter().filter(|(tid, row)| {
            *tid == id
                && (if template.view == request.view {
                    &instance
                } else {
                    row.id.as_bytes()
                }) == &action.owning_row
        });
        let (_, row) = selected.next()?;
        if selected.next().is_some() {
            return None;
        }
        let output = image.get(&review_slot(plan, request.view, id)?)?;
        let delivered = output.rows.iter().find(|r| r.id == row.id)?;
        let mut disclosed = BTreeMap::new();
        let mut bindings = BTreeMap::new();
        for hole in discloses {
            let column = template.holes[hole].field;
            let value = row.field(column).ok()?;
            // The browser receives canonical, viewer-specific labels. Bind the
            // field and its containing row and view, including optional wrappers.
            let field = delivered.fields.get(&column.0)?;
            let mut record = commonfabric_core_protocol::wire::Writer::payload();
            for label in [&output.existence, &delivered.label]
                .into_iter()
                .chain(&field.labels)
            {
                commonfabric_core_protocol::payload::evidence::encode(
                    &mut record,
                    &peer.verified.redact(label.clone()),
                )
                .ok()?;
            }
            let mut provenance = template.view.0.to_le_bytes().to_vec();
            provenance.extend(row.id.as_bytes());
            provenance.extend(column.0.to_le_bytes());
            bindings.insert(hole.0.to_string(), (record.finish(), provenance));
            let shown = match &*value.value {
                Value::Text(text) | Value::Principal(text) => {
                    String::from_utf16(&text.to_utf16()).ok()?
                }
                Value::Bool(v) => v.to_string(),
                Value::Int(v) => v.to_string(),
                _ => return None,
            };
            disclosed.insert(hole.0.to_string(), shown);
        }
        let TypeDef::Row { fields } = &plan.types[event.argument_row_type.0 as usize] else {
            return None;
        };
        let mut inputs = BTreeMap::new();
        let mut input_wrappers = BTreeMap::new();
        let mut captures = BTreeMap::new();
        for (field, argument) in &event.arguments {
            match argument {
                EventArgument::Payload { name } => {
                    // CLIENT-67. The same typed component event as the browser
                    // can carry one signed scalar inside a detail record.
                    if let TypeDef::Record { fields: nested } =
                        &plan.types[fields.get(field)?.ty.0 as usize]
                    {
                        let (&key, inner) = nested.first_key_value()?;
                        if nested.len() != 1
                            || !matches!(plan.types[inner.ty.0 as usize], TypeDef::String)
                        {
                            return None;
                        }
                        input_wrappers.insert(field.0, key);
                    }
                    inputs.insert(field.0, String::from_utf16(&name.to_utf16()).ok()?);
                }
                EventArgument::Column { field: column } => {
                    captures.insert(field.0, row.field(*column).ok()?.clone());
                }
                EventArgument::Constant { value } => {
                    captures.insert(field.0, eval.constant(*value, labels).ok()?);
                }
                _ => return None,
            }
        }
        if let Some(dictionary) = dictionary {
            *dictionary = std::mem::take(&mut projection.labels);
        } else {
            ui::restore_controls(saved, &projection.policy, &mut projection.world)?;
        }
        Some(Action {
            disclosed,
            bindings,
            inputs,
            input_wrappers,
            captures,
            positions: projection.positions,
        })
    }
}

#[test]
fn child_captures_keep_only_selected_rows_and_their_labeled_order() {
    use commonfabric_core_exec::{Row, RowKey};
    let mut labels = LabelDictionary::new();
    let private = labels
        .intern(super::event::authored(
            commonfabric_core_store::events::PrincipalId([7; 32]),
        ))
        .unwrap();
    let key = |relation, byte| RowKey {
        relation: RelationId(relation),
        id: Id::from_bytes([byte; 32]),
    };
    let mut parent = World::default();
    for row in [key(1, 255), key(2, 0), key(2, 255), key(3, 0)] {
        parent.rows.insert(
            row.clone(),
            Row {
                existence: private.clone(),
                fields: Default::default(),
            },
        );
        parent.row_order.insert(row, (17, private.clone()));
    }
    parent.inputs.insert(InputId(0), (key(1, 255), FieldId(1)));
    let mut child = captured_world(&parent, &[RelationId(2)].into());
    assert_eq!(child.rows.len(), 2);
    assert_eq!(child.row_order.len(), 2);
    for row in [key(2, 0), key(2, 255)] {
        assert_eq!(child.rows[&row], parent.rows[&row]);
        assert_eq!(child.row_order[&row], (17, private.clone()));
    }
    assert!(child.inputs.is_empty());
    child.rows.remove(&key(2, 0));
    assert_eq!(parent.rows.len(), 4);
    let empty = captured_world(&parent, &Default::default());
    assert!(empty.rows.is_empty() && empty.row_order.is_empty());
}

#[test]
fn reviewed_templates_sharing_a_view_select_their_own_list_windows() {
    use crate::exec_core::fixture::{VIEW, fixture};
    let mut plan = fixture();
    let item = plan.templates[&TemplateId(0)].clone();
    let mut lists = vec![];
    for n in [1, 2] {
        let mut child = item.clone();
        child.view = ViewId(1);
        child.holes.get_mut(&HoleId(0)).unwrap().field = FieldId(n);
        plan.templates.insert(TemplateId(n), child);
        lists.push(TemplateNode::List {
            view: ViewId(1),
            item: TemplateId(n),
            key: ElementIdentity::Untraced,
            window: Window {
                order: vec![],
                anchor: WindowAnchor::Start,
                direction: Direction::Ascending,
                offset: None,
                count: QueryArgument::Constant { id: ConstantId(n) },
            },
        });
    }
    plan.templates.get_mut(&TemplateId(0)).unwrap().root =
        TemplateNode::Fragment { children: lists };
    assert_eq!(
        review_slot(&plan, VIEW, TemplateId(1)),
        Some((ViewId(1), 2))
    );
    assert_eq!(
        review_slot(&plan, VIEW, TemplateId(2)),
        Some((ViewId(1), 1))
    );
}
