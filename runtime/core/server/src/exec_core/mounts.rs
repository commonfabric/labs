//! Recursively evaluates only the child windows selected by a checked
//! subscription. Each child's captures, sinks and links use its own plan.

use super::*;
use crate::{
    directory::application::{Program, Trail},
    exec_core::{
        composition::projected_member,
        embedded::{self, Selection},
    },
    http::web_view,
    protocol::Choice,
};
use commonfabric_core_compiler::PlanLock;
use commonfabric_core_exec::{
    Datum, Reference, Refusal, VerifiedPlan, World,
    cfc::{PartPolicies, Session, meets_requirements},
    client::projected::{self, Owner},
    eval::{OutputRow, left_out},
};
use commonfabric_core_kernel::{Clearance, LabelDictionary};
use commonfabric_core_store::instances::ExternalInstance;
use std::{
    borrow::Cow,
    cell::{Cell, OnceCell},
    collections::btree_map::Entry,
    rc::Rc,
};

/// The view of `part` that a page of `host` draws at `place`, if it draws one.
pub(super) fn drawn_view(
    host: &VerifiedPlan,
    place: SubPlanUseId,
    part: &VerifiedPlan,
) -> Option<ViewId> {
    if host.interface.ref_outputs.contains_key(&place) {
        return Some(host.slot_output(place, part)?.0);
    }
    web_view(part).or(part.interface.delegate_mount)
}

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
    /// Browsers without `failed-parts` understand an undrawn sub-pattern
    /// only at the depth limit (XSPACE-59).
    pub names_parts: bool,
    /// Windows made, and places that could not be drawn.
    made: usize,
    /// The sub-patterns that the log already names.
    reported: BTreeSet<(PlanHash, SubPlanUseId)>,
}

impl Places {
    pub(crate) fn naming_parts(names_parts: bool) -> Self {
        Self {
            names_parts,
            ..Self::default()
        }
    }

    /// Whether the subscription has used all the places that it can draw.
    fn full(&self) -> bool {
        self.made >= MAX_WINDOWS
    }

    /// Adds a window and returns the ordinal that its own slots name.
    fn push(&mut self, mount: views::Mount) -> Option<u32> {
        if self.full() {
            return None;
        }
        self.made += 1;
        self.mounts.push(mount);
        Some(self.mounts.len() as u32)
    }

    /// Leaves a slot without a window.
    fn leave(&mut self, place: views::Undrawn) {
        if self.undrawn.len() < MAX_WINDOWS {
            self.undrawn.push(place);
        }
    }

    /// Replaces what `policy` shows. A read without places clears both lists.
    pub fn deliver(places: Option<Self>, policy: &mut BrowserPolicy) {
        (policy.mounts, policy.undrawn) = match places {
            Some(places) => (Some(places.mounts), places.undrawn),
            None => (None, vec![]),
        };
    }
}

/// The parts of one page by plan and by the wishes that the page leaves open. A
/// lookup depends on nothing that a page binds, so all rows of a list share what
/// their part looks up. An instance that only the parts read is projected once for
/// all of them.
#[derive(Default)]
pub(crate) struct SharedParts {
    parent: Option<part_state::Place>,
    /// A referenced program supplies the lock for all its nested parts.
    program: Option<Arc<Program>>,
    parts: BTreeMap<(PlanHash, BTreeSet<InputId>), SharedPart>,
    policies: BTreeMap<PlanHash, PartPolicies>,
    fields: BTreeMap<PlanHash, BTreeMap<InputId, FieldUse>>,
    /// The session fields of each sub-pattern in the page's bundle.
    session: BTreeMap<PlanHash, BTreeMap<InputId, FieldUse>>,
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
    /// The contexts that also have instances which `found` lacks, by those
    /// instances. Each row copies its context, so no context has the instances of
    /// other rows.
    with_instances: BTreeMap<Handles, Found>,
    /// The parts of this part.
    parts: SharedParts,
}

/// The result of what a part looks up.
enum Found {
    /// The page has every value that the part reads.
    Nothing,
    Failed,
    /// The context of the part, without the rows and values that its page binds.
    Context(Box<World>),
}

/// Supplies authenticated provider state and destination checks at one cut.
pub(crate) trait Source {
    fn reader(&self) -> Option<PrincipalId> {
        None
    }

    fn field(
        &mut self,
        _at: &part_state::Address,
        _scope: Scope,
        _field: &FieldUse,
    ) -> Option<Option<(Stored, FactoredLabel)>> {
        None
    }
    fn restore_part_text(
        &mut self,
        _world: &mut commonfabric_core_exec::World,
        _plan: &ExecutablePlan,
        _field: commonfabric_core_store::sequencer::text::Field,
        _labels: &mut commonfabric_core_kernel::LabelDictionary,
    ) -> Option<()> {
        None
    }
    fn checked_owners(&mut self) -> Option<Vec<Owner>> {
        None
    }
    /// Whether the page opens the instances that it names itself, so that the
    /// server delivers their addresses and draws none of them.
    fn opens_parts(&self) -> bool;
    /// Who may know what made a page show the instance of this subscription.
    fn choice(&self, subscription: u32) -> Choice;
    /// Whether the server draws the sub-patterns of the page.
    fn draws_applications(&self) -> bool;
    /// The lock naming the fields of the sub-patterns of this instance.
    fn session_lock(&mut self, _id: [u8; 32]) -> Option<PlanLock> {
        None
    }
    /// A referenced declaration and its nested parts use the lock of
    /// their source. The page supplies the lock for its own declarations.
    fn part_lock<'a>(
        &mut self,
        program: Option<&'a Program>,
        instance: &[u8],
    ) -> Option<Cow<'a, PlanLock>> {
        match program {
            Some(program) => Some(Cow::Borrowed(program.declaration().lock)),
            None => self.session_lock(instance.try_into().ok()?).map(Cow::Owned),
        }
    }
    /// The address of an instance, wherever it is stored.
    fn part(&mut self, id: Id) -> Option<String>;
    /// Those who can see that a person opened `id`. `None` means nobody.
    fn watchers(&mut self, id: Id) -> Option<Label>;
    fn leaves(&mut self) -> Option<(&Leaves, &mut Leaves)> {
        None
    }
    fn assets(&mut self, hash: PlanHash) -> Option<Arc<PlanAssets>>;
    fn member(&mut self, id: Id, labels: &mut LabelDictionary, trail: &Trail) -> Option<Member>;
    /// Finds the program of the pattern that a reference names. The world of the
    /// instance `id` knows the reference by `number`.
    fn program(&mut self, id: [u8; 32], number: SubPlanUseId) -> Option<Arc<Program>>;
    /// Supplies the wishes `open` of a part, which its page does not bind, and
    /// projects `instances`, which its page does not read. One without a value does
    /// not fail the page.
    #[allow(clippy::too_many_arguments)]
    fn look_up(
        &mut self,
        part: &VerifiedPlan,
        open: &BTreeSet<InputId>,
        instances: &Handles,
        page: &Evaluator,
        world: &mut World,
        labels: &mut LabelDictionary,
        trail: &Trail,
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
    fn places(&mut self) -> &mut Places;
    /// Whether the viewer's page can show why a list has no rows.
    fn list_reasons(&self) -> bool;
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

/// Collects the windows of every slot and the addresses the page opens itself.
/// An instance or a sub-pattern that cannot be drawn leaves its slot empty.
#[allow(clippy::too_many_arguments)]
pub(crate) fn collect(
    source: &mut impl Source,
    eval: &Evaluator,
    request: &BrowserSubscription,
    display: &Clearance,
    image: &views::Image,
    labels: &mut LabelDictionary,
    roster: &Roster,
) -> Option<views::PartAddresses> {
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
        roster,
        &mut Default::default(),
        &Selection::of_page(source.choice(request.id)),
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
    trail: &Trail,
    roster: &Roster,
    parts: &mut SharedParts,
    selection: &Selection,
) -> Option<views::PartAddresses> {
    let host = eval.plan();
    let mut addresses = views::PartAddresses::default();
    if !has_slots(host) {
        return Some(addresses);
    }
    let owners = match source.checked_owners() {
        Some(owners) => owners,
        None => projected::owners(eval, request, display.clone(), image, labels).ok()?,
    };
    let mut paths = BTreeMap::new();
    for owner in owners {
        let (template, row) = (owner.template, &owner.row);
        let selection = if source.opens_parts() {
            let path = paths.entry(template).or_insert_with(|| {
                crate::directory::application::review_path(host, request.view, template)
                    .map_or_else(|| image.keys().map(|k| k.0).collect(), |(_, views)| views)
            });
            selection.within(host, &owner, path, image, labels)
        } else {
            Default::default()
        };
        let def = &host.templates[&template];
        for (slot, node) in projected::sites(&def.root).into_iter().enumerate() {
            match node {
                TemplateNode::MemberView { member, .. } if source.opens_parts() => {
                    let field = def.holes[member].field;
                    let value = row.field(field).ok()?;
                    if let Some(part) = part(source, value, selection.clone(), labels) {
                        addresses.insert((def.view, row.id, field), part);
                    }
                    continue;
                }
                TemplateNode::Application { .. } if !source.draws_applications() => continue,
                _ => {}
            }
            let places = source.places();
            let (mounts, undrawn) = (places.mounts.len(), places.undrawn.len());
            let mut failure = Failure::new("mount", Refusal::Missing);
            // A part that fails can cost as much as one that is drawn.
            if !places.full()
                && mount(
                    source,
                    eval,
                    request,
                    display,
                    labels,
                    parent,
                    (&owner, slot),
                    node,
                    trail,
                    roster,
                    parts,
                    &selection,
                    &mut failure,
                    None,
                )
                .is_some()
            {
                continue;
            }
            let places = source.places();
            places.made += 1;
            places.mounts.truncate(mounts);
            places.undrawn.truncate(undrawn);
            if let TemplateNode::Application { sub_plan, .. } = node
                && places.reported.insert((host.hash(), *sub_plan))
            {
                let (plan, view) = (Some(host.hash()), Some(request.view));
                report(plan, view, "part", "mount", &failure);
            }
            let named = match node {
                // An output that the page reads as a value shows nothing, as
                // any value that is not available (LANG-92).
                TemplateNode::Application { sub_plan, .. } => {
                    places.names_parts && !host.interface.ref_outputs.contains_key(sub_plan)
                }
                _ => true,
            };
            if named {
                places.leave(views::Undrawn {
                    parent,
                    template,
                    row: row.id,
                    slot: slot as u32,
                });
            }
        }
    }
    Some(addresses)
}

/// Resolves the address of the instance that `value` names. An absent value has
/// none.
fn part(
    source: &mut impl Source,
    value: &Datum,
    mut selection: Selection,
    labels: &LabelDictionary,
) -> Option<views::PartAddress> {
    let id = projected::member(value)?;
    let address = source.part(id)?;
    selection.chosen(value, labels);
    Some(views::PartAddress {
        opening: selection.opening(|| source.watchers(id)),
        address,
    })
}

/// The same inputs and output that a delivery gives an applied pattern.
pub(crate) struct Applied {
    place: Option<part_state::Place>,
    pub state: part_state::Rows,
    pub inputs: BTreeMap<InputId, Datum>,
    pub plan: Arc<crate::plans::verified::PlanAsset>,
    pub request: BrowserSubscription,
    pub image: views::Image,
    pub session: Session,
    pub world: World,
}

/// Follows only applications on the path of the pressed control. Each step
/// has to name a row present in the view of the previous step. `computes` says
/// whether the browser can compute views.
#[allow(clippy::too_many_arguments)]
pub(crate) fn review_path(
    source: &mut impl Source,
    eval: &Evaluator,
    request: &BrowserSubscription,
    display: &Clearance,
    image: &views::Image,
    labels: &mut LabelDictionary,
    roster: &Roster,
    path: &[commonfabric_core_protocol::place::Step],
    computes: bool,
) -> Option<Applied> {
    let mut trail = Trail::new(request.instance.as_slice().try_into().ok()?);
    let mut applied: Option<Applied> = None;
    for step in path {
        let (bindings, authority) = Default::default();
        let verified;
        let child;
        let (page, request, image) = if let Some(part) = &applied {
            verified = part.plan.verified();
            child = Evaluator::new(
                &verified,
                &part.world,
                &part.session,
                eval.identity,
                &bindings,
                &authority,
            );
            (&child, &part.request, &part.image)
        } else {
            (eval, request, image)
        };
        let template = TemplateId(step.template);
        // A browser that computed the one row of the page's own view gave it
        // another identifier (CLIENT-46).
        let view = page.plan().templates.get(&template)?.view;
        let only =
            computes && view == request.view && client::views::single_summary(page.plan(), view);
        let mut owners = projected::owners(page, request, display.clone(), image, labels)
            .ok()?
            .into_iter()
            .filter(|owner| {
                owner.template == template && (only || owner.row.id.as_bytes() == &step.row)
            });
        let owner = owners.next()?;
        if owners.next().is_some() {
            return None;
        }
        let slot = step.slot as usize;
        let node = *projected::sites(&page.plan().templates.get(&template)?.root).get(slot)?;
        if !matches!(node, TemplateNode::Application { .. }) {
            return None;
        }
        let mut found = None;
        let mut parts = SharedParts {
            parent: applied.as_ref().and_then(|part| part.place.clone()),
            ..Default::default()
        };
        mount(
            source,
            page,
            request,
            display,
            labels,
            0,
            (&owner, slot),
            node,
            &trail,
            roster,
            &mut parts,
            &Selection::default(),
            &mut Failure::new("mount", Refusal::Missing),
            Some(&mut found),
        )?;
        let mut part = found?;
        if let Some(parent) = applied {
            part.state.extend(parent.state);
        }
        applied = Some(part);
        trail = trail.application()?;
    }
    applied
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
    (owner, slot): (&Owner, usize),
    node: &TemplateNode,
    trail: &Trail,
    roster: &Roster,
    parts: &mut SharedParts,
    selection: &Selection,
    failure: &mut Failure,
    review: Option<&mut Option<Applied>>,
) -> Option<()> {
    let host = eval.plan();
    let mut inputs = BTreeMap::new();
    let (template, row) = (owner.template, &owner.row);
    let mut place = None;
    let mut state = part_state::Rows::new();
    let mut selection = Cow::Borrowed(selection);
    let def = &host.templates[&template];
    let mut context = None;
    let next;
    let mut looks_up = false;
    let mut member_parts = SharedParts::default();
    let mut unshared = None;
    let nested;
    let (hash, instance, view, world, assets) = match node {
        TemplateNode::MemberView {
            member,
            interface,
            view,
        } => {
            let value = row.field(def.holes[member].field).ok()?;
            if value.reason().is_some() {
                return Some(());
            }
            if *value.value == Value::Undefined {
                // Only an optional reference can be absent. The person may not
                // read any other, and its place says that it shows nothing.
                let ty = host.types.get(def.holes[member].ty.0 as usize)?;
                return matches!(ty, TypeDef::Optional { .. }).then_some(());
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
            // The view of an instance reads nothing through the page's interface,
            // which can ask for more than the instance gives.
            if !query.parameters.is_empty() {
                return None;
            }
            if query.name.current.index_key() != b"[UI]" {
                return None;
            }
            let view = web_view(&provider).or(provider.interface.delegate_mount)?;
            nested = &mut member_parts;
            (hash, id, view, member.world, assets)
        }
        TemplateNode::Application { sub_plan, bindings } => {
            let site = &host.sub_plans[sub_plan];
            let mut captures = site.bindings.clone();
            captures.extend(bindings.clone());
            let mut configured = BTreeMap::new();
            let mut choice = None;
            let (hash, program) = match site.target {
                SubPlanTarget::Plan { hash } => (hash, parts.program.clone()),
                SubPlanTarget::Reference { interface } => {
                    let commonfabric_core_ir::plan::Binding::Column { field } =
                        host.interface.ref_sites[sub_plan]
                    else {
                        return None;
                    };
                    let value = row.field(field).ok()?;
                    choice = Some(value);
                    if source.opens_parts() {
                        selection.to_mut().chosen(value, labels);
                    }
                    let value = match &*value.value {
                        Value::Some(v) => v,
                        _ => value,
                    };
                    let Value::Reference(Reference::Pattern { use_id, .. }) = &*value.value else {
                        return Some(());
                    };
                    let Some(program) =
                        source.program(request.instance.as_slice().try_into().ok()?, *use_id)
                    else {
                        return Some(());
                    };
                    let pattern = program.declaration();
                    if !host.accepts_slot(interface, &pattern.plan) {
                        return Some(());
                    }
                    let mut mapped = BTreeMap::new();
                    for (id, binding) in &captures {
                        let Ok(input) = pattern.contract_input(ExportFieldId(id.0)) else {
                            return Some(());
                        };
                        mapped.insert(input, binding.clone());
                    }
                    captures = mapped;
                    if let Some(v) = eval.world.configured.get(&(interface, *use_id))
                        && let Value::Reference(Reference::Pattern { bindings, .. }) = &*v.value
                    {
                        for (id, value) in bindings {
                            let Ok(input) = pattern.contract_input(ExportFieldId(id.0)) else {
                                return Some(());
                            };
                            configured.insert(input, value.clone());
                        }
                    }
                    (pattern.plan.hash(), Some(program))
                }
            };
            let assets = source.assets(if matches!(site.target, SubPlanTarget::Plan { .. }) {
                host.hash()
            } else {
                hash
            })?;
            let child = assets.entries.get(&hash)?.installed.verified();
            let Some(view) = drawn_view(host, *sub_plan, &child) else {
                // A place that needs an output which the part lacks has failed.
                let output = host.interface.ref_outputs.contains_key(sub_plan);
                return (!output).then_some(());
            };
            let (mut values, relations) =
                captured(eval, &child, row, &captures, configured, labels)?;
            // A position whose child has a failed input shows nothing (LANG-92).
            // A value below what the child requires is one (LABEL-92).
            let own = match parts.policies.entry(hash) {
                Entry::Occupied(entry) => entry.into_mut(),
                Entry::Vacant(entry) => {
                    let space = request.space.as_slice().try_into().ok();
                    entry.insert(PartPolicies::new(&child, eval.session, space, labels))
                }
            };
            let mut kept = Default::default();
            if source.reader().is_some() {
                let instance = request.instance.as_slice().try_into().ok()?;
                place = Some(part_state::Place::at(
                    parts.parent.as_ref(),
                    instance,
                    host.header.lineage,
                    site,
                    owner,
                    choice.map(|value| (child.header.lineage, view, value)),
                    labels,
                )?);
            }
            if let Some(here) = &place
                && part_state::keeps(&assets, &child, true, |id| captures.contains_key(id))
            {
                let fields = match parts.fields.entry(hash) {
                    Entry::Occupied(entry) => entry.into_mut(),
                    Entry::Vacant(entry) => {
                        let lock = source.part_lock(program.as_deref(), &request.instance)?;
                        let mut fields = BTreeMap::new();
                        cursor::part_inputs(&child, &lock, &mut fields, false).ok()?;
                        entry.insert(fields)
                    }
                };
                (state, kept) = part_state::bind(
                    source,
                    eval,
                    &child,
                    own,
                    here.address.clone(),
                    &here.existence,
                    fields,
                    &mut values,
                    |id| captures.contains_key(id),
                    labels,
                )?;
            }
            // The browser owns the session field. Draw its declared initial
            // value when the parent supplies none (CLIENT-41).
            for (&id, input) in &child.inputs {
                if input.scope != Some(Scope::PerSession)
                    || input.wish.is_some()
                    || captures.contains_key(&id)
                    || values.contains_key(&id)
                    || child.interface.member_inputs.contains_key(&id)
                {
                    continue;
                }
                let Some(default) = input.default else {
                    continue;
                };
                let Constant::Value { value, .. } = &child.constants[default.0 as usize] else {
                    continue;
                };
                let fields = match parts.session.entry(hash) {
                    Entry::Occupied(entry) => entry.into_mut(),
                    Entry::Vacant(entry) => {
                        let lock = source.part_lock(program.as_deref(), &request.instance)?;
                        let mut fields = BTreeMap::new();
                        cursor::session_inputs(&child, &lock, &mut fields).ok()?;
                        entry.insert(fields)
                    }
                };
                let label = own.field_label(&child, fields.get(&id)?, labels)?;
                values.insert(
                    id,
                    commonfabric_core_exec::eval::constant_datum(value, &label),
                );
            }
            if values.values().any(|value| value.reason().is_some())
                || !meets_requirements(&child, own.floors(), &values, labels)
            {
                return Some(());
            }
            next = trail.application();
            if next.is_none() {
                source.places().leave(views::Undrawn {
                    parent,
                    template,
                    row: row.id,
                    slot: slot as u32,
                });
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
                        let instances = Handles::new();
                        let trail = next.as_ref()?;
                        match source
                            .look_up(&child, open, &instances, eval, &mut world, labels, trail)
                        {
                            None => Found::Failed,
                            Some(()) => {
                                let session = if child.reads_space_members() {
                                    source.membership();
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
                            program,
                            contexts: contexts.clone(),
                            ..Default::default()
                        },
                        found,
                        with_instances: BTreeMap::new(),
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
            let own_program = matches!(site.target, SubPlanTarget::Plan { .. });
            let instances = match &part.found {
                Found::Failed => Some(Handles::new()),
                // A page reads all that a part of its own program can ask for.
                Found::Nothing if own_program => Some(Handles::new()),
                Found::Nothing => {
                    unread_instances((eval.world, None), &child, &values, eval, labels)
                }
                Found::Context(context) => {
                    let page = own_program.then_some(eval.world);
                    unread_instances((context, page), &child, &values, eval, labels)
                }
            };
            let Some(instances) = instances else {
                return Some(());
            };
            let once;
            let found = if instances.is_empty() {
                &part.found
            } else {
                match part.with_instances.entry(instances) {
                    Entry::Occupied(entry) => &*entry.into_mut(),
                    Entry::Vacant(entry) => {
                        let mut world = match &part.found {
                            Found::Context(context) => World::clone(context),
                            Found::Nothing | Found::Failed => {
                                let mut world = captured_world(eval.world, &Default::default());
                                own.enter(&mut world);
                                world
                            }
                        };
                        let (open, trail) = (BTreeSet::new(), next.as_ref()?);
                        let wanted = entry.key();
                        let read =
                            source.look_up(&child, &open, wanted, eval, &mut world, labels, trail);
                        if read.is_none() {
                            return Some(());
                        }
                        let found = Found::Context(world.into());
                        let contexts = &part.parts.contexts;
                        if contexts.get() < SharedParts::MAX_CONTEXTS {
                            contexts.set(contexts.get() + 1);
                            &*entry.insert(found)
                        } else {
                            once = found;
                            &once
                        }
                    }
                }
            };
            looks_up = !matches!(found, Found::Nothing);
            if review.is_some() {
                inputs = values.clone();
            }
            let captured = (values, relations);
            let passed = |id: &InputId| captures.contains_key(id);
            let world = application(
                eval,
                (found, &*own),
                &child,
                row.id,
                captured,
                (own_program, passed),
                labels,
            );
            let Some(mut world) = world else {
                if matches!(site.target, SubPlanTarget::Reference { .. }) {
                    return Some(());
                }
                return None;
            };
            if !kept.is_empty() {
                part_state::enter(&mut world, &child, kept, own, source, labels)?;
                part_state::refresh_positions(
                    &mut world,
                    &child,
                    parts.fields.get(&hash)?,
                    &state,
                    &mut inputs,
                    passed,
                );
            }
            // A lookup that fails empties only its own part (LANG-92).
            if matches!(found, Found::Failed) {
                return Some(());
            }
            nested = &mut part.parts;
            nested.parent = place.clone();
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
    child.repeated_calls = eval.repeated_calls;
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
    let shows_reasons = source.list_reasons();
    let cache = if trail.depth() == 0
        && state.is_empty()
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
        Ok(image) if shows_reasons || !views::has_reason(&image) => image,
        // A failed lookup empties only the part that reads it (LANG-92).
        // What a part looks up is another instance's to choose, so the
        // same holds for any error of such a part.
        _ if looks_up => return Some(()),
        failed => {
            let error = failed.err().unwrap_or(Refusal::Refused);
            *failure = Failure::new("read_view", error);
            return None;
        }
    };
    if let Some(((_, next), input)) = cache {
        next.remember(key, hash, view, input, &image);
    }
    source.release(&verified, &mut image);
    if let Some(review) = review {
        *review = Some(Applied {
            place,
            state,
            inputs,
            plan: assets.entries.get(&hash)?.clone(),
            request: sub,
            image,
            session: session.clone(),
            world,
        });
        return Some(());
    }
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
        changes: views::diff(&Default::default(), &image).into(),
    })?;
    if verified.views[&view].template.is_none() || !has_slots(&verified) {
        return Some(());
    }
    let addresses = walk(
        source, &child, &sub, display, &image, labels, ordinal, &next?, roster, nested, &selection,
    )?;
    views::release_parts(&mut image, &addresses);
    let emptied =
        source.draws_applications() && views::empty_captures(&verified, &mut image, labels);
    if emptied || !addresses.is_empty() {
        let mount = &mut source.places().mounts[ordinal as usize - 1];
        mount.changes = views::diff(&Default::default(), &image).into();
    }
    Some(())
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
                    .or_insert_with(|| eval.looked_up(input, optional, labels).ok());
                // Without the value, the query of the part reads it and is refused.
                parameters.extend(value.clone().map(|value| (key, value)));
            }
        }
    }
    world.query_parameters.extend(parameters);
}

pub(super) fn window(
    eval: &Evaluator,
    sub: &BrowserSubscription,
    display: &Clearance,
    labels: &mut LabelDictionary,
) -> Result<views::Image, commonfabric_core_exec::Refusal> {
    let plan = eval.plan();
    let mut image = views::Image::new();
    let mut counters = commonfabric_core_exec::eval::EvalCounters::default();
    views::walk(plan, sub, |id, nested| {
        let mut out = eval.read_display(id, display, &[], labels, 16_777_216, &mut counters);
        let slot = if let Some(w) = nested {
            let query = plan.views[&id].query;
            out = out.and_then(|rows| {
                eval.template_window(query, w, &[], &rows, labels, 16_777_216, &mut counters)
            });
            views::window_id(plan, w)?
        } else {
            0
        };
        let out = counters.listed(out, [eval.session.clearance(), display], labels)?;
        let packed = match &out {
            Ok(rows) => views::pack_window(eval, display, id, rows, labels)?,
            Err(failure) => views::Output::failed(failure, labels)?,
        };
        image.insert((id, slot), packed);
        Ok(out.map(|out| out.rows))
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
                    let by = labels.observed(&value.label).ok()?;
                    datum.label = labels
                        .passed_on(&[&datum.label], commonfabric_core_kernel::LedBy::Data(&by))
                        .ok()?;
                    datum
                } else {
                    value
                }
            }
            Capture::Constant { constant } => eval.constant(constant, labels).ok()?,
            Capture::Compute { function } => {
                let mut counters = Default::default();
                eval.computed_capture(function, Some(row), labels, &mut counters, 16_777_216)
                    .ok()?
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

/// The instances that a part gets and of which `context` does not have all that the
/// part can ask for. A page does not know the contract that a part of another
/// program has for them. If `page` is given, only what it has is asked for: a
/// context that rows share can be older than what the page of this row got.
/// Nothing may tell where a reference leads that this person may not read, so such
/// a reference is not followed.
fn unread_instances(
    (context, page): (&World, Option<&World>),
    part: &VerifiedPlan,
    values: &BTreeMap<InputId, Datum>,
    eval: &Evaluator,
    labels: &mut LabelDictionary,
) -> Option<Handles> {
    let read = |world: &World, id, interface| {
        part.interface.requires.get(&interface).is_none_or(|asked| {
            asked.outputs.is_empty() && !asked.has_member_queries()
                || provider::projected(part, world, id, interface)
        })
    };
    let clearance = eval.session.clearance();
    let mut instances = Handles::new();
    for (id, value) in values {
        if !commonfabric_core_exec::cfc::readable(value, clearance, labels).ok()? {
            continue;
        }
        let ty = part.inputs.get(id)?.ty;
        commonfabric_core_exec::instances::visit_handles(part, ty, value, &mut |id, interface| {
            if !read(context, id, interface) && page.is_none_or(|page| read(page, id, interface)) {
                instances.entry(id).or_default().insert(interface);
            }
        })
        .ok()?;
    }
    Some(instances)
}

/// Gives a part the rows and values that `row` binds. A part that looks nothing
/// up has the context of its page.
fn application(
    eval: &Evaluator,
    (found, own): (&Found, &PartPolicies),
    child: &VerifiedPlan,
    row: Id,
    (mut values, mut relations): Captured,
    // Whether the page passes an input, also as a list that has no value here.
    (named, passed): (bool, impl Fn(&InputId) -> bool),
    labels: &mut LabelDictionary,
) -> Option<World> {
    use commonfabric_core_exec::{
        eval::with_presence, runtime::ArraySource, space_instance::instance_interface,
    };
    let array_input = |id| Some(child.is_list(child.inputs.get(&id)?.ty));
    let context = match found {
        Found::Context(context) => &**context,
        Found::Nothing | Found::Failed => eval.world,
    };
    let mut arrays = BTreeMap::new();
    let mut withheld = BTreeMap::new();
    // No instance is stored for one that only computes values, so no projection has
    // its fields. The child keeps them for the parts that it passes the instance to.
    let mut computed = Vec::new();
    // The child reads an instance through its parent's projection. Both plans
    // have one ID for the contract, because an ID comes from the program's
    // lineage and the contract's shape. A part of another program reads it through
    // a projection of its own (`unread_instances`). The choice of the instance
    // adds its confidentiality to each member, as it does for a member the child
    // reads in a function.
    for (&id, member) in &child.interface.member_inputs {
        let Some(instance) = values.get(&member.instance) else {
            continue;
        };
        let named = match &*instance.value {
            Value::Some(named) => named,
            // The list of an absent instance is absent as well.
            Value::Undefined => {
                let instance = instance.clone();
                values.entry(id).or_insert(instance);
                continue;
            }
            _ => instance,
        };
        let (Value::Reference(Reference::Handle(handle)), Some(interface)) = (
            &*named.value,
            instance_interface(child, child.inputs.get(&member.instance)?),
        ) else {
            return None;
        };
        let export = member.export;
        let slot = (*handle, interface, Some(export));
        if let Some(source) = context.withheld.source(&slot) {
            withheld.insert(id, source);
            continue;
        }
        if let Some(value) = values.get(&id) {
            computed.push((slot, value.clone()));
            continue;
        }
        let projected = projected_member(context, *handle, interface, export);
        let received = projected.is_none();
        let value =
            projected.or_else(|| received_member(eval, *handle, child, (interface, export)));
        let Some(mut value) = value else {
            continue;
        };
        let mut by = labels.observed(&instance.label).ok()?;
        if matches!(*instance.value, Value::Some(_)) {
            labels.depend(&mut by, &named.label).ok()?;
        }
        value.label = labels
            .passed_on(&[&value.label], commonfabric_core_kernel::LedBy::Data(&by))
            .ok()?;
        if received {
            computed.push((slot, value.clone()));
        }
        if array_input(id)? && !matches!(*value.value, Value::Reason(_)) {
            arrays.insert(id, ArraySource::Passed(*handle, value.clone()));
        }
        values.insert(id, value);
    }
    let left_out = left_out(child, named, |id| passed(id) || values.contains_key(id))
        .map(|id| (id, row))
        .collect();
    let mut parameters = BTreeMap::new();
    // The page supplies the address. The child uses its own input number
    // both when drawing the control and when replaying the gesture.
    let mut inputs = Vec::new();
    for (id, value) in values {
        if let Value::Reference(Reference::Field {
            row,
            field,
            writable: true,
        }) = &*value.value
        {
            inputs.push((id, (row.clone(), *field)));
            relations.insert(row.relation);
        }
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
    own.label_own_lists(child, &relations, &mut world, labels);
    world.own_created_instances(child, row, &labels.public());
    world.inputs.extend(inputs);
    world.query_parameters.extend(parameters);
    world.member_arrays.extend(arrays);
    world.member_values.extend(computed);
    world.left_out = left_out;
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

/// Finds a field of an instance that the part in `eval` received and passes on to
/// `child` under another contract. A part can ask for fewer fields than it was given,
/// but a field keeps its name.
fn received_member(
    eval: &Evaluator,
    instance: Id,
    child: &VerifiedPlan,
    (interface, export): (InterfaceId, ExportFieldId),
) -> Option<Datum> {
    use commonfabric_core_exec::space_instance::instance_interface;
    let plan = eval.plan();
    let contract = child.interface.requires.get(&interface)?;
    let name = &contract.outputs.get(&export)?.name.current;
    plan.interface.member_inputs.values().find_map(|member| {
        let given = instance_interface(plan, plan.inputs.get(&member.instance)?)?;
        let contract = plan.interface.requires.get(&given)?;
        let same = contract.outputs.get(&member.export)?.name.current == *name;
        same.then(|| projected_member(eval.world, instance, given, member.export))?
    })
}

/// A mounted child inherits the authenticated context of `parent`, but none of
/// its policies, and of its rows only those of `relations`.
pub(crate) fn captured_world(
    parent: &World,
    relations: &std::collections::BTreeSet<RelationId>,
) -> World {
    let mut world = World {
        new_space: None,
        prediction_lists: None,
        issue_instance: parent.issue_instance,
        unread_states: parent.unread_states.clone(),
        issues: None,
        lent: Default::default(),
        requests: Some(std::rc::Rc::new(commonfabric_core_exec::requests::Unsent)),
        presence: Default::default(),
        instance_members: parent.instance_members.clone(),
        instance_roles: parent.instance_roles.clone(),
        withheld: parent.withheld.mounted(),
        references: parent.references.clone(),
        deferred: parent.deferred.clone(),
        configured: parent.configured.clone(),
        patterns: parent.patterns.clone(),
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
        services: Default::default(),
        inputs: Default::default(),
        left_out: Default::default(),
        looked_up: Default::default(),
        embeddings: parent.embeddings.clone(),
        partitions: parent.partitions.clone(),
        policies: Default::default(),
        rows: Default::default(),
        tombstones: parent.tombstones.clone(),
        partial: parent.partial,
        held: Default::default(),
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
pub(super) struct Windows<'a, 'b, 's> {
    /// The address bindings of all the parts in this walk.
    pub part_targets: Option<&'a binding::Snapshot<'s>>,
    /// Whether this snapshot has any stored references to other spaces.
    pub has_external_instances: Option<bool>,
    pub owners: Option<Vec<Owner>>,
    pub previous: Leaves,
    pub read: &'a projection::Read<'b>,
    pub demand: &'a mut Demand,
    pub worlds: &'a mut Worlds,
    pub applied: &'a mut BTreeMap<Id, PlanHash>,
    pub places: Places,
}

impl Windows<'_, '_, '_> {
    /// Where the instance of a reference is stored. `None` if it cannot be read.
    fn target(&mut self, id: Id) -> Option<ExternalInstance> {
        let read = self.read;
        // A space that holds only local references needs one miss on the
        // shared snapshot, even when the page shows hundreds of cards.
        if self.has_external_instances != Some(false) {
            let snapshot = self.part_targets?;
            if let Some(target) = snapshot.external_instance(id).ok()? {
                self.has_external_instances = Some(true);
                return Some(target);
            }
            if self.has_external_instances.is_none() {
                self.has_external_instances = Some(snapshot.has_external_instances().ok()?);
            }
        }
        let session = read.host.roots.sessions.get(&read.actor.id);
        let homes = &read.host.roots.homes;
        let target = homes.external(read.actor.principal, session, id);
        Some(target.unwrap_or(ExternalInstance {
            space: read.host.roots.space,
            instance: id,
        }))
    }
}

/// An editor rechecks an application path against the same owner rows as
/// a gesture. It needs the installed static parts, without publishing views.
pub(super) struct EditorSource<'a, 's> {
    pub host: &'a BrowserBindings,
    pub snapshot: &'a binding::Snapshot<'s>,
    pub actor: ActingSession,
    pub labels: &'a LabelStore,
    pub places: Places,
}

impl Source for EditorSource<'_, '_> {
    fn restore_part_text(
        &mut self,
        world: &mut commonfabric_core_exec::World,
        plan: &ExecutablePlan,
        field: commonfabric_core_store::sequencer::text::Field,
        labels: &mut commonfabric_core_kernel::LabelDictionary,
    ) -> Option<()> {
        // The editor uses the accounted page snapshot or the commit
        // snapshot of its event. Neither can be replaced by a later read.
        collaborative::restore_field(
            world,
            plan,
            self.labels,
            self.snapshot,
            field,
            labels,
            &mut None,
            false,
        )
        .ok()
    }

    fn reader(&self) -> Option<PrincipalId> {
        Some(self.actor.principal)
    }
    fn field(
        &mut self,
        at: &part_state::Address,
        scope: Scope,
        field: &FieldUse,
    ) -> Option<Option<(Stored, FactoredLabel)>> {
        let value = if scope == Scope::PerSession {
            let key = at.tab(self.host.roots.space, field);
            self.host
                .directory_links
                .get(&self.actor.id)
                .and_then(|l| l.columns())
                .and_then(|c| {
                    c.lock()
                        .expect("session columns")
                        .columns
                        .get(&key)
                        .cloned()
                })
        } else {
            at.read(self.snapshot, self.actor.principal, scope, field)
                .ok()?
        };
        let Some(value) = value else {
            return Some(None);
        };
        self.labels.label(value.label)?;
        Some(Some((
            value.value,
            self.labels.class_shape(value.label)?.clone(),
        )))
    }
    fn opens_parts(&self) -> bool {
        false
    }
    fn choice(&self, sub: u32) -> Choice {
        self.host
            .roots
            .sessions
            .get(&self.actor.id)
            .map_or(Choice::Private, |s| s.choice(sub))
    }
    fn draws_applications(&self) -> bool {
        true
    }
    fn session_lock(&mut self, id: [u8; 32]) -> Option<PlanLock> {
        self.host.installations.get(&id)?.selection.part_lock()
    }
    fn part(&mut self, _: Id) -> Option<String> {
        None
    }
    fn watchers(&mut self, _: Id) -> Option<Label> {
        None
    }
    fn assets(&mut self, _: PlanHash) -> Option<Arc<PlanAssets>> {
        Some(self.host.assets.clone())
    }
    fn member(&mut self, _: Id, _: &mut LabelDictionary, _: &Trail) -> Option<Member> {
        None
    }
    fn program(&mut self, _: [u8; 32], _: SubPlanUseId) -> Option<Arc<Program>> {
        None
    }
    fn look_up(
        &mut self,
        _: &VerifiedPlan,
        _: &BTreeSet<InputId>,
        _: &Handles,
        _: &Evaluator,
        _: &mut World,
        _: &mut LabelDictionary,
        _: &Trail,
    ) -> Option<()> {
        None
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
    fn list_reasons(&self) -> bool {
        false
    }
}

impl Source for Windows<'_, '_, '_> {
    fn restore_part_text(
        &mut self,
        world: &mut commonfabric_core_exec::World,
        plan: &ExecutablePlan,
        field: commonfabric_core_store::sequencer::text::Field,
        labels: &mut commonfabric_core_kernel::LabelDictionary,
    ) -> Option<()> {
        self.read
            .store
            .read_accounted(|snapshot| {
                collaborative::restore_field(
                    world,
                    plan,
                    self.read.labels,
                    snapshot,
                    field,
                    labels,
                    &mut None,
                    false,
                )
            })
            .ok()
    }

    fn reader(&self) -> Option<PrincipalId> {
        Some(self.read.actor.principal)
    }

    fn field(
        &mut self,
        at: &part_state::Address,
        scope: Scope,
        field: &FieldUse,
    ) -> Option<Option<(Stored, FactoredLabel)>> {
        let read = self.read;
        let value = if scope == Scope::PerSession {
            let key = at.tab(read.host.roots.space, field);
            read.host
                .directory_links
                .get(&read.actor.id)
                .and_then(|link| link.columns())
                .and_then(|values| {
                    values
                        .lock()
                        .expect("session columns")
                        .columns
                        .get(&key)
                        .cloned()
                })
        } else {
            read.store
                .read_accounted(|s| at.read(s, read.actor.principal, scope, field))
                .ok()?
        };
        let Some(value) = value else {
            return Some(None);
        };
        read.labels.label(value.label)?;
        Some(Some((
            value.value,
            read.labels.class_shape(value.label)?.clone(),
        )))
    }

    fn checked_owners(&mut self) -> Option<Vec<Owner>> {
        self.owners.take()
    }

    fn opens_parts(&self) -> bool {
        self.demand.opens_parts
    }

    fn draws_applications(&self) -> bool {
        self.demand.project_children
    }

    fn session_lock(&mut self, id: [u8; 32]) -> Option<PlanLock> {
        self.read.host.installations.get(&id)?.selection.part_lock()
    }

    fn choice(&self, subscription: u32) -> Choice {
        let session = self.read.host.roots.sessions.get(&self.read.actor.id);
        session.map_or(Choice::Private, |s| s.choice(subscription))
    }

    fn part(&mut self, id: Id) -> Option<String> {
        let target = self.target(id)?;
        let read = self.read;
        let resolver = read.host.directory_links.get(&read.actor.id)?;
        resolver.part(&target)
    }

    fn watchers(&mut self, id: Id) -> Option<Label> {
        let read = self.read;
        self.demand
            .targets_read
            .insert(Target::Handle(*id.as_bytes()));
        // Nobody can be shown to read the reference while the plan and the
        // members of the target are not known.
        let unknown = Some(Label::default());
        let Some(target) = self.target(id) else {
            return unknown;
        };
        if target.space != read.host.roots.space {
            let resolver = read.host.directory_links.get(&read.actor.id);
            return resolver.map_or(unknown, |resolver| resolver.watchers(id, &target));
        }
        let id = target.instance;
        let instance = match read.store.read(|s| s.instance(id)) {
            Ok(None) => return None,
            Ok(Some(instance)) => instance,
            Err(_) => return unknown,
        };
        match read
            .roots
            .visibility(read.actor, read.store, read.labels, id)
        {
            Some(true) => {}
            Some(false) => return None,
            None => return unknown,
        }
        // A handler can have made the instance from a pattern that its own
        // pattern links. Such a plan is not installed as a root.
        match read.assets.entries.get(&instance.plan) {
            Some(asset) => embedded::watchers(&asset.installed.verified(), read.store.members()),
            None => unknown,
        }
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
        let visible = |id| read.roots.sees(read.actor, read.store, read.labels, id);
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
                read.policy.access.limit.as_ref(),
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
        // No browser holds the session fields of an instance drawn here. One can
        // name the instance that an input leads to. This projection never goes
        // back to the cache, which other sessions read.
        let projection = &mut *guard;
        let shown = read.host.show_fields(
            read.actor.id,
            &verified,
            &policy,
            None,
            &mut projection.world,
            &mut projection.dictionary,
        );
        let composed = shown.and_then(|()| {
            read.host.compose_inputs(
                &mut guard,
                read.actor,
                read.session,
                &policy,
                read.labels,
                source,
                &visible,
                Some(self.demand),
                None,
                &trail.restart(*id.as_bytes()),
            )
        });
        let checked = composed.and_then(|_| {
            read.roots
                .check_projection(read.actor, read.labels, &mut guard)
        });
        let expiry = guard.next_expiry(policy.time);
        let (mut world, mut labels) = guard.into_parts();
        checked.ok()?;
        self.demand
            .expiry
            .include(ProviderExpiry::plan(&verified, policy.time));
        self.demand.expiry.include(expiry);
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

    fn program(&mut self, id: [u8; 32], number: SubPlanUseId) -> Option<Arc<Program>> {
        self.observe(id);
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
        let program = Program::installed(host.assets.clone(), hash, lock)?;
        Some(program.part(number)?.into())
    }

    fn look_up(
        &mut self,
        part: &VerifiedPlan,
        open: &BTreeSet<InputId>,
        instances: &Handles,
        page: &Evaluator,
        world: &mut World,
        labels: &mut LabelDictionary,
        trail: &Trail,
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
        let mut handles = instances.clone();
        let selected = |id: &InputId| open.contains(id);
        wished_handles(&eval, &supplied, labels, selected, &mut handles).ok()?;
        let neighbors = provider::Neighbors::new(read, self.worlds, self.demand, false);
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
            Some(neighbors),
            trail,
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
    fn places(&mut self) -> &mut Places {
        &mut self.places
    }

    fn list_reasons(&self) -> bool {
        self.read.list_reasons()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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

        fn materialize(&self, _: &Session, labels: &mut LabelDictionary) -> Result<World, Refusal> {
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
        fn opens_parts(&self) -> bool {
            false
        }

        fn draws_applications(&self) -> bool {
            true
        }

        fn choice(&self, _: u32) -> Choice {
            Choice::Public
        }

        fn part(&mut self, _: Id) -> Option<String> {
            None
        }

        fn watchers(&mut self, _: Id) -> Option<Label> {
            None
        }

        fn assets(&mut self, _: PlanHash) -> Option<Arc<PlanAssets>> {
            Some(self.assets.clone())
        }

        fn member(&mut self, _: Id, _: &mut LabelDictionary, _: &Trail) -> Option<Member> {
            None
        }

        fn program(&mut self, _: [u8; 32], _: SubPlanUseId) -> Option<Arc<Program>> {
            None
        }

        fn look_up(
            &mut self,
            _: &VerifiedPlan,
            _: &BTreeSet<InputId>,
            _: &Handles,
            _: &Evaluator,
            world: &mut World,
            _: &mut LabelDictionary,
            _: &Trail,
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

        fn list_reasons(&self) -> bool {
            true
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

    #[test]
    fn a_session_default_keeps_the_declared_label_of_its_part() {
        let code = r#"
import {pattern, UI, type PatternState, type Default, type Confidential, type CurrentPrincipal, type PerSession} from "@commonfabric/pattern-language";
type Own = readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:CurrentPrincipal}];
type Draft = PerSession<Confidential<Default<string,"Draft">, Own>>;
const Form = pattern((s:PatternState<{draft:Draft}>)=>({[UI]:<p>{s.draft}</p>}));
export const Page = pattern((_:PatternState<{}>)=>({[UI]:<main><Form/></main>}));
"#;
        let (assets, lock) = compiled(code);
        let mut labels = LabelDictionary::new();
        let facts = [Atom::User("viewer".into())];
        let display = Clearance::new(
            &make_principal(0, &facts),
            &[],
            MemoPosition::default(),
            None,
        );
        let session =
            Session::authenticated("viewer".into(), labels.public(), display, vec![], vec![], 0);
        let mut checked = false;
        for asset in assets.entries.values() {
            let part = asset.installed.verified();
            let mut fields = BTreeMap::new();
            cursor::session_inputs(&part, &lock, &mut fields).unwrap();
            let own = PartPolicies::new(&part, &session, Some([2; 32]), &mut labels);
            for (id, field) in fields {
                if part.inputs[&id].default.is_some() {
                    let label = own.field_label(&part, &field, &mut labels).unwrap();
                    assert!(!labels.is_public(&label));
                    checked = true;
                }
            }
        }
        assert!(checked);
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
        let display = Clearance::new(
            &make_principal(0, &facts),
            &[],
            MemoPosition::default(),
            None,
        );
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
        let image = window(&eval, &request, &display, &mut labels).unwrap();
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
            Clearance::new(
                &make_principal(time, facts),
                &[],
                MemoPosition::default(),
                None,
            )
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
