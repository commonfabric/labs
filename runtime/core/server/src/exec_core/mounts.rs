//! Recursively evaluates only the child windows selected by a checked
//! subscription. Each child's captures, sinks and links use its own plan.

use super::*;
use crate::{
    directory::application::{Program, Trail},
    exec_core::composition::projected_member,
    http::web_view,
};
use commonfabric_core_exec::{
    Datum, Reference, VerifiedPlan, World,
    cfc::{PartPolicies, Session, meets_requirements},
    client::projected,
    eval::OutputRow,
};
use commonfabric_core_kernel::{Clearance, LabelDictionary};
use std::{
    cell::{Cell, OnceCell},
    collections::btree_map::Entry,
    rc::Rc,
};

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
    /// The labels, session and display ceiling of the instance, if it has labels
    /// of its own. Otherwise its values use the label dictionary of the page.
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

/// The parts of one page by plan and by the wishes that the page leaves open.
/// A lookup depends on nothing that a page binds, so all rows of a list share
/// what their part looks up.
#[derive(Default)]
pub(crate) struct SharedParts {
    parts: BTreeMap<(PlanHash, BTreeSet<InputId>), SharedPart>,
    policies: BTreeMap<PlanHash, PartPolicies>,
    /// How many contexts the page keeps, including those of the parts of its
    /// parts.
    contexts: Rc<Cell<usize>>,
}

impl SharedParts {
    /// Rows can choose their parts at run time, so a page can use any number of
    /// them, and a context can be as large as the state of the page. A part
    /// beyond this limit looks its values up for each use.
    const MAX_CONTEXTS: usize = 32;
}

struct SharedPart {
    found: Found,
    /// The parts of this part.
    parts: SharedParts,
}

/// The result of what a part looks up.
enum Found {
    /// The page binds every wish of the part.
    Nothing,
    Failed,
    /// The context of the part, without the rows and values that its page binds.
    Context(Box<World>),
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
    fn release(&mut self, plan: &ExecutablePlan, image: &mut views::Image);
    fn deliver(
        &mut self,
        assets: &PlanAssets,
        instance: Id,
        hash: PlanHash,
        member: bool,
    ) -> Option<()>;
    fn child_controls(
        &mut self,
        _hash: PlanHash,
        _host_instance: Id,
        _child: &ExecutablePlan,
        _labels: &mut LabelDictionary,
    ) -> BTreeMap<InputId, Datum> {
        BTreeMap::new()
    }
    fn places(&mut self) -> &mut Places;
}

/// The viewer's session with the members of the space, for the parts of a page.
/// Its labels belong to one label dictionary, so only the patterns that share the
/// dictionary share the session.
pub(crate) struct Roster<'a> {
    open: &'a dyn Fn(&LabelDictionary) -> Option<Session>,
    session: OnceCell<Option<Session>>,
}

impl<'a> Roster<'a> {
    pub fn new(open: &'a dyn Fn(&LabelDictionary) -> Option<Session>) -> Self {
        Self {
            open,
            session: OnceCell::new(),
        }
    }

    /// The same members, for patterns with another label dictionary.
    fn unread(&self) -> Self {
        Self::new(self.open)
    }

    fn session(&self, labels: &LabelDictionary) -> Option<&Session> {
        self.session.get_or_init(|| (self.open)(labels)).as_ref()
    }
}

fn has_slots(plan: &ExecutablePlan) -> bool {
    let mut templates = plan.templates.values();
    templates.any(|template| !projected::sites(&template.root).is_empty())
}

/// Collects the windows of every slot on the page. A member that cannot be
/// drawn leaves its own slot without one. Any other failure ends the page.
#[allow(clippy::too_many_arguments)]
pub(crate) fn collect(
    source: &mut impl Source,
    eval: &Evaluator,
    request: &BrowserSubscription,
    display: &Clearance,
    image: &views::Image,
    labels: &mut LabelDictionary,
    roster: &Roster,
) -> Option<()> {
    let root_instance = Id::from_bytes(request.instance.as_slice().try_into().ok()?);
    let trail = Trail::new(*root_instance.as_bytes());
    walk(
        source,
        eval,
        request,
        display,
        image,
        labels,
        0,
        (root_instance, root_instance),
        &trail,
        roster,
        &mut Default::default(),
    )
}

#[allow(clippy::too_many_arguments)]
fn walk(
    source: &mut impl Source,
    eval: &Evaluator,
    request: &BrowserSubscription,
    display: &Clearance,
    image: &views::Image,
    labels: &mut LabelDictionary,
    parent: u32,
    hosts: (Id, Id),
    trail: &Trail,
    roster: &Roster,
    parts: &mut SharedParts,
) -> Option<()> {
    let host = eval.plan();
    if !has_slots(host) {
        return Some(());
    }
    let owners = match source.checked_owners() {
        Some(owners) => owners,
        None => projected::owners(eval, request, display.clone(), image, labels).ok()?,
    };
    for (template, row) in owners {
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
                hosts,
                (template, &row, slot),
                node,
                trail,
                roster,
                parts,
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
fn mount(
    source: &mut impl Source,
    eval: &Evaluator,
    request: &BrowserSubscription,
    display: &Clearance,
    labels: &mut LabelDictionary,
    parent: u32,
    (root_instance, parent_instance): (Id, Id),
    (template, row, slot): (TemplateId, &OutputRow, usize),
    node: &TemplateNode,
    trail: &Trail,
    roster: &Roster,
    parts: &mut SharedParts,
) -> Option<()> {
    let host = eval.plan();
    let def = &host.templates[&template];
    let mut context = None;
    let mut next = None;
    let mut looks_up = false;
    let mut member_parts = SharedParts::default();
    let mut unshared = None;
    let nested;
    let (hash, instance, host_instance, view, world, assets) = match node {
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
            nested = &mut member_parts;
            (hash, id, id, view, member.world, assets)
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
            if matches!(site.target, SubPlanTarget::Plan { .. })
                && projected::local_child(hash, &|h| {
                    assets
                        .entries
                        .get(&h)
                        .map(|a| a.installed.verified().executable())
                })
            {
                return Some(());
            }
            let Some((mut values, relations)) =
                captured(eval, &child, row, &captures, configured, labels)
            else {
                if matches!(site.target, SubPlanTarget::Reference { .. }) {
                    return Some(());
                }
                return None;
            };
            let child_host_instance = projected::projected_instance(
                root_instance,
                parent_instance.as_bytes(),
                site.site,
                matches!(site.mode, SubPlanMode::PerRow { .. }).then_some(row.id),
            );
            for (input, datum) in
                source.child_controls(hash, child_host_instance, child.executable(), labels)
            {
                values.entry(input).or_insert(datum);
            }
            // A position whose child has a failed input shows nothing (LANG-92).
            // A value below what the child requires is one (LABEL-92).
            let own = match parts.policies.entry(hash) {
                Entry::Occupied(entry) => entry.into_mut(),
                Entry::Vacant(entry) => {
                    let space = request.space.as_slice().try_into().ok();
                    entry.insert(PartPolicies::new(&child, eval.session, space, labels))
                }
            };
            if values.values().any(|value| value.reason().is_some())
                || !meets_requirements(&child, own.floors(), &values, labels)
            {
                return Some(());
            }
            let open = lookups::open(&child, |id| {
                captures.contains_key(id) || values.contains_key(id)
            })
            .map(|(id, _)| id)
            .collect::<BTreeSet<_>>();
            let part = match parts.parts.entry((hash, open)) {
                Entry::Occupied(part) => part.into_mut(),
                Entry::Vacant(entry) => {
                    let open = &entry.key().1;
                    let found = if open.is_empty() {
                        Found::Nothing
                    } else {
                        let mut world = captured_world(eval.world, &Default::default());
                        own.enter(&mut world);
                        match source.look_up(&child, open, eval, &mut world, labels) {
                            None => Found::Failed,
                            Some(()) => {
                                let session = if child.reads_space_members() {
                                    roster.session(labels)?
                                } else {
                                    eval.session
                                };
                                read_lookups(&child, open, eval, session, &mut world, labels);
                                Found::Context(world.into())
                            }
                        }
                    };
                    let contexts = parts.contexts.clone();
                    let part = SharedPart {
                        parts: SharedParts {
                            contexts: contexts.clone(),
                            ..Default::default()
                        },
                        found,
                    };
                    let kept = contexts.get();
                    if !matches!(part.found, Found::Context(_)) {
                        entry.insert(part)
                    } else if kept < SharedParts::MAX_CONTEXTS {
                        contexts.set(kept + 1);
                        entry.insert(part)
                    } else {
                        unshared.insert(part)
                    }
                }
            };
            looks_up = !matches!(part.found, Found::Nothing);
            let captured = (values, relations);
            let world = application(eval, (&part.found, own), &child, row.id, captured, labels);
            let Some(world) = world else {
                if matches!(site.target, SubPlanTarget::Reference { .. }) {
                    return Some(());
                }
                return None;
            };
            // A lookup that fails empties only its own part (LANG-92).
            if matches!(part.found, Found::Failed) {
                return Some(());
            }
            nested = &mut part.parts;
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
                child_host_instance,
                view,
                world,
                assets,
            )
        }
        _ => return None,
    };
    let own_labels = context.is_some();
    let (labels, session, display) = match &mut context {
        Some((dictionary, reader, ceiling)) => (dictionary, &*reader, &*ceiling),
        None => (&mut *labels, eval.session, display),
    };
    let own;
    let roster = if own_labels {
        own = roster.unread();
        &own
    } else {
        roster
    };
    let verified = assets.entries.get(&hash)?.installed.verified();
    if verified.reads_membership() {
        source.membership();
    }
    // The session of an instance with labels of its own already has the members.
    let session = if verified.reads_space_members() && !own_labels {
        roster.session(labels)?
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
    let has_local = projected::has_local_child(&verified, &|h| {
        assets
            .entries
            .get(&h)
            .map(|a| a.installed.verified().executable())
    });
    let mut image = match cached.map_or_else(
        || window(&child, &sub, display, labels, has_local),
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
    source.release(&verified, &mut image);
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
        (root_instance, host_instance),
        &trail,
        roster,
        nested,
    )
}

/// Reads each value that a query of a part takes from the lookups `open`, so that
/// no row has to read it again.
fn read_lookups(
    part: &VerifiedPlan,
    open: &BTreeSet<InputId>,
    page: &Evaluator,
    session: &commonfabric_core_exec::cfc::Session,
    world: &mut World,
    labels: &mut LabelDictionary,
) {
    let mut parameters = vec![];
    {
        let (bindings, authority) = Default::default();
        let eval = Evaluator::new(part, world, session, page.identity, &bindings, &authority);
        let eval = eval.as_view();
        let mut values = BTreeMap::new();
        for (&query, def) in &part.queries {
            for parameter in &def.parameters {
                let key = (query, parameter.id);
                let ParameterSource::Input { input } = parameter.source else {
                    continue;
                };
                if !open.contains(&input) || world.query_parameters.contains_key(&key) {
                    continue;
                }
                let ty = &part.types[parameter.ty.0 as usize];
                let optional = matches!(ty, TypeDef::Optional { .. });
                let value = values
                    .entry((input, optional))
                    .or_insert_with(|| eval.looked_up(input, optional, labels));
                parameters.push((key, value.clone()));
            }
        }
    }
    world.query_parameters.extend(parameters);
}

fn window(
    eval: &Evaluator,
    sub: &BrowserSubscription,
    display: &Clearance,
    labels: &mut LabelDictionary,
    has_local: bool,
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
        let packed = if has_local {
            views::pack(eval, display, id, &out, labels)?
        } else {
            views::pack_window(eval, display, id, &out, labels)?
        };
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

/// Gives a part the rows and values that `row` binds. A part that looks nothing
/// up has the context of its page.
fn application(
    eval: &Evaluator,
    (found, own): (&Found, &PartPolicies),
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
    for (&id, def) in &child.inputs {
        if values.contains_key(&id) || def.wish.is_some() || withheld.contains_key(&id) {
            continue;
        }
        if let Some(constant) = def.default {
            let commonfabric_core_ir::plan::Constant::Value { value, .. } =
                child.constants.get(constant.0 as usize)?
            else {
                return None;
            };
            values.insert(
                id,
                commonfabric_core_exec::eval::constant_datum(value, &labels.public()),
            );
        }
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
    let mut world = match found {
        Found::Context(context) => {
            let mut world = World::clone(context);
            capture_rows(eval.world, &relations, &mut world);
            world
        }
        Found::Nothing | Found::Failed => {
            let mut world = captured_world(eval.world, &relations);
            own.enter(&mut world);
            world
        }
    };
    world.query_parameters.extend(parameters);
    world.member_arrays.extend(arrays);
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

/// A mounted child inherits the authenticated context of `parent`, but none of
/// its policies, and of its rows only those of `relations`.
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
        policies: Default::default(),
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
        integrity: Default::default(),
    };
    capture_rows(parent, relations, &mut world);
    world
}

/// Copies row values and occurrence labels, and names the omitted rows, for the
/// relations that the bindings of a mounted child select.
fn capture_rows(
    parent: &World,
    relations: &std::collections::BTreeSet<RelationId>,
    world: &mut World,
) {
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

    fn release(&mut self, plan: &ExecutablePlan, image: &mut views::Image) {
        // Different child plans can use identical view and field numbers.
        self.read.release_links(
            plan,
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
    fn child_controls(
        &mut self,
        hash: PlanHash,
        host_instance: Id,
        child: &ExecutablePlan,
        labels: &mut LabelDictionary,
    ) -> BTreeMap<InputId, Datum> {
        let owner = child_owner(self.read.host, self.read.assets, hash, host_instance, child);
        self.demand.child_mounts.insert((owner, hash));
        if self.demand.child_controls.is_empty() && self.demand.pending_resumed_children.is_none() {
            return BTreeMap::new();
        }
        let inputs = child_session_inputs(
            self.read.host,
            self.read.assets,
            self.read.policy.instance,
            hash,
            child,
        );
        if let Some((batch, bytes)) = &self.demand.pending_resumed_children
            && let Some(pending) = commonfabric_core_abi::Core::session_inputs(
                bytes,
                &labels.public(),
                &Default::default(),
            )
        {
            for binding in inputs.values() {
                let Some(relation) = child.relations.get(&binding.relation) else {
                    continue;
                };
                if relation.scope != Scope::PerSession {
                    continue;
                }
                let Some(column) = relation.fields.get(&binding.field) else {
                    continue;
                };
                let key = commonfabric_core_exec::client::session_key(
                    owner,
                    binding.relation,
                    self.read.policy.partition,
                );
                if let Some(datum) = pending.get(&(key.clone(), binding.field))
                    && crate::resolve::valid_principals(datum)
                    && !client::refers_to_row(datum)
                    && client::valid_input(child, &column.ty, datum)
                    && let Ok(packed) = views::Field::pack(child, &column.ty, datum, labels)
                {
                    self.demand
                        .child_controls
                        .entry((key, binding.field))
                        .or_insert((*batch, packed));
                }
            }
        }
        restore_child_controls(
            &self.demand.child_controls,
            &inputs,
            owner,
            self.read.policy.partition,
            child,
            labels,
        )
    }
    fn places(&mut self) -> &mut Places {
        &mut self.places
    }
}

fn child_owner(
    host: &BrowserBindings,
    assets: &PlanAssets,
    hash: PlanHash,
    host_instance: Id,
    child: &ExecutablePlan,
) -> [u8; 32] {
    assets
        .installed_plan(hash)
        .and_then(|_| host.configured_state(child.header.lineage))
        .map_or(*host_instance.as_bytes(), |s| s.owner)
}

fn child_session_inputs(
    host: &BrowserBindings,
    assets: &PlanAssets,
    root_instance: [u8; 32],
    hash: PlanHash,
    child: &ExecutablePlan,
) -> BTreeMap<InputId, FieldUse> {
    let mut inputs = BTreeMap::new();
    for &[i, r, f] in &host.seed.inputs {
        let input = InputId(i);
        let binding = FieldUse {
            relation: RelationId(r),
            field: FieldId(f),
        };
        if child.inputs.contains_key(&input)
            && child
                .relations
                .get(&binding.relation)
                .is_some_and(|relation| relation.fields.contains_key(&binding.field))
        {
            inputs.insert(input, binding);
        }
    }
    if assets.installed_plan(hash).is_none()
        && child
            .relations
            .values()
            .any(|r| r.scope == Scope::PerSession)
        && let Some(lock) = host
            .installations
            .get(&root_instance)
            .and_then(|s| s.selection.directory.as_ref())
            .and_then(|d| d.lock.as_deref())
        && let Ok(text) = std::str::from_utf8(lock)
        && let Ok(lock) = commonfabric_core_compiler::PlanLock::parse(text)
    {
        let _ = super::cursor::session_inputs(child, &lock, &mut inputs);
    }
    inputs
}

fn restore_child_controls(
    controls: &BTreeMap<(commonfabric_core_exec::RowKey, FieldId), (u64, views::Field)>,
    inputs: &BTreeMap<InputId, FieldUse>,
    owner: [u8; 32],
    partition: u32,
    child: &ExecutablePlan,
    labels: &mut LabelDictionary,
) -> BTreeMap<InputId, Datum> {
    let mut values = BTreeMap::new();
    for (&input, binding) in inputs {
        let Some(relation) = child.relations.get(&binding.relation) else {
            continue;
        };
        if relation.scope != Scope::PerSession {
            continue;
        }
        let Some(column) = relation.fields.get(&binding.field) else {
            continue;
        };
        let key = commonfabric_core_exec::client::session_key(owner, binding.relation, partition);
        if let Some((_, packed)) = controls.get(&(key, binding.field))
            && let Ok(datum) = packed.restore(child, &column.ty, labels)
        {
            values.insert(input, datum);
        }
    }
    values
}

/// Locates a mounted server-projected child application and builds its full
/// evaluation `World` (including parent captured collections, bound parent
/// fields, and the viewer's active `child_controls`) so a server-side child
/// handler can run against the same data that its projected view sees.
#[allow(clippy::too_many_arguments)]
pub(super) fn child_world(
    host: &BrowserBindings,
    root_eval: &Evaluator,
    root_sub: &BrowserSubscription,
    root_policy: &BrowserPolicy,
    display: &Clearance,
    child_controls: &BTreeMap<(commonfabric_core_exec::RowKey, FieldId), (u64, views::Field)>,
    target_plan: PlanHash,
    target_host_instance: Option<Id>,
    labels: &mut LabelDictionary,
) -> Option<([u8; 32], World)> {
    let root_instance = Id::from_bytes(root_sub.instance.as_slice().try_into().ok()?);
    let image = window(root_eval, root_sub, display, labels, false).ok()?;
    find_child_world(
        host,
        root_eval,
        root_sub,
        root_policy,
        display,
        &image,
        (root_instance, root_instance),
        child_controls,
        target_plan,
        target_host_instance,
        labels,
        0,
    )
}

#[allow(clippy::too_many_arguments)]
fn find_child_world(
    host: &BrowserBindings,
    eval: &Evaluator,
    request: &BrowserSubscription,
    root_policy: &BrowserPolicy,
    display: &Clearance,
    image: &views::Image,
    (root_instance, parent_instance): (Id, Id),
    child_controls: &BTreeMap<(commonfabric_core_exec::RowKey, FieldId), (u64, views::Field)>,
    target_plan: PlanHash,
    target_host_instance: Option<Id>,
    labels: &mut LabelDictionary,
    depth: usize,
) -> Option<([u8; 32], World)> {
    if depth >= 16 || !has_slots(eval.plan()) {
        return None;
    }
    let owners = projected::owners(eval, request, display.clone(), image, labels).ok()?;
    let host_plan = eval.plan();
    for (template, row) in owners {
        let def = &host_plan.templates[&template];
        for node in projected::sites(&def.root) {
            let TemplateNode::Application { sub_plan, bindings } = node else {
                continue;
            };
            let site = &host_plan.sub_plans[sub_plan];
            let SubPlanTarget::Plan { hash } = site.target else {
                continue;
            };
            if projected::local_child(hash, &|h| {
                host.assets
                    .entries
                    .get(&h)
                    .map(|a| a.installed.verified().executable())
            }) {
                continue;
            }
            let Some(child_asset) = host.assets.entries.get(&hash) else {
                continue;
            };
            let child = child_asset.installed.verified();
            let mut captures = site.bindings.clone();
            captures.extend(bindings.clone());
            let Some((mut values, relations)) =
                captured(eval, &child, &row, &captures, BTreeMap::new(), labels)
            else {
                continue;
            };
            let child_host_instance = projected::projected_instance(
                root_instance,
                parent_instance.as_bytes(),
                site.site,
                matches!(site.mode, SubPlanMode::PerRow { .. }).then_some(row.id),
            );
            let owner = child_owner(
                host,
                &host.assets,
                hash,
                child_host_instance,
                child.executable(),
            );
            let inputs = child_session_inputs(
                host,
                &host.assets,
                root_policy.instance,
                hash,
                child.executable(),
            );
            for (input, datum) in restore_child_controls(
                child_controls,
                &inputs,
                owner,
                root_policy.partition,
                child.executable(),
                labels,
            ) {
                values.entry(input).or_insert(datum);
            }
            let space = request.space.as_slice().try_into().ok();
            let own = PartPolicies::new(&child, eval.session, space, labels);
            if values.values().any(|value| value.reason().is_some())
                || !meets_requirements(&child, own.floors(), &values, labels)
            {
                continue;
            }
            let Some(mut world) = application(
                eval,
                (&Found::Nothing, &own),
                &child,
                row.id,
                (values.clone(), relations.clone()),
                labels,
            ) else {
                continue;
            };
            if hash == target_plan && target_host_instance.is_none_or(|t| t == child_host_instance)
            {
                bind_child_handler_world(
                    &mut world,
                    eval.plan(),
                    eval.session,
                    &own,
                    child.executable(),
                    root_policy,
                    &inputs,
                    &captures,
                    &relations,
                    &values,
                    owner,
                    child_host_instance,
                    labels,
                )?;
                return Some((owner, world));
            }
            if has_slots(child.executable())
                && let Some(view) = web_view(&child).or(child.interface.delegate_mount)
            {
                let bindings = Default::default();
                let authority = Default::default();
                let child_eval = Evaluator::new(
                    &child,
                    &world,
                    eval.session,
                    eval.identity,
                    &bindings,
                    &authority,
                );
                let child_sub = BrowserSubscription {
                    id: request.id,
                    space: request.space.clone(),
                    instance: request.instance.clone(),
                    plan: hash,
                    view,
                    params: vec![],
                    window: Default::default(),
                };
                if let Ok(child_image) = window(&child_eval, &child_sub, display, labels, false)
                    && let Some(found) = find_child_world(
                        host,
                        &child_eval,
                        &child_sub,
                        root_policy,
                        display,
                        &child_image,
                        (root_instance, child_host_instance),
                        child_controls,
                        target_plan,
                        target_host_instance,
                        labels,
                        depth + 1,
                    )
                {
                    return Some(found);
                }
            }
        }
    }
    None
}

#[allow(clippy::too_many_arguments)]
fn bind_child_handler_world(
    world: &mut World,
    parent_plan: &ExecutablePlan,
    session: &commonfabric_core_exec::cfc::Session,
    own: &PartPolicies,
    child: &ExecutablePlan,
    root_policy: &BrowserPolicy,
    inputs: &BTreeMap<InputId, FieldUse>,
    captures: &BTreeMap<InputId, commonfabric_core_ir::plan::Binding>,
    captured_relations: &BTreeSet<RelationId>,
    values: &BTreeMap<InputId, Datum>,
    owner: [u8; 32],
    child_host_instance: Id,
    labels: &mut LabelDictionary,
) -> Option<()> {
    use commonfabric_core_exec::Row;
    use commonfabric_core_ir::plan::{Constant, RefKind, TypeDef};
    let mut resolved = World::default();
    let mut evidence = root_policy.clone();
    evidence
        .bindings
        .retain(|id, _| parent_plan.policies.get(id) == child.policies.get(id));
    evidence.floors = session.floors(child).ok()?;
    commonfabric_core_exec::cfc::resolve(
        child,
        &evidence,
        &Default::default(),
        labels,
        &mut resolved,
    )
    .ok()?;
    world.destinations = resolved.destinations;
    own.enter(world);
    for (&rel, label) in &resolved.existence {
        if !captured_relations.contains(&rel) {
            world.existence.insert(rel, label.clone());
            if let Some(ceiling) = resolved.existence_ceilings.get(&rel) {
                world.existence_ceilings.insert(rel, ceiling.clone());
            } else {
                world.existence_ceilings.remove(&rel);
            }
        } else {
            world.existence.entry(rel).or_insert_with(|| label.clone());
        }
    }
    for (&key, label) in &resolved.field_labels {
        if !captured_relations.contains(&key.0) {
            world.field_labels.insert(key, label.clone());
        } else {
            world
                .field_labels
                .entry(key)
                .or_insert_with(|| label.clone());
        }
    }
    for (&input, binding) in captures {
        if let commonfabric_core_ir::plan::Binding::Collection { relation } = *binding {
            world.inputs.insert(
                input,
                (
                    commonfabric_core_exec::RowKey {
                        relation,
                        id: child_host_instance,
                    },
                    FieldId(0),
                ),
            );
        }
    }
    let writable_relation = |hint: Option<RelationId>, row_type, field: FieldId| {
        if let Some(rel_id) = hint
            && child
                .relations
                .get(&rel_id)
                .is_some_and(|r| r.row_type == row_type && r.fields.contains_key(&field))
        {
            return Some(rel_id);
        }
        let mut matches = child
            .relations
            .iter()
            .filter(|(_, r)| r.row_type == row_type && r.fields.contains_key(&field));
        let (&rel_id, _) = matches.next()?;
        matches.next().is_none().then_some(rel_id)
    };
    let bound_for = |input: InputId, field: &FieldUse| -> Option<&Datum> {
        values.get(&input).or_else(|| {
            inputs.iter().find_map(|(&other, other_field)| {
                (other != input && other_field == field)
                    .then(|| values.get(&other))
                    .flatten()
            })
        })
    };
    for (&input, field) in inputs {
        let Some(declared) = child.inputs.get(&input) else {
            continue;
        };
        let (target_rel, target_field) = match child.types.get(declared.ty.0 as usize) {
            Some(TypeDef::Reference {
                kind: RefKind::Writable { row_type, field: f },
            }) => {
                let Some(rel_id) = writable_relation(Some(field.relation), *row_type, *f) else {
                    continue;
                };
                (rel_id, *f)
            }
            _ => (field.relation, field.field),
        };
        let Some(def) = child.relations.get(&target_rel) else {
            continue;
        };
        let Some(column) = def.fields.get(&target_field) else {
            continue;
        };
        let bound = bound_for(input, field);
        if bound.is_none() && def.scope != Scope::PerSession {
            continue;
        }
        let row =
            commonfabric_core_exec::client::session_key(owner, target_rel, root_policy.partition);
        if !world.rows.contains_key(&row) {
            let existence = world.existence.get(&target_rel)?.clone();
            world.rows.insert(
                row.clone(),
                Row {
                    existence,
                    fields: Default::default(),
                },
            );
        }
        let entry = world.rows.get_mut(&row)?;
        if let Some(value) = bound {
            entry.fields.insert(target_field, value.clone());
        } else if let Some(c) = column.default
            && let Some(Constant::Value { value, .. }) = child.constants.get(c.0 as usize)
            && let Some(label) = world.field_labels.get(&(target_rel, target_field))
        {
            entry.fields.insert(
                target_field,
                commonfabric_core_exec::eval::constant_datum(value, label),
            );
        }
        world
            .partitions
            .insert(row.clone(), root_policy.partition.to_le_bytes().to_vec());
        world.inputs.insert(input, (row, target_field));
    }
    for (&input, value) in values {
        if world.inputs.contains_key(&input) {
            continue;
        }
        let Some(declared) = child.inputs.get(&input) else {
            continue;
        };
        let Some(TypeDef::Reference {
            kind: RefKind::Writable { row_type, field: f },
        }) = child.types.get(declared.ty.0 as usize)
        else {
            continue;
        };
        let Some(target_rel) = writable_relation(None, *row_type, *f) else {
            continue;
        };
        let row =
            commonfabric_core_exec::client::session_key(owner, target_rel, root_policy.partition);
        if !world.rows.contains_key(&row) {
            let Some(existence) = world.existence.get(&target_rel).cloned() else {
                continue;
            };
            world.rows.insert(
                row.clone(),
                Row {
                    existence,
                    fields: Default::default(),
                },
            );
        }
        if let Some(entry) = world.rows.get_mut(&row) {
            entry.fields.insert(*f, value.clone());
            world
                .partitions
                .insert(row.clone(), root_policy.partition.to_le_bytes().to_vec());
            world.inputs.insert(input, (row, *f));
        }
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use commonfabric_core_compiler::PlanLock;
    use commonfabric_core_exec::{Refusal, Row, RowKey, cfc::Session, wish::Root};
    use commonfabric_core_kernel::{MemoPosition, make_principal};
    use commonfabric_core_store::schema::Value as Stored;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// The root of a space that offers a title. Counts how often it is read.
    struct Offer {
        assets: Arc<PlanAssets>,
        identity: SpaceIdentity,
        reads: AtomicUsize,
    }

    impl Root for Offer {
        fn plan(&self) -> VerifiedPlan<'_> {
            let (_, asset) = self.assets.roots().next().unwrap();
            asset.installed.verified()
        }

        fn identity(&self) -> &SpaceIdentity {
            &self.identity
        }

        fn materialize(&self, _: u64, labels: &mut LabelDictionary) -> Result<World, Refusal> {
            self.reads.fetch_add(1, Ordering::Relaxed);
            Ok(public_world(&self.plan(), labels))
        }
    }

    /// Supplies the parts of a page.
    struct Host {
        assets: Arc<PlanAssets>,
        /// Without a root, every lookup fails.
        root: Option<Arc<Offer>>,
        lookups: usize,
        places: Places,
    }

    impl Source for Host {
        fn assets(&mut self, _: PlanHash) -> Option<Arc<PlanAssets>> {
            Some(self.assets.clone())
        }

        fn member(&mut self, _: Id, _: &mut LabelDictionary, _: &Trail) -> Option<Member> {
            None
        }

        fn program(&mut self, _: [u8; 32], _: SubPlanUseId) -> Option<([u8; 32], Program)> {
            None
        }

        fn look_up(
            &mut self,
            _: &VerifiedPlan,
            _: &BTreeSet<InputId>,
            _: &Evaluator,
            world: &mut World,
            _: &mut LabelDictionary,
        ) -> Option<()> {
            self.lookups += 1;
            let space = [2; 32];
            world.wishes.reset(space);
            world.wishes.designate(space, self.root.clone()?);
            Some(())
        }

        fn observe(&mut self, _: [u8; 32]) {}

        fn expires(&mut self, _: &ExecutablePlan, _: ViewId) {}

        fn release(&mut self, _: &ExecutablePlan, _: &mut views::Image) {}

        fn deliver(&mut self, _: &PlanAssets, _: Id, _: PlanHash, _: bool) -> Option<()> {
            Some(())
        }

        fn places(&mut self) -> &mut Places {
            &mut self.places
        }
    }

    /// The snapshot of an instance without rows, which everyone may read.
    fn public_world(plan: &ExecutablePlan, labels: &LabelDictionary) -> World {
        let mut world = World::default();
        for (&id, relation) in &plan.relations {
            world.existence.insert(id, labels.public());
            for &field in relation.fields.keys() {
                world.field_labels.insert((id, field), labels.public());
            }
        }
        world
    }

    fn compiled(source: &str) -> (Arc<PlanAssets>, PlanLock) {
        let (_, plan) = crate::directory::remote::tests::compile(source);
        let dir = tempfile::tempdir().unwrap();
        let parts = plan.links.iter().map(|l| (l.plan_hash, &l.plan_bytes));
        for (hash, bytes) in parts.chain([(plan.plan_hash, &plan.plan_bytes)]) {
            let name = format!("{}.plan", crate::auth::hex(&hash));
            std::fs::write(dir.path().join(name), bytes).unwrap();
        }
        let assets = PlanAssets::catalog(dir.path(), PlanHash(plan.plan_hash), &[]).unwrap();
        (Arc::new(assets), plan.updated_lock)
    }

    /// The texts that a mounted part shows, sorted.
    fn texts(mount: &views::Mount) -> Vec<String> {
        let edits = mount.changes.values().flatten();
        let fields = edits.filter_map(|edit| match edit {
            views::Edit::Update { fields, .. } => Some(fields),
            _ => None,
        });
        let values = fields.flat_map(|fields| fields.values().flatten());
        let texts = values.filter_map(|field| match &field.value {
            Some(Stored::Text(text)) => Some(String::from_utf8(text.clone()).unwrap()),
            _ => None,
        });
        let mut texts: Vec<_> = texts.collect();
        texts.sort();
        texts
    }

    /// Composes a page that shows a list of `rows` rows. Its space has a root
    /// that offers the title "Ada", or none.
    fn composed(source: &str, rows: u8, has_root: bool) -> Host {
        const OFFERS: &str = r#"
import {pattern,type PatternState} from "@commonfabric/pattern-language";
export const Offer = pattern((_s:PatternState<{}>)=>({title:"Ada"}));
"#;
        let (assets, lock) = compiled(source);
        let page = assets.roots().next().unwrap().1.installed.verified();
        let texts = lock.fields.values().filter_map(|f| f.active.get("text"));
        let texts: BTreeSet<_> = texts.map(|&id| FieldId(id)).collect();
        let mut fields = page
            .relations
            .iter()
            .flat_map(|(&id, r)| r.fields.keys().map(move |&field| (id, field)));
        let (relation, text) = fields.find(|(_, field)| texts.contains(field)).unwrap();
        let mut labels = LabelDictionary::new();
        let public = labels.public();
        let mut world = public_world(&page, &labels);
        for n in 0..rows {
            let id = Id::from_bytes([n + 1; 32]);
            let value = Datum::new(
                Value::Text(format!("row {n}").as_str().into()),
                public.clone(),
            );
            let row = Row {
                existence: public.clone(),
                fields: [(text, value)].into(),
            };
            let key = RowKey { relation, id };
            world
                .row_order
                .insert(key.clone(), (n.into(), public.clone()));
            world.rows.insert(key, row);
        }
        let facts = [Atom::User("viewer".into())];
        let display = Clearance::new(&make_principal(0, &facts), &[], MemoPosition::default());
        let session =
            Session::authenticated("viewer".into(), public, display.clone(), vec![], vec![], 0);
        let identity = SpaceIdentity::new(&[2; 32]);
        let (bindings, authority) = Default::default();
        let eval = Evaluator::new(&page, &world, &session, &identity, &bindings, &authority);
        let request = BrowserSubscription {
            id: 1,
            space: vec![2; 32],
            instance: vec![3; 32],
            plan: page.hash(),
            view: ViewId(lock.views.active["entry#Page.[UI]"]),
            params: vec![],
            window: Default::default(),
        };
        let image = window(&eval, &request, &display, &mut labels, false).unwrap();
        let root = has_root.then(|| {
            Arc::new(Offer {
                assets: compiled(OFFERS).0,
                identity: SpaceIdentity::new(&[4; 32]),
                reads: Default::default(),
            })
        });
        let mut host = Host {
            assets: assets.clone(),
            root,
            lookups: 0,
            places: Default::default(),
        };
        let collected = collect(
            &mut host,
            &eval,
            &request,
            &display,
            &image,
            &mut labels,
            &Roster::new(&|_| None),
        );
        assert!(collected.is_some());
        host
    }

    #[test]
    fn the_rows_of_a_page_share_what_their_parts_look_up() {
        const PAGE: &str = r#"
import {pattern,UI,type PatternState,type Default,type Wish} from "@commonfabric/pattern-language";
type Name = {name?:Wish<string,"space","title">};
const Inner = pattern((s:PatternState<Name>)=>({[UI]:<b>{s.name ?? "nobody"}</b>}));
const Row = pattern((s:PatternState<Name & {text:string}>)=>({
    [UI]:<li>{s.text}<i>{s.name ?? "nobody"}</i><Inner/></li>
}));
const Plain = pattern((s:PatternState<{text:string}>)=>({[UI]:<li>{s.text}<Inner/></li>}));
export const Page = pattern((s:PatternState<{rows:Default<{text:string}[],[]>}>)=>({
    [UI]:<ul>{s.rows.map(row=><p><Row text={row.text}/><Plain text={row.text}/></p>)}
        <Row text="last" name="Grace"/></ul>
}));
"#;
        for (rows, has_root) in [(1, true), (3, true), (3, false)] {
            let host = composed(PAGE, rows, has_root);
            let mut shown: Vec<_> = host.places.mounts.iter().map(texts).collect();
            shown.sort();
            // A failed lookup leaves out the part that needs it.
            let mut expected = vec![vec!["Grace".into(), "last".into()]];
            for row in (0..rows).map(|n| format!("row {n}")) {
                expected.push(vec![row.clone()]);
                if has_root {
                    expected.extend([vec!["Ada".into(), row], vec!["Ada".into()]]);
                    expected.push(vec!["Ada".into()]);
                }
            }
            if has_root {
                expected.push(vec!["Ada".into()]);
            }
            expected.sort();
            assert_eq!(shown, expected);
            // One lookup for the part of a row, and one for `Inner` in each of
            // the three parts that contain it.
            let reads = host.root.map(|root| root.reads.load(Ordering::Relaxed));
            let expected = if has_root { (4, Some(4)) } else { (3, None) };
            assert_eq!((host.lookups, reads), expected, "{rows} rows");
        }
    }

    #[test]
    fn a_page_keeps_what_a_limited_number_of_parts_look_up() {
        let count = SharedParts::MAX_CONTEXTS + 2;
        let mut source = String::from(
            r#"
import {pattern,UI,type PatternState,type Default,type Wish} from "@commonfabric/pattern-language";
type Named = {text:string;name?:Wish<string,"space","title">};
"#,
        );
        let mut content = String::new();
        for n in 0..count {
            source += &format!(
                "const P{n} = pattern((s:PatternState<Named>)=>({{[UI]:<b>{{s.text}}{{s.name}}{n}</b>}}));\n"
            );
            content += &format!("<P{n} text={{row.text}}/>");
        }
        source += &format!(
            "export const Page = pattern((s:PatternState<{{rows:Default<{{text:string}}[],[]>}}>)=>({{\
             [UI]:<ul>{{s.rows.map(row=><li>{content}</li>)}}</ul>}}));"
        );
        let host = composed(&source, 3, true);
        let named = |mount: &&views::Mount| texts(mount).contains(&"Ada".to_owned());
        assert_eq!(host.places.mounts.iter().filter(named).count(), 3 * count);
        // The two parts beyond the limit look the name up in every row.
        assert_eq!(host.lookups, SharedParts::MAX_CONTEXTS + 2 * 3);
    }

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
