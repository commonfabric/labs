//! Recursively evaluates only the child windows selected by a checked
//! subscription. Each child's captures, sinks and links use its own plan.

use super::*;
use crate::{
    directory::application::{Program, Trail},
    exec_core::composition::projected_member,
    http::web_view,
};
use commonfabric_core_exec::{
    Datum, Reference, VerifiedPlan, World, client::projected, eval::OutputRow,
};
use commonfabric_core_kernel::{Clearance, LabelDictionary};

/// Checked static leaves from one pass over a viewer's projection. The
/// packed inputs carry resolved labels, including nested deadlines, across
/// changes of the projection's label dictionary.
#[derive(Default)]
pub(crate) struct Leaves {
    context: Option<(Clearance, Clearance, u64)>,
    entries: BTreeMap<(TemplateId, Id, usize), Leaf>,
    recheck: bool,
    retained_bytes: usize,
}

struct Leaf {
    plan: PlanHash,
    view: ViewId,
    input: views::Field,
    image: views::Image,
}

impl Leaves {
    fn remember(
        &mut self,
        key: (TemplateId, Id, usize),
        plan: PlanHash,
        view: ViewId,
        input: views::Field,
        image: &views::Image,
    ) {
        // Bound retained copies independently of the subscription window.
        // Reference support belongs to the current read only.
        if self.entries.len() >= 128 || image.len() != 1 {
            return;
        }
        let Some(output) = image.values().next() else {
            return;
        };
        let [row] = output.rows.as_slice() else {
            return;
        };
        if !output.support.is_empty() {
            return;
        }
        let mut bytes = 512;
        for field in row.fields.values().chain([&input]) {
            bytes += 128
                + field.labels.len() * size_of::<Label>()
                + field
                    .value
                    .as_ref()
                    .map_or(0, |value| value.decoded_bytes());
        }
        if self.retained_bytes + bytes <= 1024 * 1024 {
            self.retained_bytes += bytes;
            self.entries.insert(
                key,
                Leaf {
                    plan,
                    view,
                    input,
                    image: image.clone(),
                },
            );
        }
    }

    fn lookup(
        &self,
        key: &(TemplateId, Id, usize),
        plan: PlanHash,
        view: ViewId,
        input: &views::Field,
    ) -> Option<&views::Image> {
        let leaf = self.entries.get(key)?;
        (leaf.plan == plan && leaf.view == view && leaf.input == *input).then_some(&leaf.image)
    }

    pub(super) fn begin(&mut self, read: &Clearance, display: &Clearance, revision: u64) -> Self {
        let context = Some((read.clone(), display.clone(), revision));
        let mut previous = std::mem::take(self);
        self.context = context;
        if previous.context != self.context {
            let Some((prior, ceiling, role)) = &previous.context else {
                return Self::default();
            };
            if *role != revision
                || !read.same_requirements(prior)
                || !display.same_requirements(ceiling)
            {
                return Self::default();
            }
            // Leaf programs have no clock, source reads or declared label.
            // Across clock or dictionary changes retain only the pure
            // computation on public inputs. Check release again below.
            previous.recheck = true;
            previous.entries.retain(|_, leaf| {
                leaf.input
                    .labels
                    .iter()
                    .all(|label| *label == Label::default())
            });
        }
        previous
    }
}

pub(crate) struct Member {
    pub hash: PlanHash,
    pub world: World,
    pub context: Option<(
        LabelDictionary,
        commonfabric_core_exec::cfc::Session,
        Clearance,
    )>,
}

/// The most windows that one subscription draws in its slots.
const MAX_WINDOWS: usize = 65_536;

/// The slots of one subscription that show another view.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Places {
    mounts: Vec<views::Mount>,
    undrawn: Vec<views::Undrawn>,
    /// Windows made, including those of members that failed afterwards.
    made: usize,
}

impl Places {
    /// Adds a window and returns the ordinal that its own slots name.
    fn push(&mut self, mount: views::Mount) -> Option<u32> {
        if self.made >= MAX_WINDOWS {
            return None;
        }
        self.made += 1;
        self.mounts.push(mount);
        Some(self.mounts.len() as u32)
    }

    /// Replaces what `policy` shows. A read without places clears both lists.
    pub fn deliver(places: Option<Self>, policy: &mut BrowserPolicy) {
        (policy.mounts, policy.undrawn) = match places {
            Some(places) => (Some(places.mounts), places.undrawn),
            None => (None, vec![]),
        };
    }
}

/// Supplies authenticated provider state and destination checks at one cut.
pub(crate) trait Source {
    fn checked_owners(&mut self) -> Option<Vec<(TemplateId, OutputRow)>> {
        None
    }
    fn leaves(&mut self) -> Option<(&Leaves, &mut Leaves)> {
        None
    }
    fn assets(&mut self, hash: PlanHash) -> Option<Arc<PlanAssets>>;
    fn member(&mut self, id: Id, labels: &mut LabelDictionary, trail: &Trail) -> Option<Member>;
    fn program(&mut self, id: [u8; 32], site: SubPlanUseId) -> Option<([u8; 32], Program)>;
    /// Supplies the wishes `open` of a part, which its page does not bind. One
    /// without a value does not fail the page.
    fn look_up(
        &mut self,
        part: &VerifiedPlan,
        open: &BTreeSet<InputId>,
        page: &Evaluator,
        world: &mut World,
        labels: &mut LabelDictionary,
    ) -> Option<()>;
    fn observe(&mut self, id: [u8; 32]);
    fn membership(&mut self) {}
    /// Takes the end of the current period that `view` of a child plan reads. A
    /// member reports its own periods.
    fn expires(&mut self, plan: &ExecutablePlan, view: ViewId);
    fn release(
        &mut self,
        plan: &ExecutablePlan,
        audience: views::LinkAudience,
        image: &mut views::Image,
    );
    fn deliver(
        &mut self,
        assets: &PlanAssets,
        instance: Id,
        hash: PlanHash,
        member: bool,
    ) -> Option<()>;
    fn places(&mut self) -> &mut Places;
}

fn has_slots(plan: &ExecutablePlan) -> bool {
    let mut templates = plan.templates.values();
    templates.any(|template| !projected::sites(&template.root).is_empty())
}

/// Collects the windows of every slot on the page. A member that cannot be
/// drawn leaves its own slot without one. Any other failure ends the page.
#[allow(clippy::too_many_arguments)]
pub(crate) fn collect<'a>(
    source: &mut impl Source,
    eval: &Evaluator,
    request: &BrowserSubscription,
    display: &Clearance,
    image: &views::Image,
    labels: &mut LabelDictionary,
    audience: views::LinkAudience,
    with_members: &impl Fn(&LabelDictionary) -> Option<&'a commonfabric_core_exec::cfc::Session>,
) -> Option<()> {
    let trail = Trail::new(request.instance.as_slice().try_into().ok()?);
    walk(
        source,
        eval,
        request,
        display,
        image,
        labels,
        0,
        &trail,
        audience,
        with_members,
    )
}

#[allow(clippy::too_many_arguments)]
fn walk<'a>(
    source: &mut impl Source,
    eval: &Evaluator,
    request: &BrowserSubscription,
    display: &Clearance,
    image: &views::Image,
    labels: &mut LabelDictionary,
    parent: u32,
    trail: &Trail,
    audience: views::LinkAudience,
    with_members: &impl Fn(&LabelDictionary) -> Option<&'a commonfabric_core_exec::cfc::Session>,
) -> Option<()> {
    let host = eval.plan();
    if !has_slots(host) {
        return Some(());
    }
    let owners = match source.checked_owners() {
        Some(owners) => owners,
        None => projected::owners(eval, request, display.clone(), image, labels).ok()?,
    };
    let mut audiences = BTreeMap::new();
    for (template, row) in owners {
        let selected = *audiences.entry(template).or_insert_with(|| {
            let path = crate::directory::application::review_path(host, request.view, template);
            audience.for_mount(
                host,
                path.map_or_else(|| image.keys().map(|k| k.0).collect(), |(_, views)| views),
            )
        });
        let def = &host.templates[&template];
        for (slot, node) in projected::sites(&def.root).into_iter().enumerate() {
            let places = source.places();
            let (mounts, undrawn) = (places.mounts.len(), places.undrawn.len());
            let drawn = mount(
                source,
                eval,
                request,
                display,
                labels,
                parent,
                (template, &row, slot),
                node,
                trail,
                selected,
                with_members,
            );
            if drawn.is_some() {
                continue;
            }
            let TemplateNode::MemberView { .. } = node else {
                return None;
            };
            let places = source.places();
            places.mounts.truncate(mounts);
            places.undrawn.truncate(undrawn);
            if undrawn < MAX_WINDOWS {
                places.undrawn.push(views::Undrawn {
                    parent,
                    template,
                    row: row.id,
                    slot: slot as u32,
                });
            }
        }
    }
    Some(())
}

/// Adds the window of one slot, and those of the slots inside it. A slot that
/// has nothing to show gets none.
#[allow(clippy::too_many_arguments)]
fn mount<'a>(
    source: &mut impl Source,
    eval: &Evaluator,
    request: &BrowserSubscription,
    display: &Clearance,
    labels: &mut LabelDictionary,
    parent: u32,
    (template, row, slot): (TemplateId, &OutputRow, usize),
    node: &TemplateNode,
    trail: &Trail,
    selected: views::LinkAudience,
    with_members: &impl Fn(&LabelDictionary) -> Option<&'a commonfabric_core_exec::cfc::Session>,
) -> Option<()> {
    let host = eval.plan();
    let def = &host.templates[&template];
    let mut context = None;
    let mut next = None;
    let mut looks_up = false;
    let (hash, instance, view, world, assets) = match node {
        TemplateNode::MemberView {
            member,
            interface,
            view,
        } => {
            let value = row.field(def.holes[member].field).ok()?;
            if *value.value == Value::Undefined || value.reason().is_some() {
                return Some(());
            }
            let id = projected::member(value)?;
            // The page is read again when a failed member changes.
            source.observe(*id.as_bytes());
            next = trail.enter(*id.as_bytes());
            let member = source.member(id, labels, next.as_ref()?)?;
            let hash = member.hash;
            context = member.context;
            let contract = host.interface.requires.get(interface)?;
            let query = contract.queries.get(&ExportQueryId(view.0))?;
            let assets = source.assets(hash)?;
            let asset = assets.entries.get(&hash)?;
            let provider = asset.installed.verified();
            if !host.accepts_mount(*interface, &provider) || !query.parameters.is_empty() {
                return None;
            }
            if query.name.current.index_key() != b"[UI]" {
                return None;
            }
            let view = web_view(&provider).or(provider.interface.delegate_mount)?;
            (hash, id, view, member.world, assets)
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
                    let Value::Reference(Reference::Pattern { use_id, .. }) = &*value.value else {
                        return Some(());
                    };
                    let Some((origin, program)) =
                        source.program(request.instance.as_slice().try_into().ok()?, *use_id)
                    else {
                        return Some(());
                    };
                    let d = program.declaration();
                    let Some(SubPlanTarget::Plan { hash }) =
                        d.plan.sub_plans.get(use_id).map(|s| &s.target)
                    else {
                        return Some(());
                    };
                    let assets = source.assets(d.plan.hash())?;
                    let Some(asset) = assets.entries.get(hash) else {
                        return Some(());
                    };
                    let provider = asset.installed.verified();
                    if !host.accepts_slot(interface, &provider) {
                        return Some(());
                    }
                    let mut mapped = BTreeMap::new();
                    for (id, binding) in &captures {
                        let input =
                            &host.interface.requires[&interface].inputs[&ExportFieldId(id.0)];
                        let name = String::from_utf16(&input.name.current.to_utf16()).ok()?;
                        let mut ids = d.lock.exports.active.iter().filter_map(|(path, n)| {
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
                        return Some(());
                    }
                    captures = mapped;
                    if let Some(v) = eval.world.configured.get(&(interface, *use_id))
                        && let Value::Reference(Reference::Pattern { bindings, .. }) = &*v.value
                    {
                        configured = bindings.clone();
                    }
                    source.observe(origin);
                    *hash
                }
            };
            let assets = source.assets(if matches!(site.target, SubPlanTarget::Plan { .. }) {
                host.hash()
            } else {
                hash
            })?;
            let child = assets.entries.get(&hash)?.installed.verified();
            let Some((values, relations)) =
                captured(eval, &child, row, &captures, configured, labels)
            else {
                if matches!(site.target, SubPlanTarget::Reference { .. }) {
                    return Some(());
                }
                return None;
            };
            // A position whose child has a failed input shows nothing (LANG-92).
            if values.values().any(|value| value.reason().is_some()) {
                return Some(());
            }
            let open = lookups::open(&child, |id| {
                captures.contains_key(id) || values.contains_key(id)
            })
            .map(|(id, _)| id)
            .collect::<BTreeSet<_>>();
            let world = application(eval, &child, row.id, (values, relations), labels);
            let Some(mut world) = world else {
                if matches!(site.target, SubPlanTarget::Reference { .. }) {
                    return Some(());
                }
                return None;
            };
            looks_up = !open.is_empty();
            // A lookup that fails empties only its own part (LANG-92).
            if looks_up
                && source
                    .look_up(&child, &open, eval, &mut world, labels)
                    .is_none()
            {
                return Some(());
            }
            let view = if host.interface.ref_outputs.contains_key(sub_plan) {
                let Some((view, _)) = host.slot_output(*sub_plan, &child) else {
                    return Some(());
                };
                view
            } else {
                let Some(view) = web_view(&child).or(child.interface.delegate_mount) else {
                    return Some(());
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
    let (labels, session, display) = match &mut context {
        Some((dictionary, reader, ceiling)) => (dictionary, &*reader, &*ceiling),
        None => (&mut *labels, eval.session, display),
    };
    let verified = assets.entries.get(&hash)?.installed.verified();
    if verified.reads_membership() {
        source.membership();
    }
    let session = if verified.reads_space_members() {
        with_members(labels)?
    } else {
        session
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
    if !member {
        source.expires(&verified, view);
    }
    let dynamic = matches!(node,TemplateNode::Application{sub_plan,..} if host.interface.ref_sites.contains_key(sub_plan));
    let arrays;
    if member {
        arrays = crate::exec_core::Provider::arrays(
            &child,
            &assets,
            instance,
            labels,
            child.plan().views.values(),
        )
        .ok()?;
        child.query_bindings = Some(&arrays);
    }
    let single_capture = matches!(node, TemplateNode::Application {sub_plan,bindings}
        if matches!(host.sub_plans[sub_plan].target,SubPlanTarget::Plan{..})
            && host.sub_plans[sub_plan].bindings.len()+bindings.len()==1);
    let cache = if trail.depth() == 0
        && single_capture
        && !dynamic
        && !verified.reads_membership()
        && !verified.reads_space_members()
    {
        projected::leaf_input(&child, view, labels)
            .and_then(|input| Some((source.leaves()?, input)))
    } else {
        None
    };
    let key = (template, row.id, slot);
    let cached = cache
        .as_ref()
        .and_then(|((prior, _), input)| prior.lookup(&key, hash, view, input));
    let cached = cached.filter(|image| {
        if !cache.as_ref().is_some_and(|((prior, _), _)| prior.recheck) {
            return true;
        }
        let public = labels.public();
        if labels.can_access_id(session.clearance(), &public) != Ok(true)
            || labels.can_access_id(display, &public) != Ok(true)
        {
            return false;
        }
        let check = Evaluator::new(
            &verified,
            &world,
            session,
            eval.identity,
            &bindings,
            &authority,
        );
        views::check_window(check, &sub, display.clone(), image, labels).is_ok()
    });
    let mut image = match cached.map_or_else(
        || window(&child, &sub, display, labels),
        |image| Ok(image.clone()),
    ) {
        Ok(image) => image,
        // A failed lookup empties only the part that reads it (LANG-92).
        // What a part looks up is another instance's to choose, so the
        // same holds for any error of such a part.
        Err(_) if dynamic || looks_up => return Some(()),
        Err(_) => return None,
    };
    if let Some(((_, next), input)) = cache {
        next.remember(key, hash, view, input, &image);
    }
    source.release(&verified, selected, &mut image);
    if member || dynamic {
        source.deliver(&assets, instance, hash, member)?;
    }
    let ordinal = source.places().push(views::Mount {
        parent,
        template,
        row: row.id,
        slot: slot as u32,
        instance,
        plan: hash,
        view,
        changes: views::diff(&Default::default(), &image),
    })?;
    if verified.views[&view].template.is_none() || !has_slots(&verified) {
        return Some(());
    }
    let trail = if member { next? } else { trail.application()? };
    walk(
        source,
        &child,
        &sub,
        display,
        &image,
        labels,
        ordinal,
        &trail,
        selected,
        with_members,
    )
}

/// Holds each open wish of a part to the floor that the part's own plan
/// requires.
pub(crate) fn set_floors(
    part: &ExecutablePlan,
    open: &BTreeSet<InputId>,
    viewer: &str,
    session: &commonfabric_core_exec::cfc::Session,
    world: &mut World,
) -> HostResult<()> {
    for id in open {
        if let Some(policy) = part.inputs[id].requires_integrity {
            let floor = integrity_floor(&part.policies[&policy].integrity, viewer)?;
            world
                .integrity
                .insert(policy, session.clearance().requiring(&floor));
        }
    }
    Ok(())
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

type Captured = (
    BTreeMap<InputId, Datum>,
    std::collections::BTreeSet<RelationId>,
);

/// Reads the values and the relations that a row gives to its mounted child.
fn captured(
    eval: &Evaluator,
    child: &VerifiedPlan,
    row: &OutputRow,
    captures: &BTreeMap<InputId, commonfabric_core_ir::plan::Binding>,
    mut values: BTreeMap<InputId, Datum>,
    labels: &mut LabelDictionary,
) -> Option<Captured> {
    use commonfabric_core_ir::plan::Binding as Capture;
    let mut relations = std::collections::BTreeSet::new();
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
    Some((values, relations))
}

fn application(
    eval: &Evaluator,
    child: &VerifiedPlan,
    row: Id,
    (mut values, mut relations): Captured,
    labels: &mut LabelDictionary,
) -> Option<World> {
    use commonfabric_core_exec::{
        eval::with_presence, runtime::ArraySource, space_instance::instance_interface,
    };
    let array_input = |id| Some(child.is_list(child.inputs.get(&id)?.ty));
    let mut arrays = BTreeMap::new();
    let mut withheld = BTreeMap::new();
    // The child reads an instance through its parent's projection. Both plans
    // have one ID for the contract, because an ID comes from the program's
    // lineage and the contract's shape. A contract of another program matches
    // no projection. The choice of the instance adds its confidentiality to
    // each member, as it does for a member the child reads in a function.
    for (&id, member) in &child.interface.member_inputs {
        let Some(instance) = values.get(&member.instance) else {
            continue;
        };
        let (Value::Reference(Reference::Handle(handle)), Some(interface)) = (
            &*instance.value,
            instance_interface(child, child.inputs.get(&member.instance)?),
        ) else {
            return None;
        };
        let export = member.export;
        let slot = (*handle, interface, Some(export));
        if let Some(source) = eval.world.withheld.source(&slot) {
            withheld.insert(id, source);
            continue;
        }
        let Some(mut value) = projected_member(eval.world, *handle, interface, export) else {
            continue;
        };
        value.label = labels.observe(&value.label, &instance.label).ok()?;
        if array_input(id)? && !matches!(*value.value, Value::Reason(_)) {
            arrays.insert(id, ArraySource::Passed(*handle, value.clone()));
        }
        values.entry(id).or_insert(value);
    }
    let mut parameters = BTreeMap::new();
    for (id, value) in values {
        let mut pending = vec![&value];
        while let Some(value) = pending.pop() {
            if let Value::Reference(Reference::Row(key)) = &*value.value {
                relations.insert(key.relation);
            }
            pending.extend(value.children());
        }
        if array_input(id)? && !matches!(*value.value, Value::Reason(_)) {
            arrays
                .entry(id)
                .or_insert_with(|| ArraySource::Capture(row, value.clone()));
        }
        let value = with_presence(child, child.inputs.get(&id)?.ty, value);
        for (&q, query) in &child.queries {
            for param in &query.parameters {
                if matches!(param.source,ParameterSource::Input{input} if input==id) {
                    parameters.insert((q, param.id), value.clone());
                }
            }
        }
    }
    relations.retain(|id| child.relations.contains_key(id));
    crate::exec_core::demand::include_targets(child, &mut relations);
    let mut world = captured_world(eval.world, &relations);
    world.query_parameters = parameters;
    world.member_arrays = arrays;
    for (input, source) in withheld {
        world.withheld.input(input, source);
        for (&q, query) in &child.queries {
            for param in &query.parameters {
                if param.source == (ParameterSource::Input { input }) {
                    world.withheld.parameter((q, param.id), source);
                }
            }
        }
    }
    Some(world)
}

/// A mounted child inherits the authenticated context. Copy row values and
/// occurrence labels, and name the omitted rows, only for relations selected by
/// its bindings.
pub(crate) fn captured_world(
    parent: &World,
    relations: &std::collections::BTreeSet<RelationId>,
) -> World {
    let mut world = World {
        issue_instance: parent.issue_instance,
        issues: None,
        requests: Some(std::rc::Rc::new(commonfabric_core_exec::requests::Unsent)),
        presence: Default::default(),
        instance_members: parent.instance_members.clone(),
        instance_roles: parent.instance_roles.clone(),
        withheld: parent.withheld.mounted(),
        references: parent.references.clone(),
        deferred: parent.deferred.clone(),
        configured: parent.configured.clone(),
        listing_omissions: parent.listing_omissions.clone(),
        scoped_fields: parent.scoped_fields.clone(),
        member_writers: parent.member_writers.clone(),
        reviewed_events: parent.reviewed_events.clone(),
        member_unavailable: parent.member_unavailable.clone(),
        member_queries: parent.member_queries.clone(),
        member_arrays: Default::default(),
        member_values: parent.member_values.clone(),
        plain_members: parent.plain_members.clone(),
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
        omitted: Default::default(),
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
        for (key, _) in parent
            .omitted
            .range(start.clone()..)
            .take_while(|(k, _)| k.relation == relation)
        {
            world.omitted.insert(key.clone(), ());
        }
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

/// Projects children at their parent's image position. Only the released
/// mounts and their handle dependencies survive this read.
pub(super) struct Windows<'a, 'b> {
    pub owners: Option<Vec<(TemplateId, OutputRow)>>,
    pub previous: Leaves,
    pub read: &'a projection::Read<'b>,
    pub demand: &'a mut Demand,
    pub worlds: &'a mut Worlds,
    pub applied: &'a mut BTreeMap<Id, PlanHash>,
    pub places: Places,
}

impl Source for Windows<'_, '_> {
    fn checked_owners(&mut self) -> Option<Vec<(TemplateId, OutputRow)>> {
        self.owners.take()
    }

    fn leaves(&mut self) -> Option<(&Leaves, &mut Leaves)> {
        Some((&self.previous, &mut self.demand.leaves))
    }

    fn assets(&mut self, _hash: PlanHash) -> Option<Arc<PlanAssets>> {
        Some(self.read.host.assets.clone())
    }

    fn expires(&mut self, plan: &ExecutablePlan, view: ViewId) {
        let expiry = ProviderExpiry::shown(plan, view, self.read.policy.time);
        self.demand.expiry.include(expiry);
    }

    fn member(&mut self, id: Id, _: &mut LabelDictionary, trail: &Trail) -> Option<Member> {
        let read = self.read;
        let visible =
            |id| crate::describe::visible(read.store, read.actor.principal, read.labels, id);
        if !visible(id) {
            return None;
        }
        let row = read.host.resolve_root(read.store, id.as_bytes()).ok()?;
        let verified = read.assets.installed_plan(row.plan)?.installed.verified();
        let policy = read
            .host
            .policy(
                *id.as_bytes(),
                &verified,
                read.labels,
                read.actor,
                read.policy.time.saturating_mul(1000).try_into().ok()?,
            )
            .ok()?;
        let source = columns::Source::Store(read.store);
        let mut guard = self
            .worlds
            .project(
                &verified,
                read.host.viewer(read.actor, policy.instance, source),
                &policy,
                read.labels,
                read.root,
                None,
            )
            .ok()?;
        read.host
            .compose_inputs(
                &mut guard,
                read.actor,
                read.session,
                &policy,
                read.labels,
                source,
                &visible,
                Some(self.demand),
                trail.depth(),
            )
            .ok()?;
        read.roots
            .check_local(read.actor, read.labels, guard.classes.keys().copied())
            .ok()?;
        self.demand
            .expiry
            .include(ProviderExpiry::plan(&verified, policy.time));
        self.demand.expiry.include(guard.next_expiry(policy.time));
        let (mut world, mut labels) = guard.into_parts();
        let (session, display) = policy.session(read.session, 0, &labels).ok()?;
        let homes = read.roots.attach(read.actor, &verified, &mut world);
        homes.track(
            read.roots,
            read.actor,
            &verified,
            &policy,
            self.demand,
            true,
        );
        homes
            .bind(&verified, &mut world, &session, read.identity, &mut labels)
            .ok()?;
        Some(Member {
            hash: row.plan,
            world,
            context: Some((labels, session, display)),
        })
    }

    fn program(&mut self, id: [u8; 32], _: SubPlanUseId) -> Option<([u8; 32], Program)> {
        let host = self.read.host;
        let hash = host.resolve_root(self.read.store, &id).ok()?.plan;
        let lock = host
            .installations
            .get(&id)?
            .selection
            .directory
            .as_ref()?
            .lock
            .as_deref()?;
        Some((id, Program::installed(host.assets.clone(), hash, lock)?))
    }

    fn look_up(
        &mut self,
        part: &VerifiedPlan,
        open: &BTreeSet<InputId>,
        page: &Evaluator,
        world: &mut World,
        labels: &mut LabelDictionary,
    ) -> Option<()> {
        let read = self.read;
        let viewer = subject(read.actor.principal);
        set_floors(part, open, &viewer, page.session, world).ok()?;
        let supplied = read
            .roots
            .look_up(
                read.actor,
                part,
                open,
                world,
                page.session,
                read.identity,
                labels,
                read.policy.time,
                self.demand,
            )
            .ok()?;
        let bindings = Default::default();
        let authority = Default::default();
        let eval = Evaluator::new(
            part,
            world,
            page.session,
            read.identity,
            &bindings,
            &authority,
        );
        let mut handles = Handles::new();
        let selected = |id: &InputId| open.contains(id);
        wished_handles(&eval, &supplied, labels, selected, &mut handles).ok()?;
        provider::project_handles(
            part,
            world,
            page.session,
            labels,
            handles,
            &read.roots.homes,
            read.host
                .directory_links
                .get(&read.actor.id)
                .map(Arc::as_ref),
            &|id| Ok(read.store.read(|s| s.external_instance(id))?),
            Some((&mut self.demand.targets_read, &mut self.demand.expiry)),
        )
        .ok()?;
        Some(())
    }

    fn observe(&mut self, id: [u8; 32]) {
        self.demand.targets_read.insert(Target::Handle(id));
    }

    fn release(
        &mut self,
        plan: &ExecutablePlan,
        audience: views::LinkAudience,
        image: &mut views::Image,
    ) {
        // Different child plans can use identical view and field numbers.
        self.read.release_links(
            plan,
            audience,
            image,
            &mut links::LinkWindow::default(),
            &mut self.demand.targets_read,
        );
    }

    fn deliver(
        &mut self,
        _: &PlanAssets,
        instance: Id,
        hash: PlanHash,
        member: bool,
    ) -> Option<()> {
        if member
            && self
                .applied
                .insert(instance, hash)
                .is_some_and(|old| old != hash)
        {
            return None;
        }
        Some(())
    }
    fn places(&mut self) -> &mut Places {
        &mut self.places
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use commonfabric_core_kernel::{MemoPosition, make_principal};
    use commonfabric_core_store::schema::Value as Stored;

    #[test]
    fn leaf_reuse_requires_the_same_authority_and_every_input_label() {
        let fact = Atom::User("viewer".into());
        let clearance = |time, facts: &[Atom]| {
            Clearance::new(&make_principal(time, facts), &[], MemoPosition::default())
        };
        let viewer = clearance(9, std::slice::from_ref(&fact));
        let key = (TemplateId(1), Id::from_bytes([1; 32]), 0);
        let plan = PlanHash([2; 32]);
        let view = ViewId(3);
        let input = views::Field {
            wrapped: false,
            reason: None,
            value: Some(Stored::Record([(0, Stored::Bool(true))].into())),
            references: Default::default(),
            labels: vec![
                Label::default(),
                Label {
                    confidentiality: vec![vec![fact.clone()], vec![Atom::Expires(10)]],
                    integrity: vec![],
                },
            ],
        };
        let mut leaves = Leaves::default();
        leaves.begin(&viewer, &viewer, 1);
        leaves.entries.insert(
            key,
            Leaf {
                plan,
                view,
                input: input.clone(),
                image: Default::default(),
            },
        );
        let previous = leaves.begin(&viewer, &viewer, 1);
        assert!(previous.lookup(&key, plan, view, &input).is_some());
        assert!(
            previous
                .lookup(&key, PlanHash([3; 32]), view, &input)
                .is_none()
        );
        assert!(previous.lookup(&key, plan, ViewId(5), &input).is_none());
        let mut changed = input.clone();
        changed.value = Some(Stored::Record([(0, Stored::Bool(false))].into()));
        assert!(previous.lookup(&key, plan, view, &changed).is_none());
        changed = input.clone();
        changed.labels[1] = Label::default();
        assert!(previous.lookup(&key, plan, view, &changed).is_none());
        let expired = clearance(11, &[fact]);
        let revoked = clearance(9, &[]);
        for (reader, display, revision) in [
            (&viewer, &viewer, 2),
            (&revoked, &viewer, 1),
            (&viewer, &revoked, 1),
            (&expired, &expired, 1),
        ] {
            let mut cache = Leaves::default();
            cache.begin(&viewer, &viewer, 1);
            cache.entries.insert(
                key,
                Leaf {
                    plan,
                    view,
                    input: input.clone(),
                    image: Default::default(),
                },
            );
            assert!(
                cache
                    .begin(reader, display, revision)
                    .lookup(&key, plan, view, &input)
                    .is_none()
            );
        }
    }
}
