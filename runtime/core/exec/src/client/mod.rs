//! One authenticated browser session's confirmed and optimistic state.

use std::{collections::BTreeMap, rc::Rc};

use crate::runtime::{Change as RowChange, HANDLER_BASE_FUEL, Limit, Staged};
use commonfabric_core_ir::{identity::SpaceIdentity, plan::*};
use commonfabric_core_kernel::{Atom, Clearance, LabelDictionary, MemoPosition, TimedLabel};
use commonfabric_core_store::schema::outcome::{Reason, ReasonClass};

use crate::{
    Datum, InstalledPlan, Refusal, Value, World,
    cfc::Session,
    eval::{EvalCounters, Evaluator, EventOrigin, OutputRow},
    footprint::{Bound, Footprint},
    render::{self, Change, InstanceRef, RenderBatch},
    subs::{BrowserMounts, Subscription, ViewWindow},
};

mod arms;
mod image;
#[cfg(test)]
mod local_model;
pub mod lookups;
mod matching;
#[cfg(not(target_arch = "wasm32"))]
pub mod member;
#[cfg(not(target_arch = "wasm32"))]
mod outcome;
mod prediction;
pub mod presence;
pub mod projected;
mod provenance;
pub use provenance::{Control, Provenance};
mod slots;
pub use slots::BrowserBatch;
pub mod tab_lists;
pub mod views;
mod waiting;
use commonfabric_core_ir::identity::Id;
#[cfg(not(target_arch = "wasm32"))]
pub use prediction::Unpredicted;
pub use prediction::{AllocationCause, Creation, Target};
pub mod release;
mod session;
#[cfg(not(target_arch = "wasm32"))]
pub use image::settle_tab_values;
pub use image::{
    ConfirmedRow, Gone, MissingTarget, Replaced, RowEdit, SessionValue, Targets, Unsettled,
    decode_field, decode_rows, encode_field, encode_result, materialize, materialize_restricted,
    materialize_with, optional_field_targets, optional_targets, session_key, settle_rows,
    storage_columns, unresolved, update_rows, valid_input,
};
use session::calls_member;
pub use session::{
    ListChange, ListChanges, ListDelivery, ListPlace, ListStep, ListValue, Ran, SessionResult,
    TabChanges, Told, called_writes, hides_field, hides_list, tab_changes,
};
pub use tab_lists::{TabLists, TabValues, Unanswered};
pub use waiting::Wait;

/// Authenticated evidence for a subscription, refreshed with its delivered rows.
#[derive(Default, Clone, Eq, PartialEq)]
pub struct BrowserPolicy {
    /// SPACE-21 rows, supplied only to a reader of a plan that consumes them.
    pub space_members: Vec<crate::runtime::SpaceMember>,
    /// Authenticated effective role for this viewer and space.
    pub viewer_role: Option<commonfabric_core_store::schema::Role>,
    /// Owning space authenticated by the host when resolving module policies.
    pub policy_space: Option<[u8; 32]>,
    /// Checked views for each visible directory application or member slot.
    /// Some with no entries keeps parent addresses for later deltas.
    pub mounts: Option<Vec<views::Mount>>,
    /// Member slots that have no window in `mounts`.
    pub undrawn: Vec<views::Undrawn>,
    /// Rows that optional references in the values of the page name and that
    /// this reader does not find (DATA-15), in ascending order.
    pub removed: Vec<Id>,
    /// The instance owning the subscription's session rows.
    pub instance: [u8; 32],
    /// Durable event targets for independently installed children.
    pub targets: PlanTable<PlanHash, Id>,
    /// Instance inputs bound to singleton state columns.
    pub inputs: PlanTable<InputId, FieldUse>,
    /// The views that the page computes. The server left their windows out, and
    /// draws them again if the page may no longer have the rows that they read.
    pub computed: PlanKeys<ViewId>,
    /// Where the links of the page lead, if a view that the page computes has a
    /// link to a row or an instance. A frame has only what changes in them.
    pub links: views::Links,
    /// The values that the server looked up for the views that the page computes.
    /// A frame has only what changes in them.
    pub looked_up: lookups::LookedUp,
    /// Verified library hashes and their instance state columns.
    pub children: PlanTable<PlanHash, PlanTable<InputId, FieldUse>>,
    /// The installed provider for each member handle.
    pub members: PlanTable<Id, PlanHash>,
    pub position: MemoPosition,
    pub time: u64,
    pub partition: u32,
    pub access: crate::cfc::Access,
    pub bindings: PlanTable<PolicyId, u32>,
    pub floors: PlanTable<PolicyId, Vec<commonfabric_core_kernel::IntegrityPattern>>,
}

/// Maximum byte length of a CRAB identifier, including any composite fields.
pub const MAX_IDENTIFIER_BYTES: usize = 65_536;

const BUDGET: u64 = 1_048_576;
/// Maximum number of distinct plans installed in a browser core.
pub const MAX_PLANS: usize = 256;
/// Maximum total size of installed executables in a browser core.
pub const MAX_INSTALLED_BYTES: usize = 32 * 1024 * 1024;
const MAX_PENDING: usize = 1024;
const MAX_SUBSCRIPTIONS: usize = 256;
const MAX_ROWS: usize = 65_536;

/// A canonical plan and its claimed digest from the server.
#[derive(Clone)]
pub struct PlanBytes {
    pub hash: PlanHash,
    pub bytes: Vec<u8>,
}

/// Authenticated session metadata supplied with a first delivery.
#[derive(Clone, Eq, PartialEq)]
pub struct BrowserSession {
    pub id: Vec<u8>,
    pub principal: String,
}

/// The authenticated supplier of a public input. This attests to the
/// source of the submission, independently of any reviewed gesture.
pub fn supplied_label(principal: String) -> commonfabric_core_kernel::Label {
    commonfabric_core_kernel::Label {
        integrity: vec![commonfabric_core_kernel::IntegrityAtom::AuthoredBy {
            sender: principal,
            message_id: None,
        }],
        ..Default::default()
    }
}

/// The authenticated subscription descriptor and its query inputs.
#[derive(Clone, PartialEq)]
pub struct BrowserSubscription {
    pub id: u32,
    pub space: Vec<u8>,
    pub instance: Vec<u8>,
    pub plan: PlanHash,
    pub view: ViewId,
    pub params: Vec<Literal>,
    pub window: ViewWindow,
}

/// A verified plan that several subscriptions use. The threads of a server
/// share it, and a browser's core has one thread.
#[cfg(not(target_arch = "wasm32"))]
pub type SharedPlan = std::sync::Arc<InstalledPlan>;
#[cfg(target_arch = "wasm32")]
pub type SharedPlan = Rc<InstalledPlan>;

/// Authoritative rows and positions from the server.
#[derive(Clone)]
pub struct First {
    pub policy: BrowserPolicy,
    pub request_id: u32,
    pub sequence: u64,
    pub session: BrowserSession,
    pub subscription: BrowserSubscription,
    pub space_position: u64,
    pub user_position: Option<u64>,
    pub rows: Vec<ConfirmedRow>,
    pub plans: Vec<PlanBytes>,
}

/// Confirmed edits to one subscription's visible and support rows.
pub struct ConfirmedDelta {
    /// Acknowledged slice, present only on a correlated window reply.
    pub window: Option<ViewWindow>,
    pub policy: Option<BrowserPolicy>,
    pub request_id: Option<u32>,
    pub subscription: u32,
    pub space_position: u64,
    pub user_position: Option<u64>,
    pub edits: Vec<RowEdit>,
    /// What events of this session left in its own fields.
    pub session: Vec<SessionResult>,
}

/// A server outcome settles the matching pending event, except when retrying.
#[derive(Clone)]
pub struct Settlement {
    pub id: Vec<u8>,
    pub outcome: Outcome,
    pub allocations: Vec<Allocation>,
}

/// Binds a provisional identity to the confirmed row selected by the server.
#[derive(Clone)]
pub struct Allocation {
    pub site: SiteId,
    pub ordinal: u64,
    pub confirmed: [u8; 32],
}

/// A delivery's effect on pending events.
#[derive(Clone, Eq, PartialEq)]
pub enum Outcome {
    Committed,
    Refused(Reason),
    Fault,
    Busy,
    PlanChanged,
    Undisclosed,
    /// The server did not run the event and keeps no outcome of it. An event that
    /// names earlier ones can go out again with its values (CLIENT-53).
    NotRun(Reason),
}

/// One authoritative release containing deltas and their outcomes.
pub struct Frame {
    pub sequence: u64,
    pub plans: Vec<PlanBytes>,
    pub deltas: Vec<ConfirmedDelta>,
    pub settlements: Vec<Settlement>,
}

/// Host-provided file receipts are only meaningful on the way to the server.
pub enum GesturePayload {
    Literal(Literal),
    Files(Vec<(commonfabric_core_store::schema::BlobRef, Vec<u8>, Text)>),
}

// The creation time comes from the host's clock and is always a number.
impl Eq for Event {}

/// The gesture shape supplied by the browser renderer.
pub struct Gesture {
    pub instance: InstanceRef,
    pub binding: u32,
    pub event_type: Text,
    pub handles: PlanTable<Text, crate::Reference>,
    pub payload: PlanTable<Text, GesturePayload>,
}

/// The place of a nested pattern: a slot of a template that shows a row.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Step {
    pub template: TemplateId,
    pub row: Id,
    pub slot: u32,
}

/// What a painted template belongs to.
#[derive(Debug, PartialEq)]
pub struct Location<'a> {
    /// The subscription that shows it.
    pub subscription: u32,
    pub space: &'a [u8],
    pub instance: &'a [u8],
    /// The nested patterns of the instance around it, from the outside.
    pub path: &'a [Step],
    pub plan: PlanHash,
    pub view: ViewId,
    pub template: TemplateId,
    /// The row that the template shows.
    pub row: Option<Id>,
}

/// A durable event to be sent by the host under the authenticated session.
#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    pub subscription: u32,
    pub id: Vec<u8>,
    pub space: Vec<u8>,
    pub instance: Vec<u8>,
    pub plan: PlanHash,
    pub handler: HandlerId,
    pub target: Option<Target>,
    pub causes: PlanTable<Id, AllocationCause>,
    pub session_values: TabValues,
    /// Those of other instances. The event only has to name these fields and
    /// lists if the message is too small for the values.
    pub spare_values: TabValues,
    pub created_at: f64,
    pub owning_row: Option<[u8; 32]>,
    pub arguments: PlanTable<u32, Datum>,
    pub dependencies: Vec<Vec<u8>>,
    pub provenance: Provenance,
}

// A sparse field stores absence separately from its declared type. Preserve
// both observations when the evaluator wraps a present value. A tag belonging
// to the declared type itself remains part of the value.
fn field_payload(
    plan: &ExecutablePlan,
    ty: &FieldType,
    value: &mut Datum,
    labels: &mut LabelDictionary,
) -> Result<(), Refusal> {
    if let Some(payload) = crate::eval::types::present(plan, ty, value, labels)? {
        *value = payload;
    }
    Ok(())
}

// CLIENT-53 sends the field's declared value or undefined. Leave the
// original values in the pending overlay.
fn session_payload(
    plan: &ExecutablePlan,
    mut fields: PlanTable<(crate::RowKey, FieldId), Datum>,
    labels: &mut LabelDictionary,
) -> Result<PlanTable<(crate::RowKey, FieldId), Datum>, Refusal> {
    for ((row, field), value) in fields.iter_mut() {
        let ty = &plan.relations[&row.relation].fields[field].ty;
        field_payload(plan, ty, value, labels)?;
    }
    Ok(fields)
}

/// As `session_payload`, for an event. It carries the references that the tab
/// holds, also those that read as absent in `world`.
fn event_payload(
    plan: &ExecutablePlan,
    world: &World,
    mut fields: SessionFields,
    labels: &mut LabelDictionary,
) -> Result<SessionFields, Refusal> {
    for ((row, field), value) in fields.iter_mut() {
        world.restore_reference(row, *field, value);
    }
    session_payload(plan, fields, labels)
}

/// The field must restore at least the confidentiality of the draft on every read.
fn draft_fits(
    draft: &[commonfabric_core_kernel::Clause],
    field: &[commonfabric_core_kernel::Clause],
) -> bool {
    commonfabric_core_kernel::is_more_restrictive_cnf(draft, field)
}

/// The values of a tab's own fields.
pub type SessionFields = PlanTable<(crate::RowKey, FieldId), Datum>;

/// Whether a value contains a reference to a row or an instance.
pub fn refers_to_row(value: &Datum) -> bool {
    matches!(*value.value, Value::Reference(_)) || value.children().any(refers_to_row)
}

/// The immediate effect of entering one gesture.
#[derive(Default)]
pub struct Submission {
    pub render: RenderBatch,
    pub children: Vec<render::Command>,
    pub event: Option<Event>,

    /// Set if the press waits for the answer to an earlier one.
    pub wait: Option<Wait>,

    /// The pending events of the same space that `event` can run before.
    pub independent_of: Vec<Vec<u8>>,
}

#[derive(Clone)]
struct SessionOverlay {
    ordinal: u64,
    space: Vec<u8>,
    instance: Vec<u8>,
    /// The version of the pattern in which the person made the edits.
    plan: PlanHash,
    /// The pattern. Its versions number a field alike, and no version gives a
    /// number that it no longer uses to another field (DATA-6).
    lineage: LineageId,
    edits: Vec<Staged>,
    /// The server's run wrote the values. It returns only those whose
    /// confidentiality it can add again.
    returned: bool,
    /// Whether the person typed the text that the edits set.
    typed: bool,
    /// The fields that a later event can have changed on the server. This
    /// browser cannot tell, because it could not repeat the server's run or
    /// repeated it on newer rows.
    uncertain: PlanKeys<FieldUse>,
}

impl SessionOverlay {
    /// Notes that `event`, which has ended, can have changed these fields.
    fn doubt(&mut self, event: &Pending) {
        if self.ordinal < event.ordinal && self.reaches(event) {
            self.uncertain.extend(event.session_writes.iter().cloned());
        }
    }

    /// Whether these are edits to the fields of this instance, in any version
    /// of its pattern.
    fn belongs(&self, space: &[u8], instance: &[u8], lineage: LineageId) -> bool {
        self.space == space && self.instance == instance && self.lineage == lineage
    }

    /// Whether `event` writes the fields that these edits belong to.
    fn reaches(&self, event: &Pending) -> bool {
        self.belongs(&event.space, &event.instance, event.lineage)
    }

    /// A later gesture owns the fields it edited, even if a pending
    /// submission settles after it or the user typed the same text again.
    fn replaces(&self, older: &Staged) -> bool {
        self.edits
            .iter()
            .any(|newer| match (&newer.change, &older.change) {
                (RowChange::Set(a, f, _), RowChange::Set(b, g, _)) => a == b && f == g,
                (
                    RowChange::Create(a, _) | RowChange::Remove(a),
                    RowChange::Set(b, ..) | RowChange::Create(b, _) | RowChange::Remove(b),
                ) => a == b,
                _ => false,
            })
    }
}

/// Applies only edits belonging to this mount in the active session.
#[cfg_attr(target_arch = "wasm32", inline(never))]
fn apply_session(
    world: &mut World,
    overlays: &[SessionOverlay],
    space: &[u8],
    instance: &[u8],
    plan: &crate::VerifiedPlan,
    partition: u32,
) {
    for local in overlays {
        if !local.belongs(space, instance, plan.header.lineage) {
            continue;
        }
        let mut edits = std::borrow::Cow::Borrowed(&local.edits);
        if local.plan != plan.hash() {
            edits.to_mut().retain(|edit| fits(plan, edit));
        }
        crate::runtime::apply_rows(world, &edits, &partition.to_le_bytes());
    }
}

/// Whether an edit from another version of a pattern has a place in `plan`.
fn fits(plan: &ExecutablePlan, edit: &Staged) -> bool {
    let (RowChange::Set(key, ..)
    | RowChange::Create(key, _)
    | RowChange::Remove(key)
    | RowChange::MoveAfter(key, _)) = &edit.change
    else {
        return false;
    };
    let Some(relation) = plan.relations.get(&key.relation) else {
        return false;
    };
    let holds = |field: &FieldId, value: &Datum| {
        relation.fields.get(field).is_some_and(|def| {
            let value = crate::eval::types::content(plan, &def.ty, value).unwrap_or(value);
            valid_input(plan, &def.ty, value)
        })
    };
    relation.scope == Scope::PerSession
        && match &edit.change {
            RowChange::Set(_, field, value) => holds(field, value),
            // Without the edit that creates a row, its other edits do nothing.
            RowChange::Create(_, row) => {
                row.fields.iter().all(|(field, value)| holds(field, value))
                    && relation
                        .fields
                        .iter()
                        .all(|(field, def)| def.ty.optional || row.fields.contains_key(field))
            }
            _ => true,
        }
}

struct Snapshot {
    held_lists: Rc<PlanKeys<RelationId>>,
    views: views::Image,
    // Decoded rows share this core's label dictionary. Each paint still
    // applies overlays and checks the current session and display clearance.
    delivered: views::Delivered,
    policy: BrowserPolicy,
    classes: PlanTable<u32, TimedLabel>,
    // A reconnect has started since the last known resume.
    awaiting_resume: bool,
    // A replacement keeps the previous mounts until publication succeeds.
    needs_paint: bool,
    // A new clearance can withdraw data from every earlier paint. It often
    // withdraws nothing: an event of anybody can advance the grant position.
    clearance_changed: bool,
    // What the person could read at the last paint.
    rights: Option<Rights>,
    // A refused window consumes its ID but leaves the confirmed window in place.
    confirmed_request_id: u32,
    latest_request_id: u32,
    request: BrowserSubscription,
    confirmed: image::Confirmed,
    decoded: image::Decoded,
    support: PlanSet<Id>,
    deadlines: Deadlines,
    space_position: u64,
    user_position: Option<u64>,
}

impl Snapshot {
    /// The views that the server evaluates, or will if the page loses its rows.
    fn evaluated_views(&self) -> impl Iterator<Item = ViewId> {
        let windows = self.views.keys().map(|key| key.0);
        windows.chain(self.policy.computed.iter().copied())
    }
}

/// A validated replacement waiting for all subscriptions to stage successfully.
struct Replacement {
    decoded: image::Decoded,
    delta: ConfirmedDelta,
    classes: PlanTable<u32, TimedLabel>,
    views: Option<(views::Image, views::Delivered)>,
    support: PlanSet<Id>,
    deadlines: Deadlines,
}

struct Pending {
    id: Vec<u8>,
    subscription: u32,
    space: Vec<u8>,
    instance: Vec<u8>,
    plan: PlanHash,
    lineage: LineageId,
    ordinal: u64,
    time: i64,
    handler: Option<HandlerId>,
    confirmed_mixed: Option<HandlerId>,
    remote_reset: Option<(crate::RowKey, FieldId)>,
    /// Whether the server draws the event's instance. It then keeps the session
    /// fields of the instance on this connection.
    projected: bool,
    /// The handler of the event's own instance that the event runs, also if this
    /// browser cannot run it.
    runs: Option<HandlerId>,
    /// The session fields that the handler can write.
    session_writes: PlanKeys<FieldUse>,
    /// Where the person pressed.
    control: waiting::Control,
    /// Whether the handler can change anything in the tab, also only its lists.
    /// Always true for a part that the server draws, whose inputs are not here.
    changes_tab: bool,
    /// Whether this browser knows what the handler does to the tab. It ran the
    /// handler to its end without needing a value only the server knows.
    known: bool,
    /// The instances whose verbs the handler calls, if it can call any.
    calls: Option<session::Calls>,
    args: Vec<Datum>,
    session_values: SessionFields,
    lists: TabLists,
    /// The message of an event that names earlier ones without an answer.
    sent: Option<Box<Sent>>,
    predict: bool,
    /// A shifted loop keeps its session writes until settlement. Neither the
    /// paint nor another gesture can use this run's provisional rows.
    withdrawn: bool,
    edits: Vec<Staged>,
    allocations: PlanTable<Id, Creation>,
    causes: PlanTable<Id, AllocationCause>,
    dependencies: Vec<Vec<u8>>,

    /// When runs in this browser differed, the rows a later edit could have
    /// taken from any earlier run, including a row the last run did not make.
    varied: Option<PlanSet<Id>>,

    /// What the event can read and change, if its plan states it.
    footprint: Option<Footprint>,
}

/// An event that went out before this browser had all the values that it reads.
struct Sent {
    /// The event as it would go out again. Its values follow the answers that
    /// this browser gets.
    event: Event,
    /// The earlier events that have no answer yet.
    after: Vec<Unanswered>,
    /// The server lacks what an earlier event left, or reads no event that names
    /// others. It needs the values.
    again: bool,
}

impl Pending {
    /// Whether the event can have changed the tab in a way that only results of
    /// the server's run would show.
    fn lacks_results(&self) -> bool {
        let changes_tab = self.changes_tab || !self.session_writes.is_empty();
        !self.known && changes_tab && !self.projected
    }

    /// A loop gives several creations the same place. Even a unique
    /// element match cannot authorize a gesture sent before confirmation.
    fn unresolved(
        &self,
        completed: &PlanSet<Vec<u8>>,
        retained: &PlanSet<Id>,
        rekeys: &PlanMap<Id, Id>,
    ) -> bool {
        self.causes.iter().any(|(id, cause)| {
            completed.contains(&cause.event)
                && (cause.creation.place.is_none()
                    || !retained.contains(id)
                    || !rekeys.contains_key(id))
        })
    }
}

/// How the host enters the core with a gesture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GestureMode {
    /// Submits the gesture. The page painted `behind` changes
    /// ([`render::Change::Baseline`]) after the person made it. A press that
    /// waited has the number that the core gave to it ([`Wait::number`]). For
    /// every other gesture, `waited` is zero.
    Commit { behind: u32, waited: u32 },
    /// Resolves a reviewed invocation without submitting it.
    Preview,
}

/// A published view and its embedded parts. The row, its labels and the
/// ancestors that supplied the control's provenance belong to the same paint.
struct Earlier {
    shown: std::ops::Range<u32>,
    mounts: BrowserMounts,
    trees: slots::Trees,
}

impl Earlier {
    /// Forgets what the page showed. A gesture that was made on it finds no element.
    fn forget(&mut self) {
        self.mounts = Default::default();
        self.trees = Default::default();
    }
}

/// What decides which values the person may read in a view.
struct Rights {
    access: crate::cfc::Access,
    role: Option<commonfabric_core_store::schema::Role>,
    floors: PlanTable<PolicyId, Vec<commonfabric_core_kernel::IntegrityPattern>>,
    /// The label of each audience, or nothing if the server did not send it.
    audiences: PlanTable<PolicyId, Option<TimedLabel>>,
    /// The policies whose audience has the person.
    readable: Vec<PolicyId>,
}

impl Rights {
    /// Whether the person can still read all that they could read with `old`. The
    /// labels of a page do not say so: a new audience is a new label.
    fn cover(&self, old: &Self) -> bool {
        fn all<T: PartialEq>(old: &[T], new: &[T]) -> bool {
            old.iter().all(|it| new.contains(it))
        }
        all(&old.access.facts, &self.access.facts)
            && all(&old.access.display, &self.access.display)
            && old.access.required == self.access.required
            && (self.access.limit.is_none() || old.access.limit == self.access.limit)
            && old.access.granted == self.access.granted
            && old.role <= self.role
            && old.floors == self.floors
            && all(&old.readable, &self.readable)
    }
}

fn same_row(a: &Option<OutputRow>, b: &Option<OutputRow>) -> bool {
    a.as_ref().map(|row| row.id) == b.as_ref().map(|row| row.id)
        && a.as_ref()
            .is_none_or(|row| row.record.reason() != Some(UnavailableReason::Refused))
}

fn same_arm(a: Option<&Rc<()>>, b: Option<&Rc<()>>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => Rc::ptr_eq(a, b),
        (None, None) => true,
        _ => false,
    }
}

/// The same browser execution path is available to native hosts and WebAssembly.
#[derive(Default)]
pub struct BrowserCore {
    #[cfg(test)]
    local_models: local_model::Controls,
    labels: LabelDictionary,
    classes: PlanTable<u32, TimedLabel>,
    plans: PlanMap<PlanHash, SharedPlan>,
    plan_bytes: PlanMap<PlanHash, usize>,
    snapshots: PlanMap<u32, Snapshot>,
    presence: PlanMap<(u32, FieldUse), presence::Entries>,
    watermarks: PlanMap<Vec<u8>, MemoPosition>,
    subscriptions: BrowserMounts,
    /// Whether the server of this session reads the values of a called instance
    /// in an event.
    called_values: bool,
    /// Whether it fills in what an unanswered event left.
    unanswered_events: bool,
    /// Advances once per batch that replaces what a control stands for.
    baselines: u32,
    /// Age of the oldest gesture the host still has to submit.
    behind: u32,
    earlier: PlanMap<u32, Vec<Earlier>>,
    /// Allocations confirmed while a painted row can still name a provisional ID.
    allocations: Vec<(u32, Id, Id)>,
    /// By its confirmed identifier, the provisional one of each row that this
    /// browser made. The patterns in the row keep their state under it.
    first_ids: PlanMap<Id, Id>,
    /// A replay can give a provisional identifier to another creation, or
    /// create a row the earlier paint did not predict (CLIENT-46).
    shifted: Vec<(u32, u32, Id)>,
    trees: slots::Trees,
    /// Presses that are no event yet, in the order in which they were made.
    waiting: Vec<waiting::Waiting>,
    /// Lets no press wait, as in the page of an older build. The tests of the
    /// server use it.
    #[cfg(not(target_arch = "wasm32"))]
    pub never_waits: bool,
    /// Why the last press was not computed here. A program that compares pages
    /// reports it.
    #[cfg(not(target_arch = "wasm32"))]
    pub unpredicted: Option<Unpredicted>,
    pending: Vec<Pending>,
    /// The values per tab of every instance, whether or not a page shows it.
    session_local: Vec<SessionOverlay>,
    unshown: Vec<session::Unshown>,
    /// The fields that called verbs wrote in each instance of a space.
    given: PlanTable<(Vec<u8>, [u8; 32]), PlanSet<FieldUse>>,
    // Only paints register templates. Changes queued between paints
    // survive a failed publication and precede the next diff.
    staged: Vec<Change>,
    session: Option<BrowserSession>,
    /// The identifier of the first session. It names the rows that this core
    /// computes or predicts, so they keep their identity on the page when a
    /// reconnect starts another session.
    first_session: Vec<u8>,
    // Catch-ups carry no session ID. Keep the retired ID until a First
    // names the new session, even across several interrupted reconnects.
    session_id_pending: bool,
    last_sequence: u64,
    last_event: u32,
    // A submission can reuse only a fully published paint at this cut.
    painted: Option<(u64, i64)>,
    /// Whether the next paint tells the person that a typed text is gone.
    text_lost: bool,
    counters: EvalCounters,
    /// The bound that refused the last delivery or paint, where the viewer
    /// may learn it.
    limit: Option<(&'static str, u64)>,
    /// Whether the last delivery held a plan that this core does not admit.
    unreadable: bool,
}

impl BrowserCore {
    /// Takes the name and value of the bound that refused the last call.
    ///
    /// Every page can hold the same number of plans. Any other bound depends
    /// on every row the paint was given, so it has a name only for a viewer
    /// who may see all of them (READ-20).
    pub fn take_limit(&mut self) -> Option<(&'static str, u64)> {
        self.limit.take()
    }

    /// Whether the last call failed because this core does not admit a plan that
    /// the server sent. A newer core may know what the plan contains.
    pub fn take_unreadable_plan(&mut self) -> bool {
        std::mem::take(&mut self.unreadable)
    }

    fn install_plans(
        &mut self,
        plans: &mut PlanMap<PlanHash, SharedPlan>,
        incoming: Vec<PlanBytes>,
    ) -> Result<(), Refusal> {
        // Charge each executable once. A delivery can fail after verification,
        // so the committed plan table decides which charges carry forward.
        self.plan_bytes.retain(|hash, _| plans.contains_key(hash));
        for entry in &incoming {
            if !plans.contains_key(&entry.hash) {
                self.plan_bytes.insert(entry.hash, entry.bytes.len());
                if self.plan_bytes.len() > MAX_PLANS {
                    self.limit = Some(("plans", MAX_PLANS as u64));
                    return Err(Refusal::Limit);
                }
            }
        }
        if self.plan_bytes.values().sum::<usize>() > MAX_INSTALLED_BYTES {
            self.limit = Some(("plan-bytes", MAX_INSTALLED_BYTES as u64));
            return Err(Refusal::Limit);
        }
        let result = install_plans(plans, incoming);
        match result {
            Err(Refusal::Limit) => self.limit = Some(("plans", MAX_PLANS as u64)),
            Err(_) => self.unreadable = true,
            Ok(()) => {}
        }
        result
    }

    /// Interns one authenticated session-local label class supplied by the host.
    pub fn install_label(
        &mut self,
        id: u32,
        label: commonfabric_core_kernel::Label,
    ) -> Result<(), Refusal> {
        if id == 0 || (self.classes.len() >= MAX_ROWS && !self.classes.contains_key(&id)) {
            return Err(Refusal::Limit);
        }
        let label = self.labels.intern(label).map_err(|_| Refusal::Refused)?;
        if self
            .classes
            .get(&id)
            .is_some_and(|previous| previous != &label)
        {
            return Err(Refusal::InvalidInput);
        }
        self.classes.insert(id, label);
        Ok(())
    }

    /// The last confirmed child windows for this subscription, in wire order.
    pub fn confirmed_mounts(&self, id: u32) -> Option<&[views::Mount]> {
        self.snapshots.get(&id)?.policy.mounts.as_deref()
    }

    /// Returns the digests of the plans admitted to this core. Of the pattern
    /// that the subscription `shown` shows, only the version it shows is one of
    /// them: changes for another version would not fit its view.
    pub fn held_plan_hashes(&self, shown: Option<u32>) -> impl Iterator<Item = PlanHash> + '_ {
        let lineage = |plan: &InstalledPlan| plan.verified().executable().header.lineage;
        let shown = shown.and_then(|id| self.snapshots.get(&id)).map(|view| {
            let hash = view.request.plan;
            (hash, lineage(&self.plans[&hash]))
        });
        self.plans
            .iter()
            .filter(move |(hash, plan)| {
                shown.is_none_or(|(own, pattern)| **hash == own || lineage(plan) != pattern)
            })
            .map(|(&hash, _)| hash)
    }

    /// Installs a baseline and its label dictionary entries as one delivery.
    pub fn first_with_labels(
        &mut self,
        first: First,
        classes: Vec<(u32, commonfabric_core_kernel::Label)>,
    ) -> Result<(), Refusal> {
        self.first_with_support(first, vec![], classes)
    }

    /// Installs handler support separately from the rows used to evaluate views.
    pub fn first_with_support(
        &mut self,
        first: First,
        support: Vec<ConfirmedRow>,
        classes: Vec<(u32, commonfabric_core_kernel::Label)>,
    ) -> Result<(), Refusal> {
        self.first_with_views(first, support, classes, Default::default())
    }

    pub fn first_with_views(
        &mut self,
        first: First,
        support: Vec<ConfirmedRow>,
        classes: Vec<(u32, commonfabric_core_kernel::Label)>,
        changes: views::Changes,
    ) -> Result<(), Refusal> {
        self.require_sequence(first.sequence)?;
        let reconnect = self.starts_new_dictionary(&first)?;
        self.with_labels(reconnect, |core| {
            for (id, label) in classes {
                core.install_label(id, label)?;
            }
            core.baseline(first, support, changes)
        })
    }

    /// Checks the session binding and returns whether a replacement can
    /// expose a different set of label atoms to the same viewer.
    fn starts_new_dictionary(&self, first: &First) -> Result<bool, Refusal> {
        let Some(current) = &self.session else {
            return Ok(false);
        };
        if current.principal != first.session.principal {
            return Err(Refusal::Refused);
        }
        if current.id == first.session.id {
            if self.session_id_pending {
                return Err(Refusal::InvalidInput);
            }
            return Ok(false);
        }
        let old = self.snapshots.get(&first.subscription.id);
        if (self.session_id_pending && self.snapshots.is_empty())
            || old.is_some_and(|s| first.request_id > s.latest_request_id)
        {
            return Ok(true);
        }
        // A live First or a new sibling names the session whose dictionary
        // the catch-up extended. Other subscriptions can still be waiting.
        if self.session_id_pending {
            return Ok(false);
        }
        Err(if old.is_some() {
            Refusal::InvalidInput
        } else {
            Refusal::Refused
        })
    }

    /// Returns the values that this tab gave to its own fields, for each
    /// subscription whose views read such a field. The server computes those
    /// views, and a new session starts without the values (CLIENT-7).
    ///
    /// For fields that the server reads, the tab forgets a selected row and
    /// a value with more confidentiality than its field declares, so a handler
    /// cannot act on something the page no longer shows. A value that an event
    /// can have replaced stays, as do values too large to send.
    pub fn resume_session(&mut self) -> Vec<(u32, SessionFields)> {
        let ids = self.snapshots.keys().copied().collect::<Vec<_>>();
        ids.into_iter()
            .filter_map(|id| self.resumed(id, true))
            .collect()
    }

    /// As `resume_session`, for one view that subscribes again in the same
    /// session, for example because its pattern has a new version. The tab
    /// keeps every value.
    pub fn resume_view(&mut self, id: u32) -> Option<(u32, SessionFields)> {
        self.snapshots.contains_key(&id).then_some(())?;
        self.resumed(id, false)
    }

    fn resumed(&mut self, id: u32, ended: bool) -> Option<(u32, SessionFields)> {
        let values = self.resume_fields(id, ended);
        Some((id, values.unwrap_or(Some(Default::default()))?))
    }

    /// Returns nothing if no view of the subscription reads an edited field.
    /// A tab whose session has `ended` keeps its local drafts.
    fn resume_fields(&mut self, id: u32, ended: bool) -> Result<Option<SessionFields>, Refusal> {
        let policy = self.delivery_policy(id)?;
        let snapshot = &self.snapshots[&id];
        let request = snapshot.request.clone();
        let installed = self.plans[&request.plan].clone();
        let verified = installed.verified();
        let views = views::browser_controllers(
            verified.executable(),
            &policy,
            request.view,
            snapshot.evaluated_views(),
        );
        if ended {
            self.forget_removed(&request, &policy, verified.header.lineage)?;
        }
        let inputs = views::session_fields(verified.executable(), &policy, views.into_iter());
        // A new version can move the view to the server. Its first result
        // needs the public text typed into the view that ran in the browser.
        let local = views::session_fields(
            verified.executable(),
            &policy,
            std::iter::once(request.view),
        );
        let input = |edit: &Staged| match &edit.change {
            RowChange::Set(key, field, _) => {
                let input = FieldUse {
                    relation: key.relation,
                    field: *field,
                };
                (inputs.contains(&input) || local.contains(&input)).then(|| (key.clone(), *field))
            }
            _ => None,
        };
        // The server may already have run a pending event, or will run it with
        // the values that the event carries.
        let replaceable = |overlay: &SessionOverlay, input: &FieldUse| {
            overlay.uncertain.contains(input)
                || self.pending.iter().any(|event| {
                    event.ordinal > overlay.ordinal
                        && overlay.reaches(event)
                        && event.session_writes.contains(input)
                })
        };
        let mut edited = PlanKeys::new();
        let mut found = false;
        let lineage = verified.header.lineage;
        let ours =
            |overlay: &SessionOverlay| overlay.belongs(&request.space, &request.instance, lineage);
        for overlay in self.session_local.iter().filter(|overlay| ours(overlay)) {
            for (key, field) in overlay.edits.iter().filter_map(input) {
                let input = FieldUse {
                    relation: key.relation,
                    field,
                };
                if inputs.contains(&input) {
                    found = true;
                } else if !overlay.typed {
                    continue;
                }
                if !replaceable(overlay, &input) {
                    edited.insert((key, field));
                }
            }
        }
        if !found && edited.is_empty() {
            return Ok(None);
        }
        let mut values = PlanTable::new();
        let browser = self.session.clone().ok_or(Refusal::Missing)?;
        let identity = prediction_identity(&self.first_session);
        let (session, _) = policy.session(&browser, 0, &self.labels)?;
        let world = self.world(&request, &policy)?;
        let authority = PlanTable::new();
        let bindings = PlanTable::new();
        let evaluator = Evaluator::new(
            &verified, &world, &session, &identity, &bindings, &authority,
        );
        let mut lost = PlanKeys::new();
        for (key, field) in edited {
            let input = FieldUse {
                relation: key.relation,
                field,
            };
            let Some(value) = world.rows.get(&key).and_then(|row| row.fields.get(&field)) else {
                continue;
            };
            // A local edit can have a public value in a private field. The
            // tab keeps it across a reconnect without stating it to the server.
            let remote = inputs.contains(&input);
            if !remote
                && !world
                    .field_labels
                    .get(&(key.relation, field))
                    .is_some_and(|label| self.labels.is_public(label))
            {
                continue;
            }
            // The browser alone shows the draft of such an editor.
            if views::guarded_editor(&evaluator, &policy, &input, &mut self.labels) {
                continue;
            }
            // The message carries no labels, so every read of the field has to
            // add those of the value again. A row that the value names has not
            // been sent to the new session yet.
            let label = views::joined(value, &self.labels)?;
            let declared = world.field_labels.get(&(key.relation, field));
            let declared = declared.and_then(|label| self.labels.resolve(label).ok());
            let kept = declared.is_some_and(|declared| {
                draft_fits(&label.confidentiality, declared.confidentiality())
            });
            if refers_to_row(value) || !kept {
                if remote {
                    lost.insert((key, field));
                }
            } else {
                values.insert((key, field), value.clone());
            }
        }
        if !found && values.is_empty() {
            return Ok(None);
        }
        if ended && !lost.is_empty() {
            for overlay in &mut self.session_local {
                if ours(overlay) {
                    overlay
                        .edits
                        .retain(|edit| input(edit).is_none_or(|slot| !lost.contains(&slot)));
                }
            }
            self.session_local.retain(|state| !state.edits.is_empty());
        }
        session_payload(verified.executable(), values, &mut self.labels).map(Some)
    }

    /// Clears the references of this tab that lead to a missing row. A new
    /// session does not know that the tab has them, so nothing would tell the tab
    /// again that the row is missing.
    fn forget_removed(
        &mut self,
        request: &BrowserSubscription,
        policy: &BrowserPolicy,
        lineage: LineageId,
    ) -> Result<(), Refusal> {
        if policy.removed.is_empty() || self.session_local.is_empty() {
            return Ok(());
        }
        let held = self.world(request, policy)?.held;
        let forget = |key: &crate::RowKey, field: FieldId, value: &mut Datum| {
            if let Some((shown, reference)) = held.get(&(key.clone(), field))
                && value == reference
            {
                *value = shown.clone();
            }
        };
        for overlay in &mut self.session_local {
            if !overlay.belongs(&request.space, &request.instance, lineage) {
                continue;
            }
            for edit in &mut overlay.edits {
                match &mut edit.change {
                    RowChange::Set(key, field, value) => forget(key, *field, value),
                    RowChange::Create(key, row) => {
                        for (field, value) in row.fields.iter_mut() {
                            forget(key, *field, value);
                        }
                    }
                    _ => {}
                }
            }
        }
        Ok(())
    }

    /// Says whether the server of the current session offers `called-values`. An
    /// earlier server refuses an event that has a value of a called instance.
    pub fn send_called_values(&mut self, offered: bool) {
        self.called_values = offered;
    }

    /// Says whether the server of the current session offers
    /// `unanswered-events`. To an earlier server an event goes only with all its
    /// values (CLIENT-53). That includes the events that name others already.
    pub fn name_unanswered_events(&mut self, offered: bool) {
        self.unanswered_events = offered;
        if !offered {
            for event in &mut self.pending {
                if let Some(sent) = &mut event.sent {
                    sent.again = true;
                }
            }
            self.state_again();
        }
    }

    /// Marks the start of a new socket session before its first delivery.
    pub fn reconnect(&mut self) {
        #[cfg(test)]
        {
            self.local_models = Default::default();
        }
        self.session_id_pending = self.session.is_some() || !self.snapshots.is_empty();
        for snapshot in self.snapshots.values_mut() {
            snapshot.awaiting_resume = true;
        }
        for unshown in &mut self.unshown {
            unshown.lost = true;
        }
    }

    /// Applies a frame and its label dictionary entries as one delivery.
    pub fn frame_with_labels(
        &mut self,
        frame: Frame,
        classes: Vec<(u32, commonfabric_core_kernel::Label)>,
    ) -> Result<(), Refusal> {
        self.frame_with_views(frame, classes, Default::default())
    }

    pub fn frame_with_views(
        &mut self,
        frame: Frame,
        classes: Vec<(u32, commonfabric_core_kernel::Label)>,
        views: views::Frames,
    ) -> Result<(), Refusal> {
        self.frame_from_host(frame, classes, views, None)
    }

    /// A frame that answers an outcome query can follow a baseline with
    /// the press's writes already in it. A retry of the press is a live frame.
    pub fn frame_from_host(
        &mut self,
        frame: Frame,
        classes: Vec<(u32, commonfabric_core_kernel::Label)>,
        views: views::Frames,
        queried: Option<&[bool]>,
    ) -> Result<(), Refusal> {
        self.require_sequence(frame.sequence)?;
        self.with_labels(false, |core| {
            for (id, label) in classes {
                core.install_label(id, label)?;
                // A frame extends each touched baseline, even if a sibling
                // has already established a new session dictionary.
                for delta in &frame.deltas {
                    if let Some(previous) = core
                        .snapshots
                        .get(&delta.subscription)
                        .and_then(|snapshot| snapshot.classes.get(&id))
                        && previous != &core.classes[&id]
                    {
                        return Err(Refusal::InvalidInput);
                    }
                }
            }
            core.advance_frame(frame, views, queried)
        })
    }

    fn with_labels(
        &mut self,
        reconnect: bool,
        apply: impl FnOnce(&mut Self) -> Result<(), Refusal>,
    ) -> Result<(), Refusal> {
        let previous = if reconnect {
            std::mem::take(&mut self.classes)
        } else {
            self.classes.clone()
        };
        let result = apply(self);
        if result.is_err() {
            self.classes = previous;
        }
        result
    }

    /// Installs a verified baseline and stages the corresponding view changes.
    pub fn first(&mut self, first: First) -> Result<(), Refusal> {
        self.first_with_labels(first, vec![])
    }

    fn baseline(
        &mut self,
        mut first: First,
        mut support: Vec<ConfirmedRow>,
        changes: views::Changes,
    ) -> Result<(), Refusal> {
        if self
            .snapshots
            .get(&first.subscription.id)
            .is_some_and(|old| !first.policy.succeeds(&old.policy))
        {
            return Err(Refusal::Refused);
        }
        if self
            .snapshots
            .get(&first.subscription.id)
            .is_some_and(|old| {
                old.request.space != first.subscription.space
                    || old.request.instance != first.subscription.instance
                    || first.space_position < old.space_position
                    || first.user_position < old.user_position
            })
        {
            return Err(Refusal::InvalidInput);
        }
        let mut plans = self.plans.clone();
        self.install_plans(&mut plans, first.plans)?;
        let request = first.subscription;
        if let Ok(id) = request.instance.as_slice().try_into() {
            first.policy.instance = id;
        }
        if self.snapshots.len() >= MAX_SUBSCRIPTIONS && !self.snapshots.contains_key(&request.id) {
            return Err(Refusal::Limit);
        }
        let plan = plans.get(&request.plan).ok_or(Refusal::Missing)?.verified();
        if !plan.interface.module_policies.is_empty() {
            first
                .policy
                .bind_space(&request.space, &first.session.principal)?;
        }
        let support_ids = support.iter().map(|r| image::parse_id(&r.row.id)).collect();
        first.rows.append(&mut support);
        if !plan.executable().views.contains_key(&request.view) || first.rows.len() > MAX_ROWS {
            return Err(Refusal::InvalidInput);
        }
        let decoded = image::Refresh::first(&first.rows)?.decode(
            &first.policy,
            plan.executable(),
            &mut self.labels,
            &self.classes,
        )?;
        let id = request.id;
        if first.request_id == 0 {
            return Err(Refusal::InvalidInput);
        }
        let old = self.snapshots.get(&id);
        let mut latest_request_id = first.request_id;
        if let Some(old) = old
            && first.request_id <= old.latest_request_id
        {
            // A live resync reuses the transport's last confirmed request.
            if old.awaiting_resume
                || first.request_id != old.confirmed_request_id
                || old.request != request
            {
                return Err(Refusal::InvalidInput);
            }
            latest_request_id = old.latest_request_id;
        }
        let mut views = views::Image::new();
        views::apply(&mut views, &changes)?;
        let delivered = views::restore(plan.executable(), &views, &mut self.labels)?;
        let (deadlines, classes) =
            self.snapshot_labels(&decoded.index, &first.policy, &views, None, &plans)?;
        let confirmed = image::Confirmed::new(plan.executable(), first.rows)?;
        let snapshot = Snapshot {
            // The numbers of the audiences can belong to another session.
            clearance_changed: old.is_some(),
            held_lists: views::held_lists(plan.executable(), &first.policy, request.view, &views),
            views,
            delivered,
            policy: first.policy,
            classes,
            awaiting_resume: false,
            needs_paint: old.is_some(),
            rights: None,
            confirmed_request_id: first.request_id,
            latest_request_id,
            request,
            confirmed,
            decoded,
            support: support_ids,
            deadlines,
            space_position: first.space_position,
            user_position: first.user_position,
        };
        if self.watermarks.len() >= MAX_ROWS
            && !self.watermarks.contains_key(&snapshot.request.space)
        {
            return Err(Refusal::Limit);
        }
        advance(&mut self.watermarks, &snapshot);
        // A replacement can also open a session for callers that deliver
        // the new baseline directly. Only mark siblings after validation.
        if !self.session_id_pending && self.session.as_ref().is_some_and(|s| s != &first.session) {
            self.reconnect();
        }
        self.presence.retain(|(sub, _), _| *sub != id);
        let mut replaced = self.snapshots.insert(id, snapshot);
        let rights = replaced.as_mut().and_then(|old| old.rights.take());
        self.snapshots.get_mut(&id).expect("replacement").rights = rights;
        if replaced.as_ref().is_some_and(|old| {
            let next = &self.snapshots[&id];
            old.request.space != next.request.space
                || old.request.instance != next.request.instance
                || old.request.plan != next.request.plan
                || old.request.view != next.request.view
        }) {
            // The next paint keeps the emptied page. No gesture from an earlier
            // page gets past it to the new view.
            self.trees.remove(id);
            self.subscriptions.unsubscribe(id, &mut self.staged);
            self.drop_misfits(id, &plans[&self.snapshots[&id].request.plan].verified());
        }
        self.painted = None;
        if self.session.is_none() {
            self.first_session.clone_from(&first.session.id);
        }
        self.session = Some(first.session);
        self.session_id_pending = false;
        self.adopt_unshown(&plans);
        self.plans = plans;
        self.last_sequence = first.sequence;
        self.rebase();
        Ok(())
    }

    /// Drops the edits of the tab that have no place in the version of the
    /// pattern that the subscription `id` shows now.
    fn drop_misfits(&mut self, id: u32, plan: &crate::VerifiedPlan) {
        let request = &self.snapshots[&id].request;
        let pending = &self.pending;
        let mut lost = PlanTable::new();
        for local in &mut self.session_local {
            if !local.belongs(&request.space, &request.instance, plan.header.lineage) {
                continue;
            }
            let current = local.plan == request.plan;
            // A press can have saved the text. If the server refuses it, the
            // page says so.
            let sent: PlanKeys<FieldUse> = (pending.iter())
                .filter(|event| event.ordinal > local.ordinal && local.reaches(event))
                .flat_map(|event| event.session_writes.iter().cloned())
                .chain(local.uncertain.iter().cloned())
                .collect();
            let typed = local.typed;
            local.edits.retain(|edit| {
                let keep = current || fits(plan, edit);
                if let RowChange::Set(key, field, value) = &edit.change {
                    let slot = FieldUse {
                        relation: key.relation,
                        field: *field,
                    };
                    let value = match &*value.value {
                        Value::Some(content) => content,
                        _ => value,
                    };
                    let text = !keep
                        && matches!(&*value.value, Value::Text(text)
                        if !text.index_key().is_empty())
                        && !sent.contains(&slot);
                    // Only the last edit of a field had an effect.
                    lost.insert((key.clone(), *field), typed && text);
                }
                keep
            });
        }
        self.text_lost |= lost.into_values().any(|text| text);
    }

    /// Applies a frame atomically and replays remaining pending events.
    pub fn frame(&mut self, frame: Frame) -> Result<(), Refusal> {
        self.advance_frame(frame, Default::default(), None)
    }

    fn advance_frame(
        &mut self,
        frame: Frame,
        mut changes: views::Frames,
        queried: Option<&[bool]>,
    ) -> Result<(), Refusal> {
        self.require_sequence(frame.sequence)?;
        if queried.is_some_and(|flags| flags.len() != frame.settlements.len()) {
            return Err(Refusal::InvalidInput);
        }
        let mut answers = PlanSet::new();
        let mut plans = self.plans.clone();
        self.install_plans(&mut plans, frame.plans)?;
        let mut replacement = PlanMap::new();
        let mut returned = vec![];
        for mut delta in frame.deltas {
            for result in std::mem::take(&mut delta.session) {
                // The fields and the lists of one event arrive apart.
                let known = returned.iter_mut().find(|known: &&mut SessionResult| {
                    known.event == result.event && known.called == result.called
                });
                match known {
                    None => returned.push(result),
                    Some(known) if known.plan == result.plan => {
                        known.changes.join(result.changes)?;
                    }
                    Some(_) => return Err(Refusal::InvalidInput),
                }
            }
            let Some(snapshot) = self.snapshots.get(&delta.subscription) else {
                return Err(Refusal::Missing);
            };
            if delta
                .request_id
                .is_some_and(|id| id <= snapshot.latest_request_id)
                || delta.space_position < snapshot.space_position
                || delta.user_position < snapshot.user_position
                || replacement.contains_key(&delta.subscription)
            {
                return Err(Refusal::InvalidInput);
            }
            let plan = plans[&snapshot.request.plan].verified();
            let computed = delta.policy.as_ref().map(|policy| &policy.computed);
            let dropped = computed.filter(|computed| {
                let mut finished = snapshot.views.keys();
                finished.any(|(view, _)| computed.contains(view))
            });
            let edits = changes.remove(&delta.subscription);
            let edits = edits.or_else(|| dropped.map(|_| Default::default()));
            let views = if let Some(edits) = edits {
                let mut next = snapshot.views.clone();
                views::apply(&mut next, &edits)?;
                if let Some(computed) = dropped {
                    views::drop_computed(&mut next, computed);
                }
                let delivered = views::restore_delta(
                    plan.executable(),
                    &next,
                    &mut self.labels,
                    Some((&snapshot.views, &snapshot.delivered, &edits)),
                )?;
                Some((next, delivered))
            } else {
                None
            };
            let refresh = snapshot
                .decoded
                .refresh(&snapshot.confirmed, &delta.edits)?;
            if let Some(policy) = &mut delta.policy {
                policy.instance = snapshot.policy.instance;
                lookups::complete(&mut policy.looked_up, &snapshot.policy.looked_up);
                if !plan.interface.module_policies.is_empty() {
                    policy.bind_space(
                        &snapshot.request.space,
                        &self.session.as_ref().ok_or(Refusal::Missing)?.principal,
                    )?;
                }
            }
            let policy = delta.policy.as_ref().unwrap_or(&snapshot.policy);
            if !policy.succeeds(&snapshot.policy) {
                return Err(Refusal::Refused);
            }
            let (deadlines, classes) = self.snapshot_labels(
                &refresh.index,
                policy,
                views.as_ref().map_or(&snapshot.views, |(next, _)| next),
                Some(snapshot),
                &plans,
            )?;
            let mut support = snapshot.support.clone();
            for edit in &delta.edits {
                match edit {
                    RowEdit::PutSupport(row) => {
                        support.insert(image::parse_id(&row.row.id));
                    }
                    RowEdit::Remove { id, .. } => {
                        support.remove(&image::parse_id(id));
                    }
                    RowEdit::Put(row) => {
                        support.remove(&image::parse_id(&row.row.id));
                    }
                }
            }
            let decoded = refresh.decode(policy, plan.executable(), &mut self.labels, &classes)?;
            replacement.insert(
                delta.subscription,
                Replacement {
                    decoded,
                    classes,
                    delta,
                    views,
                    support,
                    deadlines,
                },
            );
        }
        if !changes.is_empty() {
            return Err(Refusal::InvalidInput);
        }
        let mut rejected = PlanMap::new();
        let mut completed = PlanSet::new();
        let mut undisclosed = PlanSet::new();
        let mut recovered = PlanMap::new();
        // The rows that take the place of predicted ones in the scene, and those
        // of them that are the same rows.
        let mut replaced = PlanMap::new();
        let mut rekeys = PlanMap::new();
        let mut retained = PlanSet::new();
        let mut differing = PlanMap::new();
        let mut finalized = Vec::new();
        let mut called = Vec::new();
        let mut named = Vec::new();
        let mut again = Vec::new();
        let mut seen = PlanSet::new();
        for (position, settlement) in frame.settlements.into_iter().enumerate() {
            if !seen.insert(settlement.id.clone()) {
                return Err(Refusal::InvalidInput);
            }
            let Some(index) = self
                .pending
                .iter()
                .position(|pending| pending.id == settlement.id)
            else {
                continue;
            };
            match settlement.outcome {
                Outcome::Committed => {
                    let queried = queried.is_some_and(|flags| flags[position]);
                    if queried {
                        answers.insert(settlement.id.clone());
                    }
                    let unresolved = self.pending[index].unresolved(&completed, &retained, &rekeys);
                    let mut mapped = PlanMap::new();
                    let mut confirmed = PlanSet::new();
                    for allocation in settlement.allocations {
                        let key = (allocation.site, allocation.ordinal);
                        let id = image::parse_id(&allocation.confirmed);
                        if mapped.insert(key, id).is_some() || !confirmed.insert(id) {
                            return Err(Refusal::InvalidInput);
                        }
                    }
                    // Resolve provisional references in recovered session
                    // edits against the same allocation map as predictions.
                    let event = &self.pending[index];
                    let replay = if unresolved {
                        None
                    } else if let Some(handler) = event.confirmed_mixed
                        && event.edits.is_empty()
                    {
                        self.committed_session(index, handler, queried).ok()
                    } else {
                        None
                    };
                    let event = &self.pending[index];
                    let allocations = match &replay {
                        Some(run) => run.observations.allocations.clone(),
                        None => event.allocations.clone(),
                    };
                    // A resumed connection can already hold the confirmed
                    // rows in its first frame when the outcome arrives.
                    let decoded = replacement
                        .get(&event.subscription)
                        .map(|next| &next.decoded)
                        .or_else(|| self.snapshots.get(&event.subscription).map(|s| &s.decoded));
                    if let Some(decoded) = decoded {
                        event.retain_elements(decoded, &mapped, &mut retained);
                    }
                    let edits = replay.as_ref().map_or(&event.edits, |run| &run.changes);
                    let plan = self.plans[&event.plan].verified();
                    let same = event.varied.is_none()
                        && matching::same_places(plan.executable(), edits, &allocations, &mapped);
                    for (&id, made) in &allocations {
                        if let Some(&new) = mapped.get(&(made.site, made.ordinal)) {
                            replaced.insert(id, new);
                            if same {
                                rekeys.insert(id, new);
                            }
                        }
                    }
                    if !same {
                        differing.insert(settlement.id.clone(), confirmed.clone());
                    }
                    let replay = replay.map(|run| run.changes);
                    let event = &self.pending[index];
                    let (hash, owner) = (event.plan, self.session_owner(event));
                    let mut own = None;
                    for result in returned.iter().filter(|r| r.event == settlement.id) {
                        if result.called.is_none() || result.plan == hash && result.called == owner
                        {
                            own = Some(result);
                        } else {
                            // A handler of the event called a verb of this instance.
                            called.push((index, result.clone()));
                        }
                    }
                    if let Some(result) = own.filter(|result| result.plan == hash) {
                        named.push((index, result));
                        let event = &self.pending[index];
                        let mut edits = match replay {
                            Some(edits) => edits,
                            None if unresolved => vec![],
                            None => event.edits.clone(),
                        };
                        // Discard aliases from the browser's own run before
                        // accepting session values supplied by the server.
                        if let Some(confirmed) = differing.get_mut(&settlement.id) {
                            matching::forget_rows(
                                plan.executable(),
                                &mut edits,
                                confirmed,
                                &self.labels.public(),
                            );
                        }
                        if let Some(mut lost) =
                            self.replace_session(index, result, &allocations, &mut edits)
                        {
                            // A later press can still name a tab row that lost
                            // a required reference. It can choose a stored row
                            // by its confirmed name independently of this press.
                            if let Some(discarded) = differing.get_mut(&settlement.id) {
                                discarded.retain(|id| !confirmed.contains(id));
                                lost.extend(std::mem::take(discarded));
                            }
                            let returned = result.changes.fields.is_some();
                            let returned = returned && result.changes.kept.is_empty();
                            recovered.insert(settlement.id.clone(), (edits, lost, returned));
                        }
                    } else if let Some(edits) = replay {
                        recovered.insert(settlement.id.clone(), (edits, PlanSet::new(), false));
                    }
                    // A gesture can still name an earlier replay's provisional row.
                    for dependent in &self.pending {
                        for (&id, origin) in &dependent.causes {
                            let made = &origin.creation;
                            if origin.event == settlement.id
                                && let Some(&new) = mapped.get(&(made.site, made.ordinal))
                            {
                                replaced.insert(id, new);
                                if same {
                                    rekeys.insert(id, new);
                                }
                            }
                        }
                    }
                    completed.insert(settlement.id);
                }
                Outcome::Refused(reason) => {
                    rejected.insert(settlement.id, reason);
                }
                Outcome::Fault => {
                    rejected.insert(settlement.id, Reason::new(ReasonClass::Unavailable));
                }
                Outcome::PlanChanged => {
                    rejected.insert(settlement.id, Reason::new(ReasonClass::StaleRender));
                }
                Outcome::Undisclosed => {
                    undisclosed.insert(settlement.id);
                }
                Outcome::NotRun(reason) => {
                    // The server lacks a value that this browser gets or has.
                    if self.pending[index].sent.is_some()
                        && reason.class() == ReasonClass::Dependency
                    {
                        again.push(settlement.id);
                    } else {
                        rejected.insert(settlement.id, reason);
                    }
                }
                Outcome::Busy => {}
            }
        }
        // Stage the only remaining fallible writes before consuming pending
        // events. Until then a failed frame leaves every replay unchanged.
        self.stage_rows(&mut replacement)?;
        for (index, result) in named {
            self.note_given(index, result);
        }
        for (index, result) in called {
            self.called_session(index, result);
        }
        // This browser also gives up the events that depend on a rejected one.
        for entry in &self.pending {
            let mut needs = entry.dependencies.iter();
            if !undisclosed.contains(&entry.id) && needs.any(|id| rejected.contains_key(id)) {
                let reason = || Reason::new(ReasonClass::Dependency);
                rejected.entry(entry.id.clone()).or_insert_with(reason);
            }
        }
        // In the order of the events, so that what the last one left counts.
        for index in 0..self.pending.len() {
            let event = &self.pending[index];
            let id = &event.id;
            let hidden = undisclosed.contains(id);
            let refused = rejected.contains_key(id);
            if !hidden && !refused && !completed.contains(id) {
                continue;
            }
            let results: Vec<_> = returned.iter().filter(|left| left.event == *id).collect();
            let lost = !refused
                && results.is_empty()
                && (hidden || answers.contains(id) || event.lacks_results());
            let id = id.clone();
            self.answer_named(&id, (!lost).then_some(&results[..]), &plans);
        }
        let mut pending = Vec::new();
        // The loop below discards the allocations of rejected events.
        // First remove their rows from the saved values of later presses.
        if !self.waiting.is_empty() && (!rejected.is_empty() || !undisclosed.is_empty()) {
            for entry in &self.pending {
                if !undisclosed.contains(&entry.id) && !rejected.contains_key(&entry.id) {
                    continue;
                }
                let mut lost = entry.varied.clone().unwrap_or_default();
                lost.extend(entry.allocations.keys().copied());
                for press in &mut self.waiting {
                    press.forget(
                        entry,
                        &plans[&entry.plan].verified(),
                        &lost,
                        &self.labels.public(),
                    );
                }
            }
        }
        for mut entry in std::mem::take(&mut self.pending) {
            if undisclosed.contains(&entry.id) {
                for overlay in &mut self.session_local {
                    overlay.doubt(&entry);
                }
                continue;
            }
            entry.dependencies.retain(|id| !undisclosed.contains(id));
            if entry.unresolved(&completed, &retained, &rekeys) {
                // The server alone knows the place in which it created a row.
                // Its answer decides whether the event counts (CLIENT-46).
                entry.handler = None;
                entry.confirmed_mixed = None;
                entry.known = false;
                entry.edits.clear();
                entry.allocations.clear();
            }
            if rejected.contains_key(&entry.id) {
                continue;
            }
            if entry
                .dependencies
                .iter()
                .any(|id| rejected.contains_key(id))
            {
                rejected.insert(entry.id, Reason::new(ReasonClass::Dependency));
            } else if completed.contains(&entry.id) {
                if let Some((key, field)) = &entry.remote_reset {
                    for overlay in &mut self.session_local {
                        if overlay.ordinal < entry.ordinal && overlay.reaches(&entry) {
                            overlay.edits.retain(|edit| {
                                !matches!(&edit.change, RowChange::Set(k, f, _) if k == key && f == field)
                            });
                        }
                    }
                    self.session_local.retain(|state| !state.edits.is_empty());
                }
                let verified = plans[&entry.plan].verified();
                let plan = verified.executable();
                let mut lost = entry.varied.take().unwrap_or_default();
                let mut returned = false;
                if let Some((edits, missing, all)) = recovered.remove(&entry.id) {
                    lost.extend(missing);
                    (entry.edits, returned) = (edits, all);
                } else {
                    for overlay in &mut self.session_local {
                        overlay.doubt(&entry);
                    }
                    if entry.lacks_results() {
                        if answers.contains(&entry.id) {
                            // Replaying on the new baseline can count this press
                            // twice. Keep the tab as it was before it (CLIENT-144).
                            // A waiting press would reuse the value from before the
                            // commit, even if the handler cleared it (CLIENT-141).
                            for press in &mut self.waiting {
                                press.over |= press.earlier.contains(&entry.id);
                            }
                            entry.edits.retain(|edit| {
                                if !edit.is_session(plan) {
                                    return true;
                                }
                                if let RowChange::Create(key, _) = &edit.change {
                                    lost.insert(key.id);
                                }
                                false
                            });
                        }
                        let event = entry.id.clone();
                        self.staged.push(Change::Unreturned { event });
                    }
                }
                let public = self.labels.public();
                let confirmed = differing.remove(&entry.id);
                if confirmed.is_some() {
                    lost.extend(matching::created_ids(plan, &entry.edits));
                }
                matching::forget_rows(plan, &mut entry.edits, &mut lost, &public);
                if let Some(mut confirmed) = confirmed {
                    // A replay after reconnect can find the stored copy before
                    // the provisional one. Only the event's own run can have
                    // mistaken it for its choice. A later press can choose it.
                    matching::forget_rows(plan, &mut entry.edits, &mut confirmed, &public);
                }
                // An immediate tab gesture can copy a provisional choice before
                // this answer arrives. It has no pending event of its own.
                if !lost.is_empty() || !rekeys.is_empty() {
                    for local in &mut self.session_local {
                        if local.ordinal > entry.ordinal
                            && local.space == entry.space
                            && local.plan == entry.plan
                            && local.instance == entry.instance
                        {
                            matching::forget_rows(plan, &mut local.edits, &mut lost, &public);
                            rekey_edits(&mut local.edits, &rekeys);
                        }
                    }
                }
                if !lost.is_empty() {
                    for press in &mut self.waiting {
                        press.forget(&entry, plan, &lost, &public);
                    }
                }
                rekey_edits(&mut entry.edits, &rekeys);
                let snapshot = &self.snapshots[&entry.subscription];
                let mut edits = entry.edits;
                edits.retain(|edit| {
                    edit.is_session(&verified)
                        || (entry.plan != snapshot.request.plan
                            && slots::bound_user_edit(
                                &verified,
                                &snapshot.policy,
                                &entry.instance,
                                edit,
                            ))
                });
                if !edits.is_empty() {
                    finalized.push(SessionOverlay {
                        ordinal: entry.ordinal,
                        space: entry.space,
                        instance: entry.instance,
                        plan: entry.plan,
                        lineage: entry.lineage,
                        edits,
                        returned,
                        typed: false,
                        uncertain: Default::default(),
                    });
                }
            } else {
                entry.dependencies.retain(|id| !completed.contains(id));
                for (&old, &new) in &rekeys {
                    if entry.causes.remove(&old).is_some() {
                        let rows = entry.lists.values_mut().flatten();
                        for arg in entry
                            .args
                            .iter_mut()
                            .chain(entry.session_values.values_mut())
                            .chain(rows.flat_map(|row| row.fields.values_mut()))
                        {
                            rewrite_reference(arg, old, new);
                        }
                    }
                }
                pending.push(entry);
            }
        }
        for press in &mut self.waiting {
            press.settle(&rejected, &rekeys);
        }
        for (
            id,
            Replacement {
                decoded,
                classes,
                delta,
                views,
                support,
                deadlines,
            },
        ) in replacement
        {
            let ConfirmedDelta {
                policy,
                request_id,
                window,
                space_position,
                user_position,
                ..
            } = delta;
            let snapshot = self.snapshots.get_mut(&id).expect("staged subscription");
            snapshot.confirmed.finish(true);
            snapshot.decoded = decoded;
            let refresh_lists = views.is_some()
                || policy
                    .as_ref()
                    .is_some_and(|next| next.inputs != snapshot.policy.inputs);
            if let Some((next, delivered)) = views {
                snapshot.views = next;
                snapshot.delivered = delivered;
            }
            snapshot.support = support;
            snapshot.deadlines = deadlines;
            snapshot.classes = classes;
            if let Some(mut policy) = policy {
                // A viewer policy refresh can omit static compiler bindings.
                if policy.children.is_empty() {
                    policy.children = std::mem::take(&mut snapshot.policy.children);
                    policy.targets = std::mem::take(&mut snapshot.policy.targets);
                }
                snapshot.clearance_changed |= snapshot.policy.position != policy.position
                    || snapshot.policy.access != policy.access
                    || snapshot.policy.bindings != policy.bindings
                    || snapshot.policy.viewer_role != policy.viewer_role
                    || snapshot.policy.floors != policy.floors;
                let changes = std::mem::take(&mut policy.links);
                policy.links = std::mem::take(&mut snapshot.policy.links);
                views::change_links(&mut policy.links, changes);
                snapshot.policy = policy;
            }
            if refresh_lists {
                let plan = self.plans[&snapshot.request.plan].verified();
                snapshot.held_lists = views::held_lists(
                    plan.executable(),
                    &snapshot.policy,
                    snapshot.request.view,
                    &snapshot.views,
                );
            }
            if let Some(id) = request_id {
                snapshot.latest_request_id = id;
                snapshot.confirmed_request_id = id;
                if let Some(window) = window {
                    snapshot.request.window = window;
                } else {
                    snapshot.awaiting_resume = false;
                }
            }
            snapshot.space_position = space_position;
            snapshot.user_position = user_position;
            advance(&mut self.watermarks, snapshot);
        }
        self.pending = pending;
        for overlay in finalized {
            for press in &mut self.waiting {
                press.follow(&overlay);
            }
            self.finalize(overlay);
        }
        self.adopt_unshown(&plans);
        self.plans = plans;
        for (old, new) in replaced {
            if !retained.contains(&old) {
                continue;
            }
            self.allocations.push((self.baselines, old, new));
            self.first_ids.insert(new, old);
            for &subscription in self.snapshots.keys() {
                // The server names the parts that it draws by their rows.
                if self.trees.server_draws(subscription) {
                    continue;
                }
                self.subscriptions
                    .rekey(subscription, old, new, &mut self.staged);
                self.trees.rekey(subscription, old, new, &mut self.staged);
                for earlier in self.earlier.get_mut(&subscription).into_iter().flatten() {
                    earlier.mounts.rekey(subscription, old, new, &mut vec![]);
                    earlier.trees.rekey(subscription, old, new, &mut vec![]);
                }
            }
        }
        for id in again {
            let event = self.pending.iter_mut().find(|event| event.id == id);
            if let Some(sent) = event.and_then(|event| event.sent.as_mut()) {
                sent.again = true;
            }
        }
        self.state_again();
        for (event, reason) in rejected {
            self.staged.push(Change::Refused {
                event: Some(event),
                reason,
            });
        }
        self.last_sequence = frame.sequence;
        self.rebase();
        Ok(())
    }

    /// Rolls back the staged prefix if a later image rejects its edits.
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn stage_rows(&mut self, replacements: &mut PlanMap<u32, Replacement>) -> Result<(), Refusal> {
        let result = replacements.iter_mut().try_for_each(|(&id, next)| {
            let snapshot = self.snapshots.get_mut(&id).expect("validated subscription");
            snapshot
                .confirmed
                .stage(std::mem::take(&mut next.delta.edits))
                .map_err(|error| (id, error))
        });
        if let Err((id, error)) = result {
            for key in replacements.keys().take_while(|&&key| key != id) {
                self.snapshots
                    .get_mut(key)
                    .expect("staged subscription")
                    .confirmed
                    .finish(false);
            }
            return Err(error);
        }
        Ok(())
    }

    /// Stages the subscription's uniform refusal or acknowledges a retry notice.
    pub fn refusal(
        &mut self,
        sequence: u64,
        sub: u32,
        request: u32,
        busy: bool,
        window: bool,
    ) -> Result<(), Refusal> {
        self.require_sequence(sequence)?;
        if !busy {
            if window {
                let snapshot = self.snapshots.get_mut(&sub).ok_or(Refusal::Missing)?;
                if request <= snapshot.latest_request_id {
                    return Err(Refusal::InvalidInput);
                }
                snapshot.latest_request_id = request;
            } else {
                self.remove_subscription(sub);
                self.staged.push(Change::Ended { subscription: sub });
            }
        }
        self.last_sequence = sequence;
        Ok(())
    }

    /// Stages display-only text against an existing mounted text hole.
    pub fn stream(
        &mut self,
        sequence: u64,
        sub: u32,
        instance: InstanceRef,
        hole: HoleId,
        text: Text,
    ) -> Result<(), Refusal> {
        self.require_sequence(sequence)?;
        if let Some((id, mounted)) = self.subscriptions.mounted(&instance)
            && id == sub
        {
            let plan = self.plans[&mounted.plan].verified();
            if let Some(target) = plan.executable().templates[&mounted.template]
                .holes
                .get(&hole)
                && target.sink == SinkClass::Text
            {
                self.staged.push(Change::SetHole {
                    instance,
                    hole,
                    value: Datum::new(Value::Text(text), self.labels.public()),
                });
                self.last_sequence = sequence;
                return Ok(());
            }
        }
        Err(Refusal::Missing)
    }

    /// Finds a painted template in what the page showed at `made` baselines.
    fn occurrence(&self, painted: &InstanceRef, made: u32) -> Option<slots::Occurrence<'_>> {
        self.snapshots.iter().find_map(|(&id, snapshot)| {
            let (mounts, trees) = self.page(id, made)?;
            let Some(node) = mounts.root(id).and_then(|root| root.find(painted)) else {
                return trees.occurrence(id, painted);
            };
            Some(slots::Occurrence {
                subscription: id,
                instance: &snapshot.request.instance,
                path: &[],
                plan: node.plan,
                template: node.template,
                row: node.row.as_ref(),
                arm: node.arm.as_ref(),
                owner: slots::Owner::Page,
            })
        })
    }

    /// The instance that gets the events of a painted template, and the nested
    /// patterns of that instance around it. A child that is installed on its own
    /// keeps its state in its own instance, and not in the one that shows it.
    fn receiver<'a>(&'a self, place: &slots::Occurrence<'a>) -> (&'a [u8], &'a [Step]) {
        let targets = &self.snapshots[&place.subscription].policy.targets;
        match targets.get(&place.plan) {
            Some(target) if !matches!(place.owner, slots::Owner::Page) => (target.as_bytes(), &[]),
            _ if matches!(place.owner, slots::Owner::Child(_)) && !place.path.is_empty() => (
                &self.snapshots[&place.subscription].request.instance,
                place.path,
            ),
            _ => (place.instance, place.path),
        }
    }

    /// The address of a template that the page shows now, as a press on it
    /// would use it.
    pub fn locate(&self, painted: &InstanceRef) -> Option<Location<'_>> {
        let place = self.occurrence(painted, self.baselines)?;
        self.location(&place)
    }

    fn location<'a>(&'a self, place: &slots::Occurrence<'a>) -> Option<Location<'a>> {
        let (plan, template) = (place.plan, place.template);
        let (instance, path) = self.receiver(place);
        Some(Location {
            subscription: place.subscription,
            space: &self.snapshots[&place.subscription].request.space,
            instance,
            path,
            plan,
            view: self.plans.get(&plan)?.verified().templates[&template].view,
            template,
            row: place.row.map(|row| row.id),
        })
    }

    /// Executes the template binding for a gesture against the visible state.
    pub fn submit(&mut self, gesture: Gesture, now_ms: f64) -> Result<Submission, Refusal> {
        self.submit_with(gesture, now_ms, Ok)
    }

    /// Publishes the gesture's reply before committing its rendered and pending state.
    pub fn submit_with<R>(
        &mut self,
        gesture: Gesture,
        now_ms: f64,
        publish: impl FnOnce(Submission) -> Result<R, Refusal>,
    ) -> Result<R, Refusal> {
        self.gesture_with(
            gesture,
            now_ms,
            GestureMode::Commit {
                behind: 0,
                waited: 0,
            },
            publish,
        )
    }

    /// A preview resolves a reviewed invocation at the published cut. It
    /// reserves no ordinal and publishes neither a paint nor a pending edit.
    ///
    /// The reply is [`render::Change::Outdated`] with no event if a new baseline
    /// took the element of the gesture away or gave it to another row or view.
    /// The host verifies the disclosure of a reviewed gesture at activation.
    pub fn gesture_with<R>(
        &mut self,
        mut gesture: Gesture,
        now_ms: f64,
        mode: GestureMode,
        publish: impl FnOnce(Submission) -> Result<R, Refusal>,
    ) -> Result<R, Refusal> {
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.unpredicted = None;
        }
        let time = seconds(now_ms)?;
        let (preview, behind, waited) = match mode {
            GestureMode::Preview => (true, 0, 0),
            GestureMode::Commit { behind, waited } => (false, behind, waited),
        };
        let outdated = || Submission {
            render: RenderBatch {
                changes: vec![Change::Outdated],
                ..Default::default()
            },
            ..Default::default()
        };
        if preview && (self.painted != Some((self.last_sequence, time)) || !self.staged.is_empty())
        {
            return Err(Refusal::Refused);
        }
        let mut waited = if waited == 0 {
            None
        } else {
            // The press ends with its view.
            let Some(index) = self.waiting.iter().position(|w| w.number == waited) else {
                return publish(outdated());
            };
            let press = self.waiting.remove(index);
            // The host comes back when none of these waits any more. It has
            // given up one that is still here.
            self.waiting.retain(|w| !press.earlier.contains(&w.id));
            Some(press)
        };
        if waited.as_ref().is_some_and(|w| w.over) {
            return publish(outdated());
        }
        // Check a retry against the row the page shows now. The saved
        // arguments already describe the row at the original press.
        let made = if waited.is_some() {
            self.baselines
        } else {
            self.baselines.saturating_sub(behind)
        };
        if !preview {
            self.behind = behind;
        }
        // Handles arrive with the identifiers that the page still showed.
        for handle in gesture.handles.values_mut() {
            if let crate::Reference::Row(key) = handle {
                key.id = self.confirmed_id(key.id);
            }
        }
        let withdrawn = match self.occurrence(&gesture.instance, made) {
            Some(place) => self.withdrawn(place.subscription, time),
            None => true,
        };
        if withdrawn {
            return publish(outdated());
        }
        let place = self.occurrence(&gesture.instance, made);
        let place = place.ok_or(Refusal::Missing)?;
        let (id, plan) = (place.subscription, place.plan);
        let source_template = place.template;
        let (receiver, path) = self.receiver(&place);
        let receiver = receiver.to_vec();
        let around: Vec<_> = path.iter().map(|s| self.confirmed_id(s.row)).collect();
        let applied_owner = path.last().and_then(|step| {
            let root = match place.owner {
                slots::Owner::Window(entry) => entry.view,
                slots::Owner::Child(context) => context.view,
                slots::Owner::Page => return None,
            };
            let view = self.plans[&plan].verified().templates[&place.template].view;
            if view == root {
                Some(*self.confirmed_id(step.row).as_bytes())
            } else {
                place.row.map(|row| *self.confirmed_id(row.id).as_bytes())
            }
        });
        let arm = place.arm.cloned();
        let (template, row, child) = if let slots::Owner::Page = place.owner {
            let (template, row) = (place.template, self.confirmed_row(place.row));
            if !self.stands(
                id,
                &gesture.instance,
                (plan, template, &row),
                arm.as_ref(),
                made,
                time,
            )? {
                return publish(outdated());
            }
            (template, row, None)
        } else {
            let Some(mut child) = place.event(&gesture, &self.plans) else {
                let definition = &self.plans[&plan].verified().templates[&source_template];
                let (name, _) =
                    render::event_binding(&definition.root, &mut (gesture.binding as usize))
                        .ok_or(Refusal::Missing)?;
                if *name != gesture.event_type {
                    return Err(Refusal::Refused);
                }
                return publish(outdated());
            };
            child.row = self.confirmed_row(child.row.as_ref());
            let snapshot = &self.snapshots[&id];
            let overtaken = self.overtaken(id, made);
            let now =
                time.max(i64::try_from(snapshot.policy.time).map_err(|_| Refusal::InvalidInput)?);
            let refresh = snapshot.deadlines.needs_refresh(now) || !self.shows_current(time);
            // Only a deadline can have changed what the page shows.
            let expired = !overtaken
                && snapshot.deadlines.painted_at.is_some()
                && snapshot.deadlines.needs_refresh(now);
            if refresh || overtaken {
                // Resolve the same mount through its current ancestors. Keep
                // the repaint unpublished until the submission succeeds.
                let next;
                let trees = if refresh {
                    next = self.prepare_tick(time, Some(id))?.1;
                    &next
                } else {
                    &self.trees
                };
                let matching = |trees: &slots::Trees| {
                    trees
                        .occurrence(id, &gesture.instance)
                        .filter(|place| {
                            place.template == source_template && same_arm(place.arm, arm.as_ref())
                        })
                        .and_then(|place| place.event(&gesture, &self.plans))
                        .filter(|current| {
                            current.plan == child.plan
                                && current.instance == child.instance
                                && current.projected == child.projected
                                && current.parent == child.parent
                                && current.binding == child.binding
                                && same_row(&self.confirmed_row(current.row.as_ref()), &child.row)
                        })
                };
                if self
                    .earlier
                    .get(&id)
                    .into_iter()
                    .flatten()
                    .any(|e| e.shown.start > made && matching(&e.trees).is_none())
                {
                    return publish(outdated());
                }
                match matching(trees) {
                    // The arguments come from the row that the page showed.
                    Some(current) => child.world = current.world,
                    None if expired => return Err(Refusal::Refused),
                    None => return publish(outdated()),
                }
            }
            (TemplateId(0), child.row.take(), Some(child))
        };
        let browser = self.session.clone().ok_or(Refusal::Missing)?;
        let mut request = self.snapshots[&id].request.clone();
        let parent_handler = child.as_ref().and_then(|c| c.parent);
        let source_plan = plan;
        let plan = if parent_handler.is_some() {
            request.plan
        } else {
            plan
        };
        let root_event = child.is_none() || parent_handler.is_some();
        let target_instance = child
            .as_ref()
            .and_then(|_| self.snapshots[&id].policy.targets.get(&plan).copied());
        let typed = matches!(gesture.event_type.index_key(), b"cf-input" | b"input");
        let route = child.as_ref().and_then(|c| c.projected);
        // A part can call a verb of the page. Its arguments belong to the
        // part, but the handler reads and writes the page's tab values.
        let forwarded = route == Some(request.plan)
            && plan != request.plan
            && target_instance.is_none()
            && child
                .as_ref()
                .is_some_and(|part| part.instance == request.instance);
        let plan = if forwarded { request.plan } else { plan };
        let installed = self.plans[&plan].clone();
        let verified = installed.verified();
        let projected = route.is_some() && !forwarded;
        let child_binding;
        let mut source = None;
        let (binding, mut child_world) = if let Some(handler) = parent_handler {
            let mut child = child.ok_or(Refusal::Missing)?;
            // Decode sparse fields in the child's type table as arguments
            // of a handler, just as for a server-resolved verb.
            child.binding.target = EventBindingTarget::Handler { handler };
            child_binding = EventBinding {
                target: EventBindingTarget::Handler { handler },
                argument_row_type: verified.handlers[&handler].argument_row_type,
                // Only a direct slot whose verified handler passed
                // parent_verbs reaches this branch. A window stays remote.
                prediction: if gesture.event_type.index_key() == b"cf-files" {
                    Prediction::ConfirmedOnly
                } else {
                    Prediction::Predict {
                        holes: Default::default(),
                    }
                },
                arguments: Default::default(),
                lookups: vec![],
                session_reads: session_reads(
                    &verified,
                    &verified.handlers[&handler],
                    &self.snapshots[&id].policy,
                ),
            };
            source = Some(child);
            (&child_binding, None)
        } else if let Some(child) = child {
            child_binding = child.binding;
            if !forwarded {
                request.instance = child.instance;
                request.plan = plan;
            }
            (&child_binding, Some(child.world))
        } else {
            let definition = &verified.executable().templates[&template];
            let (event_type, binding) =
                render::event_binding(&definition.root, &mut (gesture.binding as usize))
                    .ok_or(Refusal::Missing)?;
            if event_type != &gesture.event_type {
                return Err(Refusal::Refused);
            }
            (binding, None)
        };
        let handler = match binding.target {
            EventBindingTarget::Handler { handler }
            | EventBindingTarget::Reviewed { handler, .. } => Some(handler),
            _ => None,
        };
        let control = waiting::Control {
            instance: gesture.instance.clone(),
            binding: gesture.binding,
            plan: source_plan,
            template: source_template,
            handler,
        };
        if waited.as_ref().is_some_and(|press| {
            press.subscription != id
                || press.space != request.space
                || press.instance != request.instance
                || press.plan != plan
                || press.control != control
        }) {
            return publish(outdated());
        }
        let reviewed = matches!(binding.target, EventBindingTarget::Reviewed { .. });
        if preview && !reviewed {
            return Err(Refusal::Refused);
        }
        // A part that the server draws keeps its tab columns on this connection.
        // Only a locally composed part can apply its edits in the browser.
        let session_local = binding.prediction == Prediction::SessionLocal && !projected;
        if !session_local && self.pending.len() + self.waiting.len() >= MAX_PENDING {
            return Err(Refusal::Limit);
        }
        let identity = prediction_identity(&self.first_session);
        let mut policy = self.delivery_policy(id)?;
        policy.time = policy.time.max(time as u64);
        let (session, display) = policy.session(&browser, time, &self.labels)?;
        // Clearance follows the latest policy even when the browser clock
        // runs behind it. The prediction uses the time of the press.
        let session = session.at_event_time(time);
        let mut world = if let Some(world) = child_world.take_if(|_| !forwarded) {
            policy.inputs = policy.children.get(&plan).cloned().unwrap_or_default();
            world
        } else {
            self.world(&request, &policy)?
        };
        if let Some(press) = &waited {
            press
                .lists
                .restore(&mut world, &request, &verified, policy.partition);
        }
        let next_event = match &waited {
            Some(press) => press.number,
            None => self.last_event.checked_add(1).ok_or(Refusal::Limit)?,
        };
        let stated = if waited.is_some() || session_local {
            Vec::new()
        } else {
            waiting::tab_values(&verified, &world, &self.session_local, &request)
        };
        let authority = PlanTable::new();
        let bindings = PlanTable::new();
        let mut candidates = Vec::new();
        Replay {
            through: u64::from(next_event),
            local: &self.session_local,
            request: &request,
            plan: &verified,
            computed: &policy.computed,
            identity: &identity,
            session: &session,
        }
        .preview(
            &self.pending,
            &mut world,
            &mut self.labels,
            &mut |event, run, _, _, revisions| {
                if !session_local {
                    candidates.push(prediction::Candidate {
                        id: &event.id,
                        revisions,
                        edits: run.changes,
                        allocations: run.observations.allocations,
                    });
                }
            },
        );

        if let Some(press) = &waited {
            press.restore(
                &mut world,
                &self.session_local,
                &request,
                verified.header.lineage,
            );
        }
        if session_local && let EventBindingTarget::Handler { handler } = binding.target {
            image::bind_unused(
                &mut world,
                &policy,
                &verified,
                &verified.handlers[&handler],
                &self.labels.public(),
            )
            .map_err(|_| Refusal::Refused)?;
        }
        let mut evaluator = Evaluator::new(
            &verified, &world, &session, &identity, &bindings, &authority,
        );
        evaluator.origin = EventOrigin::Session;
        evaluator.from_view = true;
        // A deadline may pass between the last paint and this gesture.
        let deadlines = &self.snapshots[&id].deadlines.rows;
        let expired = |id: &Id| {
            let mut deadlines = deadlines.iter();
            deadlines.any(|(key, end)| key == id && (*end < 0 || (*end as u64) < policy.time))
        };
        if row.as_ref().is_some_and(|row| expired(&row.id)) {
            return Err(Refusal::Refused);
        }
        let source_binding = source.as_ref().map_or(binding, |child| &child.binding);
        let mut dropped = PlanTable::new();
        for argument in source_binding.arguments.values() {
            if gesture.event_type.index_key() == b"cf-drop"
                && let EventArgument::Handle { name } = argument
                && let Some(crate::Reference::Row(key)) = gesture.handles.get(name)
                && let Some(value) = self.shown_row(id, made, &gesture.instance, source_plan, key)
                && !expired(&key.id)
            {
                dropped.insert(name.clone(), value);
            }
        }
        // The trigger and the origins of the arguments belong to the press.
        // The values of the tab can still change before the event goes out.
        let saved = waited
            .as_mut()
            .map(|press| std::mem::take(&mut press.provenance));
        let pressed = if saved.is_none() {
            self.pressed(&gesture, made)
        } else {
            None
        };
        if let Some(pressed) = &pressed
            && !preview
        {
            self.remember_typed(&gesture, pressed);
        }
        let mut observed = crate::runtime::Observations::default();
        // The child supplies the event record in its own type and constant
        // tables. The parent's handler captures from the parent's rows.
        let child_plan = self.plans[&source_plan].verified();
        let supplied = source.as_ref().map(|child| {
            Evaluator::new(
                &child_plan,
                &child.world,
                &session,
                &identity,
                &bindings,
                &authority,
            )
        });
        let mut fields = prediction::arguments(
            &browser,
            &gesture,
            source_binding,
            prediction::Place {
                template: source_template,
                row: row.as_ref(),
                dropped: &dropped,
            },
            supplied.as_ref().unwrap_or(&Evaluator {
                plan: &child_plan,
                world: child_world.as_ref().unwrap_or(&world),
                ..evaluator
            }),
            &mut self.labels,
            &mut observed,
        )?;
        if let Some(press) = &waited {
            if (press.shown.iter()).any(|(number, shown)| {
                waiting::shows(*number, &press.sent, &fields, row.as_ref())
                    .is_none_or(|now| *now.value != *shown.value)
            }) {
                return publish(outdated());
            }
            // An argument that depends on the space stays what the page showed.
            if let Value::Record(shown) = &*press.argument.value {
                fields.clone_from(shown);
            }
        }
        // A checked directory view can omit durable state from the browser. The
        // server then resolves that state, as it does for a wish whose value the
        // page lacks or that has a reason in place of a value.
        let lacks_input = |handler: &HandlerId| {
            verified.handlers[handler].state.values().any(|id| {
                let found = world.looked_up.get(id);
                !world.inputs.contains_key(id)
                    && found.is_none_or(|found| found.reason().is_some())
                    && (verified.inputs[id].wish.is_some() || verified.inputs[id].default.is_none())
            })
        };
        let remote = match binding.target {
            EventBindingTarget::Handler { handler }
            | EventBindingTarget::Reviewed { handler, .. }
                if projected
                    || gesture
                        .payload
                        .values()
                        .any(|v| matches!(v, GesturePayload::Files(_)))
                    || matches!(binding.target, EventBindingTarget::Reviewed { .. })
                    || lacks_input(&handler) =>
            {
                Some(handler)
            }
            _ => None,
        };
        let target = if let Some(id) = remote {
            if session_local {
                return Err(Refusal::Refused);
            }
            Target::Handler(id, Vec::new())
        } else {
            prediction::resolve(
                &binding.target,
                row.as_ref(),
                &evaluator,
                &mut self.labels,
                &mut observed,
            )?
        };
        // Only the server knows the signing key behind the issuer. A verb
        // reference still needs its captures to route the call.
        let remote = match &target {
            Target::Handler(id, _)
                if remote.is_none()
                    && verified
                        .handlers
                        .get(id)
                        .is_some_and(|h| h.effects.context.contains(&ContextValue::SessionKey)) =>
            {
                Some(*id)
            }
            _ => remote,
        };
        let mut args = vec![Datum::new(
            Value::Record(fields.clone()),
            self.labels.public(),
        )];
        crate::eval::types::check(
            if forwarded {
                child_plan.executable()
            } else {
                verified.executable()
            },
            binding.argument_row_type,
            &args[0],
        )
        .map_err(|_| Refusal::Refused)?;
        let ordinal = u64::from(next_event);
        // Cores sharing a session count gestures independently. The host
        // assigns each mount a distinct subscription for the session's life.
        // Number its namespace from zero for the default subscription (1).
        let event_id = if let Some(press) = &waited {
            // A reconnect can have changed the session. Other waiting
            // presses still name this one by the ID that the host received.
            press.id.clone()
        } else {
            let mut id_bytes = browser.id.clone();
            id_bytes.extend_from_slice(&next_event.to_le_bytes());
            id_bytes.extend_from_slice(&id.wrapping_sub(1).to_le_bytes());
            id_bytes
        };
        // The owning-row identifier must also fit the event, site and ordinal.
        if event_id.len() + 4 + 32 + 8 > MAX_IDENTIFIER_BYTES {
            return Err(Refusal::Limit);
        }
        let mut session_fields = binding.session_reads.clone();
        // The plan of the page has the handler unless a verb leads to another.
        let own = route
            .is_none_or(|target| target == plan)
            .then_some(match &target {
                Target::Handler(id, _) => Some(*id),
                _ => None,
            })
            .flatten();
        let bound = Bound {
            world: &world,
            known: remote.is_none(),
            home: request.space == session.home_space(),
        };
        // A queued press can reach the core after a replay but before its
        // answer. Check the displayed row before deciding to wait for it.
        if !self.shifted.is_empty()
            && self.shifted_row(
                id,
                made,
                &prediction::named(&observed, row.as_ref().map(|row| row.id), &args, &target),
            )
        {
            return publish(outdated());
        }
        // Text and other entries go out in the order in which they are made.
        let entry = matches!(
            gesture.event_type.index_key(),
            b"input" | b"change" | b"cf-input" | b"cf-change"
        );
        #[cfg(not(target_arch = "wasm32"))]
        let entry = entry || self.never_waits;
        let running = match &target {
            Target::Handler(id, _) => Some(*id),
            _ => None,
        };
        // A part can show a button for a handler of the page's plan.
        let source_plan = self.plans[&route.unwrap_or(plan)].clone();
        let calling = running.filter(|&id| {
            self.called_values && calls_member(source_plan.verified().executable(), id)
        });
        let first = waited.is_none();
        let mut press = None;
        let alone = self.pending.is_empty() && self.waiting.is_empty();
        if waited.is_some() || !session_local && !alone {
            let made = waited.unwrap_or_else(|| {
                let mut read: Vec<_> = session_fields.iter().cloned().collect();
                let mut writes = Vec::new();
                if let Some(id) = own {
                    let def = &verified.handlers[&id];
                    read.extend(session_reads(&verified, def, &policy).iter().cloned());
                    waiting::queried(&verified, &policy, def, &mut read);
                    writes.extend(session_writes(&verified, def).iter().cloned());
                }
                waiting::Waiting {
                    provenance: Default::default(),
                    id: event_id.clone(),
                    subscription: id,
                    space: request.space.clone(),
                    instance: request.instance.clone(),
                    plan,
                    number: next_event,
                    control: control.clone(),
                    view: (!forwarded && parent_handler.is_none())
                        .then(|| child_plan.executable().templates[&source_template].view),
                    sent: waiting::sent(
                        &child_plan,
                        source_template,
                        control.binding,
                        source_binding,
                    ),
                    argument: args[0].clone(),
                    shown: Vec::new(),
                    values: stated,
                    lists: Default::default(),
                    calls: calling.is_some(),
                    tab: Vec::new(),
                    read,
                    writes,
                    footprint: own.and_then(|handler| {
                        Footprint::of_handler(&verified, plan, &request.instance, handler, &bound)
                    }),
                    earlier: Vec::new(),
                    repeats: None,
                    over: false,
                }
            });
            press = Some(made);
        }
        let mut earlier = Vec::new();
        if let Some(press) = press.as_mut().filter(|_| !reviewed && !entry) {
            let open;
            (earlier, open) = self.waits_for(&verified, &policy, press);
            // The first look decides what the person saw and typed.
            for number in open.into_iter().filter(|_| first) {
                if let Some(shown) = waiting::shows(number, &press.sent, &fields, row.as_ref()) {
                    press.shown.push((number, shown.clone()));
                }
            }
        }
        let mut calls = None;
        let mut after = Vec::new();
        if earlier.is_empty()
            && let Some(handler) = calling
        {
            let run = (remote, route) == (None, None);
            let run = run.then(|| {
                evaluator.predict_handler(
                    handler,
                    args.clone(),
                    ordinal,
                    &mut self.labels,
                    BUDGET,
                    &mut Default::default(),
                )
            });
            let plan = verified.executable();
            let run = run.and_then(Result::ok);
            let run = run.filter(|run| !tab_lists::reads_elsewhere(plan, handler, run, &world));
            calls = Some(self.calls(&policy, run));
        }
        if let Some(press) = press.as_ref().filter(|_| earlier.is_empty()) {
            let own = running.filter(|_| route.is_none());
            let needs = self.needs(press, &policy, own, calls.as_ref());
            (earlier, after) = (needs.waits, needs.named);
            if !entry || press.calls {
                earlier.extend(self.behind_calls(press));
            }
            if !root_event && !forwarded {
                let owner = row.as_ref().map(|row| row.id);
                let mut rows = prediction::named(&observed, owner, &args, &target);
                rows.extend(around);
                earlier.extend(self.creators(press, &rows));
            }
            #[cfg(not(target_arch = "wasm32"))]
            if self.never_waits {
                earlier.clear();
            }
        }
        if !earlier.is_empty()
            && let Some(mut press) = press.take()
        {
            if first {
                press
                    .lists
                    .keep(&verified, &policy, &self.session_local, &request);
                if press.calls {
                    let mut tab = self.session_local.clone();
                    tab.retain(|overlay| overlay.space == request.space);
                    press.tab = tab;
                }
            }
            press.provenance = saved.unwrap_or_else(|| {
                self.provenance(
                    pressed,
                    &gesture,
                    binding,
                    row.as_ref(),
                    &fields,
                    &Default::default(),
                )
            });
            return self.hold(press, earlier, preview, publish);
        }
        let mut known = false;
        let mut edits = vec![];
        let mut handler = None;
        let mut confirmed_mixed = None;
        let mut capture_declared = remote.is_some();
        if let Some(id) = remote {
            if !projected {
                let def = &verified.handlers[&id];
                session_fields.extend(session_reads(&verified, def, &policy));
                if (root_event || forwarded)
                    && matches!(binding.target, EventBindingTarget::Handler { .. })
                    && def
                        .state
                        .values()
                        .any(|input| !world.inputs.contains_key(input))
                    && writes_session(&verified, def, &world)
                {
                    confirmed_mixed = Some(id);
                }
            }
        } else if let Target::Handler(id, captures) = &target {
            let def = &verified.executable().handlers[id];
            session_fields.extend(session_reads(verified.executable(), def, &policy));
            args.extend_from_slice(captures);
            evaluator
                .check_arguments(def.function, &args)
                .map_err(|_| Refusal::Refused)?;
            let writes_session = writes_session(&verified, def, &world);
            if binding.prediction != Prediction::ConfirmedOnly
                || !session_fields.is_empty()
                || writes_session
            {
                handler = Some(*id);
                confirmed_mixed = (writes_session
                    && binding.prediction == Prediction::ConfirmedOnly)
                    .then_some(*id);
                let supplied = if session_local {
                    std::mem::take(&mut args)
                } else {
                    args.clone()
                };
                let budget = if session_local {
                    BUDGET
                } else {
                    HANDLER_BASE_FUEL
                };
                let mut refused = crate::runtime::Observations::default();
                let run = evaluator.predict_handler(
                    *id,
                    supplied,
                    ordinal,
                    &mut self.labels,
                    budget,
                    &mut refused,
                );
                let decides = binding.prediction != Prediction::ConfirmedOnly;
                match run {
                    Ok(run)
                        if !session_local
                            && prediction::missing(
                                &run,
                                verified.executable(),
                                &policy.computed,
                                &world,
                            ) =>
                    {
                        // A window can show a reference without its stored
                        // row. Absence here does not decide membership.
                        capture_declared = true;
                        observed.extend_reads(run.observations);
                    }
                    Ok(run)
                        if run.result.is_ok()
                            || decides && !session_local && prediction::lacks_row(&run) =>
                    {
                        known = tab_lists::knows_result(verified.executable(), *id, &run, &world);
                        observed.allocations = observed.extend_reads(run.observations);
                        edits = run.changes;
                    }
                    // The server clock can take the handler down another
                    // branch. Send the event without showing a refusal.
                    Ok(run) if decides && !session_local && run.observations.time => {
                        observed.extend_reads(run.observations);
                    }
                    // The handler refused the gesture, so nothing is sent.
                    Ok(run) if decides => {
                        let refusal =
                            prediction::refusal(&run, &session, &display, &mut self.labels)?;
                        return publish(Submission {
                            render: RenderBatch {
                                changes: vec![refusal],
                                ..Default::default()
                            },
                            ..Default::default()
                        });
                    }
                    Err(error) if session_local => return Err(error),
                    // The server takes the arguments as supplied by the press.
                    // Here they still have the labels of the page, so a refusal
                    // of this run decides nothing. What it read of the space
                    // names the events that this one depends on. Of the tab,
                    // the server gets only the public inputs. A handler that
                    // the browser never predicts can belong to a directory
                    // writer, which takes no dependencies.
                    _ => {
                        capture_declared = true;
                        if decides {
                            refused.fields.retain(|(row, _), _| {
                                verified.relations[&row.relation].scope != Scope::PerSession
                            });
                            observed.extend_reads(refused);
                        }
                    }
                }
                prediction::restore_found(&mut observed, &evaluator, &mut self.labels);
            }
        }
        // The clock or list can change which draft the server reads.
        // Send the public inputs as they stood at the press (CLIENT-53).
        if capture_declared
            || observed.time
            || !observed.scans.is_empty()
            || !observed.ranges.is_empty()
        {
            for (row, field) in world.inputs.values() {
                if session_fields.contains(&FieldUse {
                    relation: row.relation,
                    field: *field,
                }) && let Some(value) =
                    evaluator.public_session_input(row, *field, &mut self.labels)
                    && (capture_declared || evaluator.may_name(&value, &mut self.labels))
                {
                    observed.fields.insert((row.clone(), *field), value);
                }
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let handler = remote.or(match &target {
                Target::Handler(id, _) => Some(*id),
                _ => None,
            });
            self.unpredicted = if projected {
                Some(Unpredicted::Part)
            } else if let Target::Verb(_) = target {
                Some(Unpredicted::Verb)
            } else if binding.prediction == Prediction::ConfirmedOnly {
                Some(Unpredicted::Server)
            } else if handler.as_ref().is_some_and(lacks_input) {
                Some(Unpredicted::Inputs)
            } else if remote.is_some() {
                Some(Unpredicted::Server)
            } else if capture_declared {
                Some(Unpredicted::Rows)
            } else {
                // The handler can take another branch at the server's time.
                (observed.time && edits.is_empty()).then_some(Unpredicted::Server)
            };
        }
        let independent_of;
        let mut lists = TabLists::new();
        if !session_local {
            let handler = match &target {
                Target::Handler(id, _) => Some(*id),
                _ => None,
            };
            lists = tab_lists::collect(
                &evaluator,
                &policy,
                handler,
                fields.values(),
                &mut session_fields,
                &mut observed,
                &mut self.labels,
            );
        }
        let predicts = matches!(binding.prediction, Prediction::Predict { .. })
            && !edits.is_empty()
            || edits.iter().any(|edit| {
                matches!(&edit.change, RowChange::Set(key, field, _)
                    if verified.relations[&key.relation].fields[field].storage
                        == StorageClass::Presence)
            });
        let event = if session_local {
            if !edits.iter().all(|entry| entry.is_session(&verified)) {
                return Err(Refusal::Refused);
            }
            let same_projection = |s: &&Snapshot| {
                s.request.plan == plan
                    && s.request.space == request.space
                    && s.request.instance == request.instance
            };
            let inputs = views::session_fields(
                verified.executable(),
                &policy,
                self.snapshots
                    .values()
                    .filter(same_projection)
                    .flat_map(|s| {
                        views::browser_controllers(
                            verified.executable(),
                            &policy,
                            s.request.view,
                            s.evaluated_views(),
                        )
                    }),
            );
            let mut values = PlanTable::new();
            for entry in &edits {
                let RowChange::Set(key, field, value) = &entry.change else {
                    continue;
                };
                let input = FieldUse {
                    relation: key.relation,
                    field: *field,
                };
                if verified.relations[&key.relation].fields[field].storage == StorageClass::Presence
                    && !matches!(*value.value, Value::Undefined)
                    && self
                        .snapshots
                        .values()
                        .filter(same_projection)
                        .any(|s| views::needs_empty_room(&verified, s, &input))
                {
                    return Err(Refusal::Missing);
                }
                if inputs.contains(&input)
                    && !views::guarded_editor(&evaluator, &policy, &input, &mut self.labels)
                {
                    values.insert((key.clone(), *field), value.clone());
                }
            }
            let changed = values.keys().map(|(key, field)| FieldUse {
                relation: key.relation,
                field: *field,
            });
            let footprint =
                Footprint::of_fields(&verified, plan, &request.instance, changed, &bound);
            independent_of = self.independent_of(&request.space, footprint.as_ref(), &[]);
            let values = session_payload(verified.executable(), values, &mut self.labels)?;
            let refresh = (!values.is_empty()).then(|| Event {
                provenance: self.provenance(
                    pressed,
                    &gesture,
                    binding,
                    row.as_ref(),
                    &Default::default(),
                    &values,
                ),
                subscription: id,
                id: event_id,
                space: request.space.clone(),
                instance: request.instance.clone(),
                plan,
                handler: views::REFRESH,
                target: Some(Target::Refresh),
                created_at: now_ms,
                owning_row: None,
                arguments: Default::default(),
                dependencies: vec![],
                causes: Default::default(),
                session_values: TabValues {
                    fields: values,
                    ..Default::default()
                },
                spare_values: Default::default(),
            });
            self.session_local.push(SessionOverlay {
                ordinal,
                space: request.space,
                instance: request.instance,
                plan,
                lineage: verified.header.lineage,
                edits,
                returned: false,
                typed,
                uncertain: Default::default(),
            });
            refresh
        } else {
            let mut session_values = PlanTable::new();
            for ((row, field), value) in &observed.fields {
                if session_fields.contains(&FieldUse {
                    relation: row.relation,
                    field: *field,
                }) {
                    session_values.insert((row.clone(), *field), value.clone());
                }
            }
            let named =
                prediction::named(&observed, row.as_ref().map(|row| row.id), &args, &target);
            // A handler can name a row indirectly through a field of the tab.
            if self.shifted_row(id, made, &named) {
                return publish(outdated());
            }
            let (mut dependencies, mut causes) =
                prediction::dependencies(&candidates, &observed, &named);
            let mut spare_values = TabValues::default();
            if let Some(calls) = &calls {
                let given = self.given(&request.space);
                spare_values =
                    self.called_values(&request.space, &policy, calls, press.as_ref())?;
                spare_values.given = given;
            }
            if let Some(named) = spare_values.named() {
                // A press that waited does not build on later ones.
                let earlier = self.pending.iter().filter(|event| event.ordinal < ordinal);
                let candidates = earlier.map(|event| prediction::Candidate {
                    id: &event.id,
                    revisions: Default::default(),
                    edits: event.edits.clone(),
                    allocations: event.allocations.clone(),
                });
                let candidates: Vec<_> = candidates.collect();
                let ids = prediction::named(&named, None, &[], &target);
                if self.shifted_row(id, made, &ids) {
                    return publish(outdated());
                }
                let (events, rows) = prediction::dependencies(&candidates, &named, &ids);
                causes.extend(rows);
                dependencies.extend(events);
            }
            if calls.is_some() {
                let changed = self.pending.iter().filter(|event| {
                    event.space == request.space
                        && spare_values.lists_changed(&event.instance, &event.edits)
                });
                dependencies.extend(changed.map(|event| event.id.clone()));
                dependencies.sort();
                dependencies.dedup();
            }
            // A child can be bound to the state of its parent.
            let footprint = match &target {
                Target::Handler(handler, _) if root_event => {
                    Footprint::of_handler(&verified, plan, &request.instance, *handler, &bound)
                }
                Target::Field(row, field) if root_event => {
                    let changed = FieldUse {
                        relation: row.relation,
                        field: *field,
                    };
                    Footprint::of_fields(&verified, plan, &request.instance, [changed], &bound)
                }
                _ => None,
            };
            let named = after.iter().map(|named| named.event.clone());
            let before: Vec<_> = named.chain(dependencies.iter().cloned()).collect();
            independent_of = self.independent_of(&request.space, footprint.as_ref(), &before);
            // The event states these rows itself. No answer lists them.
            for row in lists.values().flatten().chain(spare_values.called_rows()) {
                causes.remove(&row.id);
            }
            let (destination, routed) = match binding.target {
                EventBindingTarget::Handler { handler }
                | EventBindingTarget::Reviewed { handler, .. } => (handler, None),
                _ => (
                    match &target {
                        Target::Handler(id, _) => *id,
                        _ => HandlerId(u32::MAX),
                    },
                    Some(target),
                ),
            };
            let payload = event_payload(
                verified.executable(),
                &world,
                session_values.clone(),
                &mut self.labels,
            )?;
            let stated = tab_lists::payload(
                verified.executable(),
                &world,
                lists.clone(),
                &mut self.labels,
            )?;
            if !preview {
                let runs = handler.or(remote);
                let own = runs.filter(|_| !projected);
                self.pending.push(Pending {
                    footprint,
                    id: event_id.clone(),
                    subscription: id,
                    space: request.space.clone(),
                    instance: request.instance.clone(),
                    plan,
                    lineage: verified.header.lineage,
                    ordinal,
                    time: session.event_time(),
                    handler,
                    confirmed_mixed,
                    remote_reset: remote
                        .filter(|_| !projected)
                        .and_then(|id| session_reset(&verified, id, &world, &fields, &self.labels)),
                    projected,
                    runs,
                    session_writes: own
                        .map(|id| session_writes(&verified, &verified.handlers[&id]))
                        .unwrap_or_default(),
                    control,
                    changes_tab: runs.is_some_and(|id| {
                        projected || writes_session(&verified, &verified.handlers[&id], &world)
                    }),
                    known,
                    calls,
                    args,
                    session_values,
                    lists,
                    sent: None,
                    predict: matches!(binding.prediction, Prediction::Predict { .. }),
                    allocations: observed.allocations,
                    edits,
                    dependencies: dependencies.clone(),
                    causes: causes.clone(),
                    varied: None,
                    withdrawn: false,
                });
            }
            // State the fields in wire order. A slot of the handler takes
            // precedence when another set of fields names it too.
            let named = (!spare_values.fields.is_empty()).then(|| {
                let mut named = spare_values.fields.clone();
                named.extend(payload.clone());
                named
            });
            let provenance = self.provenance(
                pressed,
                &gesture,
                source_binding,
                row.as_ref(),
                &fields,
                named.as_ref().unwrap_or(&payload),
            );
            let mut event = Event {
                provenance: match saved {
                    Some(mut original) => {
                        original.fields = provenance.fields;
                        original
                    }
                    None => provenance,
                },
                subscription: id,
                id: event_id,
                space: request.space,
                instance: receiver,
                plan: route.unwrap_or(plan),
                handler: destination,
                target: routed,
                created_at: now_ms,
                // A root review signs the instance, encoded by omitting
                // owning_row. An item review signs its rendered row even
                // when the projection omits the row from local storage.
                // The server checks the write destination separately.
                // The server does not have a row of a tab's list. The handler
                // finds it in the lists that the event states.
                owning_row: if reviewed && !root_event {
                    applied_owner
                } else {
                    row.filter(|r| {
                        let key = world.rows.keys().find(|key| key.id == r.id);
                        key.is_none_or(|key| !tab_lists::is_list(&verified, &policy, key.relation))
                    })
                    .filter(|r| {
                        if root_event
                            && matches!(binding.target, EventBindingTarget::Reviewed { .. })
                        {
                            return verified.templates[&template].view != request.view;
                        }
                        causes.contains_key(&r.id)
                            || fields.values().any(|value| names_row(value, r.id))
                            || world.rows.keys().any(|key| key.id == r.id)
                    })
                    .map(|r| *r.id.as_bytes())
                },
                arguments: fields,
                dependencies,
                causes,
                session_values: TabValues {
                    fields: payload,
                    lists: stated,
                    ..Default::default()
                },
                spare_values,
            };
            if !after.is_empty() {
                if !preview {
                    let sent = Sent {
                        event: event.clone(),
                        after: after.clone(),
                        again: false,
                    };
                    self.pending.last_mut().expect("the new event").sent = Some(Box::new(sent));
                }
                event.session_values.after = after;
            }
            Some(event)
        };
        // Session-local edits have their own overlay, which every paint shows.
        let unchanged = !session_local && !predicts && self.shows_current(time);
        let submit = |render: BrowserBatch| {
            publish(Submission {
                render: render.roots,
                children: render.children,
                event,
                wait: None,
                independent_of,
            })
        };
        if preview {
            return submit(BrowserBatch::default());
        }
        let result = if unchanged {
            submit(BrowserBatch::default())
        } else {
            self.tick_with(now_ms, submit)
        };
        if session_local {
            let overlay = self.session_local.pop().expect("staged overlay");
            if result.is_ok() {
                self.finalize(overlay);
            }
        } else if result.is_err() {
            self.pending.pop();
        }
        let reply = result?;
        self.last_event = self.last_event.max(next_event);
        Ok(reply)
    }

    /// The pending events of a space that an event with this footprint can run
    /// before (CLIENT-139).
    fn independent_of(
        &self,
        space: &[u8],
        footprint: Option<&Footprint>,
        dependencies: &[Vec<u8>],
    ) -> Vec<Vec<u8>> {
        let Some(footprint) = footprint else {
            return Vec::new();
        };
        let earlier = self.pending.iter().filter(|event| {
            let other = event.footprint.as_ref();
            event.space == space
                && !dependencies.contains(&event.id)
                && other.is_some_and(|other| footprint.independent(other))
        });
        earlier.map(|event| event.id.clone()).collect()
    }

    /// Whether a paint at `time` would show what the page shows. Time alone
    /// changes a view only at its next deadline.
    fn shows_current(&self, time: i64) -> bool {
        self.staged.is_empty()
            && self.painted.is_some_and(|(sequence, painted)| {
                sequence == self.last_sequence
                    && painted <= time
                    && self.deadline_after(painted).is_none_or(|end| time < end)
            })
    }

    /// Tells the next paint how many changes the oldest queued gesture missed.
    pub fn wait_for(&mut self, behind: u32) {
        self.behind = behind;
    }

    /// Whether replay has made a press name a creation it did not see.
    fn shifted_row(&self, subscription: u32, made: u32, ids: &PlanSet<Id>) -> bool {
        self.shifted.iter().any(|&(page, sub, key)| {
            sub == subscription && page >= made && ids.contains(&self.confirmed_id(key))
        })
    }

    fn confirmed_id(&self, mut id: Id) -> Id {
        for &(_, from, to) in &self.allocations {
            if id == from {
                id = to;
            }
        }
        id
    }

    fn confirmed_row(&self, row: Option<&OutputRow>) -> Option<OutputRow> {
        let mut row = row?.clone();
        row.id = self.confirmed_id(row.id);
        for &(_, from, to) in &self.allocations {
            rewrite_reference(&mut row.record, from, to);
        }
        Some(row)
    }

    fn overtaken(&self, id: u32, made: u32) -> bool {
        self.earlier
            .get(&id)
            .and_then(|v| v.last())
            .is_some_and(|e| made < e.shown.end)
    }

    /// Returns the published mounts and provenance at the gesture's paint.
    fn page(&self, id: u32, made: u32) -> Option<(&BrowserMounts, &slots::Trees)> {
        if !self.overtaken(id, made) {
            return Some((&self.subscriptions, &self.trees));
        }
        let earlier = self.earlier[&id]
            .iter()
            .rev()
            .find(|e| e.shown.contains(&made))?;
        Some((&earlier.mounts, &earlier.trees))
    }

    /// The reference and its label where the page shows a row, in any part of
    /// it, to the person who made a gesture. Another row gets the same answer
    /// as one that does not exist. A row that the page shows as a public value
    /// is public, although another part shows it as a private one.
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn shown_row(
        &self,
        id: u32,
        made: u32,
        painted: &InstanceRef,
        plan: PlanHash,
        row: &crate::RowKey,
    ) -> Option<Datum> {
        let (mounts, trees) = self.page(id, made)?;
        let (shown, _, _) = trees.shown(id, mounts.root(id), painted)?;
        let mut nodes = Vec::new();
        for root in shown
            .page
            .into_iter()
            .chain(shown.parts.iter().map(|part| part.root))
        {
            root.collect_nodes(&mut nodes);
        }
        let mut found = None;
        for (_, node) in nodes {
            if node.plan != plan {
                continue;
            }
            for value in node.values() {
                if let Value::Reference(crate::Reference::Row(key)) = &*value.value
                    && key.relation == row.relation
                    && self.confirmed_id(key.id) == row.id
                {
                    let mut shown = value.clone();
                    if key.id != row.id {
                        rewrite_reference(&mut shown, key.id, row.id);
                    }
                    if self.labels.is_public(&shown.label) {
                        return Some(shown);
                    }
                    found.get_or_insert(shown);
                }
            }
        }
        found
    }

    /// Whether a new baseline, painted or not, kept the view and the row that
    /// the page's own plan showed at `instance` to the person who made a gesture.
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn stands(
        &mut self,
        id: u32,
        instance: &InstanceRef,
        (plan, template, row): (PlanHash, TemplateId, &Option<OutputRow>),
        arm: Option<&Rc<()>>,
        made: u32,
        time: i64,
    ) -> Result<bool, Refusal> {
        let next;
        let current = if self.snapshots[&id].needs_paint || !self.shows_current(time) {
            next = self.prepare_tick(time, Some(id))?.0;
            &next
        } else if self.overtaken(id, made) {
            &self.subscriptions
        } else {
            return Ok(true);
        };
        let matches = |page: &BrowserMounts| {
            page.root(id)
                .and_then(|root| root.find(instance))
                .is_some_and(|now| {
                    (now.plan, now.template) == (plan, template)
                        && same_arm(now.arm.as_ref(), arm)
                        && same_row(&self.confirmed_row(now.row.as_ref()), row)
                })
        };
        Ok(matches(current)
            && self
                .earlier
                .get(&id)
                .into_iter()
                .flatten()
                .all(|e| e.shown.start <= made || matches(&e.mounts)))
    }

    /// The second at which the current subscriptions next change with no message:
    /// a row or label expires, or a period ends that a view reads (T-VIEW-20).
    /// A plan that no subscription shows any more still counts. The wake then
    /// paints nothing.
    pub fn next_deadline(&self, now_ms: f64) -> Option<i64> {
        self.deadline_after(seconds(now_ms).ok()?)
    }

    fn deadline_after(&self, now: i64) -> Option<i64> {
        let periods = self.periods();
        self.snapshots
            .values()
            .filter_map(|snapshot| {
                let time = now.max(i64::try_from(snapshot.policy.time).ok()?);
                snapshot.deadlines.after(time, &periods)
            })
            .min()
    }

    /// The lengths in seconds of the periods that the views of all plans read.
    fn periods(&self) -> PlanKeys<i64> {
        let mut periods = PlanKeys::new();
        for plan in self.plans.values() {
            for view in plan.verified().executable().views.values() {
                let read = view.inputs.iter().filter_map(ViewInput::period);
                periods.extend(read.filter_map(|period| i64::try_from(period).ok()));
            }
        }
        periods
    }

    /// Cancellations to stop retransmitting before the next paint.
    pub fn cancellations(&self) -> impl Iterator<Item = &[u8]> {
        self.staged.iter().filter_map(|c| match c {
            Change::Refused {
                event: Some(id), ..
            } => Some(id.as_slice()),
            _ => None,
        })
    }

    /// Standalone renderers cannot apply slot commands. Refuse without
    /// advancing so a composed client can publish the complete frame.
    pub fn tick(&mut self, now_ms: f64) -> Result<RenderBatch, Refusal> {
        self.tick_with(now_ms, |batch| {
            if !batch.children.is_empty() {
                return Err(Refusal::Missing);
            }
            Ok(batch.roots)
        })
    }

    /// Releases root and child commands under the same display clearance.
    pub fn tick_composed(&mut self, now_ms: f64) -> Result<BrowserBatch, Refusal> {
        self.tick_with(now_ms, Ok)
    }

    /// Publishes the frame's commands before advancing the rendered state.
    pub fn tick_with<R>(
        &mut self,
        now_ms: f64,
        publish: impl FnOnce(BrowserBatch) -> Result<R, Refusal>,
    ) -> Result<R, Refusal> {
        let time = seconds(now_ms)?;
        let (subscriptions, trees, mut batch) = self.prepare_tick(time, None)?;
        // No press can precede the first paint of the page.
        let painted = self.painted.is_some()
            || self
                .snapshots
                .keys()
                .any(|&id| self.subscriptions.root(id).is_some());
        let replaced: Vec<_> = self
            .snapshots
            .iter()
            .filter_map(|(&id, snapshot)| {
                let changed = crate::render::Mounted::root_changed(
                    subscriptions.root(id),
                    self.subscriptions.root(id),
                ) || trees.changed(id, &self.trees);
                let shifted = self
                    .shifted
                    .iter()
                    .any(|&(page, sub, _)| sub == id && page == self.baselines);
                (snapshot.needs_paint
                    || snapshot.clearance_changed
                    || (painted && changed)
                    || shifted)
                    .then_some(id)
            })
            .collect();
        if !replaced.is_empty() {
            batch.roots.changes.push(Change::Baseline);
        }
        if self.text_lost {
            batch.roots.changes.push(Change::TextLost);
        }
        let result = publish(batch)?;
        self.show(time, subscriptions, trees, &replaced);
        self.text_lost = false;
        Ok(result)
    }

    /// Keeps the last published view for a gesture made while the reply is
    /// in flight. Older paints live only as long as a queued gesture needs them.
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn show(
        &mut self,
        time: i64,
        subscriptions: BrowserMounts,
        trees: slots::Trees,
        replaced: &[u32],
    ) {
        let mut mounts = std::mem::replace(&mut self.subscriptions, subscriptions);
        let mut children = std::mem::replace(&mut self.trees, trees);
        let oldest = self
            .baselines
            .saturating_sub(std::mem::take(&mut self.behind));
        self.allocations.retain(|(at, _, _)| *at >= oldest);
        self.shifted.retain(|(at, _, _)| *at >= oldest);
        // Another view can repaint after this one stops changing. Keep its
        // latest boundary so an older gesture cannot fall through to today.
        for history in self.earlier.values_mut() {
            let expired = history.partition_point(|e| e.shown.end <= oldest);
            history.drain(..expired.min(history.len().saturating_sub(1)));
        }
        let next = self.baselines.saturating_add(1);
        for snapshot in self.snapshots.values_mut() {
            snapshot.deadlines.painted_at = Some(time);
            snapshot.needs_paint = false;
        }
        let ids: Vec<_> = self.snapshots.keys().copied().collect();
        let mut withdrawn = Vec::new();
        for id in ids {
            let snapshot = &self.snapshots[&id];
            let high = self.watermarks[&snapshot.request.space];
            let position = snapshot.policy.position;
            let stale = high.policy > position.policy || high.grants > position.grants;
            if snapshot.rights.is_some() && !snapshot.clearance_changed && !stale {
                continue;
            }
            if self.withdrawn(id, time) || stale {
                withdrawn.push(id);
            }
            let rights = self.rights(id, time);
            let snapshot = self.snapshots.get_mut(&id).expect("painted subscription");
            snapshot.rights = rights;
            snapshot.clearance_changed = false;
        }
        for &id in replaced {
            let mut history = self.earlier.remove(&id).unwrap_or_default();
            let start = history.last().map_or(0, |e| e.shown.end);
            history.retain(|e| e.shown.end > oldest);
            history.push(Earlier {
                shown: start..next,
                mounts: mounts.take(id),
                trees: children.take(id).painted(),
            });
            if withdrawn.contains(&id) {
                // Keep only the boundaries. A queued gesture cannot fall through
                // to a control with the same address on the new page.
                history.iter_mut().for_each(Earlier::forget);
            }
            self.earlier.insert(id, history);
            self.baselines = next;
        }
        self.painted = Some((self.last_sequence, time));
        #[cfg(test)]
        self.reconcile_local_models();
        self.staged.clear();
    }

    /// A failed paint or publisher leaves the current mounts and queue intact.
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn prepare_tick(
        &mut self,
        now: i64,
        only: Option<u32>,
    ) -> Result<(BrowserMounts, slots::Trees, BrowserBatch), Refusal> {
        let mut subscriptions = self.subscriptions.clone();
        let mut trees = self.trees.clone();
        let mut batch = BrowserBatch {
            roots: RenderBatch {
                changes: self.staged.clone(),
                ..Default::default()
            },
            ..Default::default()
        };
        self.refresh(&mut subscriptions, &mut trees, &mut batch, now, only)?;
        // Only new registrations need the host's list-to-projection mapping.
        for template in &mut batch.roots.templates {
            let plan = self
                .plans
                .get(&template.plan)
                .ok_or(Refusal::Missing)?
                .verified();
            template.list_windows =
                views::list_windows(plan.executable(), &template.definition.root)?;
        }
        Ok((subscriptions, trees, batch))
    }

    /// Drops one subscription and releases its mounts.
    pub fn unsubscribe(&mut self, id: u32) -> RenderBatch {
        self.remove_subscription(id);
        RenderBatch {
            changes: std::mem::take(&mut self.staged),
            ..Default::default()
        }
    }

    fn remove_subscription(&mut self, id: u32) {
        self.painted = None;
        self.trees.remove(id);
        self.earlier.remove(&id);
        self.shifted.retain(|&(_, sub, _)| sub != id);
        self.snapshots.remove(&id);
        #[cfg(test)]
        self.reconcile_local_models();
        self.presence.retain(|(sub, _), _| *sub != id);
        self.waiting.retain(|press| press.subscription != id);
        let mut retired = PlanSet::new();
        self.pending.retain(|event| {
            if event.subscription == id || event.dependencies.iter().any(|id| retired.contains(id))
            {
                retired.insert(event.id.clone());
                false
            } else {
                true
            }
        });
        for id in &retired {
            self.answer_named(id, None, &PlanMap::default());
        }
        self.state_again();
        self.subscriptions.unsubscribe(id, &mut self.staged);
        let mut pending = Vec::new();
        // A queued gesture can still name a paint from another plan.
        pending.extend(self.trees.painted_plans());
        for (&sub, paints) in &self.earlier {
            for earlier in paints {
                pending.extend(earlier.mounts.root(sub).map(|root| root.plan));
                pending.extend(earlier.trees.painted_plans());
            }
        }
        for (&sub, snapshot) in &self.snapshots {
            pending.extend(self.subscriptions.root(sub).map(|root| root.plan));
            let policy = &snapshot.policy;
            pending.push(snapshot.request.plan);
            pending.extend(policy.targets.keys().copied());
            pending.extend(policy.children.keys().copied());
            pending.extend(policy.members.values().copied());
            pending.extend(policy.mounts.iter().flatten().map(|m| m.plan));
        }
        pending.extend(self.pending.iter().map(|event| event.plan));
        // An event can take the tab's values of an instance that no page shows.
        pending.extend(self.session_local.iter().map(|local| local.plan));
        let mut used = PlanSet::new();
        while let Some(hash) = pending.pop() {
            if used.insert(hash)
                && let Some(plan) = self.plans.get(&hash)
            {
                for sub in plan.verified().executable().sub_plans.values() {
                    if let SubPlanTarget::Plan { hash } = sub.target {
                        pending.push(hash);
                    }
                }
            }
        }
        self.plans.retain(|hash, _| used.contains(hash));
        self.plan_bytes.retain(|hash, _| used.contains(hash));
    }

    /// Ends the authenticated session and unmounts every subscription.
    pub fn unsubscribe_session(&mut self, id: &[u8]) -> Result<RenderBatch, Refusal> {
        if self
            .session
            .as_ref()
            .is_some_and(|session| session.id != id)
        {
            return Err(Refusal::Refused);
        }
        let mut batch = RenderBatch::default();
        for sub in std::mem::take(&mut self.snapshots).into_keys() {
            self.subscriptions.unsubscribe(sub, &mut batch.changes);
        }
        *self = Self::default();
        Ok(batch)
    }

    fn require_sequence(&self, sequence: u64) -> Result<(), Refusal> {
        if self.last_sequence.checked_add(1) == Some(sequence) {
            Ok(())
        } else {
            Err(Refusal::InvalidInput)
        }
    }

    // Policy and grant positions are scoped to each space. The contiguous
    // delivery number invalidates dictionary decisions across all spaces.
    fn delivery_policy(&mut self, id: u32) -> Result<BrowserPolicy, Refusal> {
        let snapshot = self.snapshots.get_mut(&id).ok_or(Refusal::Missing)?;
        // Child windows belong to the confirmed snapshot. Event execution
        // and clearance refresh only need the policy parameters.
        let mounts = snapshot.policy.mounts.take();
        let mut policy = snapshot.policy.clone();
        snapshot.policy.mounts = mounts;
        let high = self.watermarks[&snapshot.request.space];
        if high.grants > policy.position.grants || high.policy > policy.position.policy {
            return Err(Refusal::Refused);
        }
        policy.position = MemoPosition {
            policy: self.last_sequence,
            grants: self.last_sequence,
        };
        self.labels
            .advance_positions(policy.position)
            .map_err(|_| Refusal::Refused)?;
        Ok(policy)
    }

    /// The rights of the person in a view now, or nothing if the newest policy of
    /// the space has not arrived.
    fn rights(&mut self, id: u32, time: i64) -> Option<Rights> {
        let policy = self.delivery_policy(id).ok()?;
        let snapshot = &self.snapshots[&id];
        // Another session can give the same number to another audience.
        let audiences = policy.bindings.iter().map(|(&policy, class)| {
            let public = (*class == 0).then(|| self.labels.public());
            let label = public.or_else(|| snapshot.classes.get(class).cloned());
            (policy, label)
        });
        let mut rights = Rights {
            access: policy.access.clone(),
            role: policy.viewer_role,
            floors: policy.floors.clone(),
            audiences: audiences.collect(),
            readable: Vec::new(),
        };
        if let Some(old) = &snapshot.rights
            && old.access == rights.access
            && old.audiences == rights.audiences
        {
            rights.readable.clone_from(&old.readable);
            return Some(rights);
        }
        let browser = self.session.as_ref()?;
        let (_, display) = policy.session(browser, time, &self.labels).ok()?;
        // A nested pattern or another view can have replaced the records.
        let plan = self.plans[&snapshot.request.plan].verified();
        crate::cfc::install_exchange(plan.executable(), &policy, &mut self.labels).ok()?;
        for (&policy, label) in &rights.audiences {
            let label = label.as_ref();
            if label.is_some_and(|it| self.labels.can_access_id(&display, it) == Ok(true)) {
                rights.readable.push(policy);
            }
        }
        Some(rights)
    }

    /// Whether a policy that is not painted yet took a right from the person.
    fn withdrawn(&mut self, id: u32, time: i64) -> bool {
        self.snapshots[&id].clearance_changed && {
            let rights = self.rights(id, time);
            let old = self.snapshots[&id].rights.as_ref();
            !rights.zip(old).is_some_and(|(new, old)| new.cover(old))
        }
    }

    /// The world of the page that a subscription shows.
    fn page_world(&mut self, id: u32) -> Result<World, Refusal> {
        let policy = self.delivery_policy(id)?;
        let request = self.snapshots[&id].request.clone();
        self.world(&request, &policy)
    }

    fn world(
        &mut self,
        request: &BrowserSubscription,
        policy: &BrowserPolicy,
    ) -> Result<World, Refusal> {
        let plan = self.plans[&request.plan].verified();
        let snapshot = self.snapshots.get(&request.id).ok_or(Refusal::Missing)?;
        let mut world = snapshot.decoded.world(
            policy,
            plan.executable(),
            &mut self.labels,
            &snapshot.classes,
        )?;
        let looked_up = &policy.looked_up;
        lookups::bind(looked_up, plan.executable(), &mut world, &mut self.labels)?;
        world.prediction_lists = Some(snapshot.held_lists.clone());
        apply_session(
            &mut world,
            &self.session_local,
            &request.space,
            &request.instance,
            &plan,
            snapshot.policy.partition,
        );
        if !policy.removed.is_empty() || !world.omitted.is_empty() {
            // The index covers only references to rows named by the policy.
            let index = &snapshot.decoded.referring;
            let referring = world.omitted.is_empty().then_some(index);
            let browser = self.session.as_ref().ok_or(Refusal::Missing)?;
            let (session, _) = policy.session(browser, 0, &self.labels)?;
            let reader = session.clearance();
            image::settle_removed(
                &mut world,
                policy,
                plan.executable(),
                referring,
                reader,
                &mut self.labels,
            )?;
        }
        for ((sub, field), rows) in &self.presence {
            if *sub == request.id {
                world.presence.insert(field.clone(), rows.clone());
            }
        }
        Ok(world)
    }

    /// Recovers the session writes on the pre-frame image when a confirmed
    /// event could not be predicted. A fault leaves the draft intact.
    fn committed_session(
        &mut self,
        index: usize,
        handler: HandlerId,
        queried: bool,
    ) -> Result<crate::runtime::Run, Refusal> {
        let id = self.pending[index].subscription;
        let policy = self.delivery_policy(id)?;
        let request = self.snapshots[&id].request.clone();
        let mut root;
        let world = if same_target(&request, &self.pending[index]) {
            root = self.world(&request, &policy)?;
            let event = &self.pending[index];
            if event.handler.is_none() {
                let plan = self.plans[&event.plan].verified();
                image::bind_written(
                    &mut root,
                    &policy,
                    &plan,
                    &plan.handlers[&handler],
                    &self.labels.public(),
                )?;
            }
            &root
        } else {
            if self.pending[index].handler.is_none() {
                return Err(Refusal::Missing);
            }
            self.trees
                .session_world(&self.pending[index])
                .ok_or(Refusal::Missing)?
        };
        let event = &self.pending[index];
        let browser = self.session.as_ref().ok_or(Refusal::Missing)?;
        let (session, _) = policy.session(browser, 0, &self.labels)?;
        let session = session.at_event_time(event.time);
        let verified = self.plans[&event.plan].verified();
        let identity = prediction_identity(&self.first_session);
        let bindings = PlanTable::new();
        let authority = PlanTable::new();
        let world = tab_lists::as_stated(world, &event.lists, &session, &self.labels);
        let mut evaluator = Evaluator::new(
            &verified, &world, &session, &identity, &bindings, &authority,
        );
        evaluator.session_inputs = Some(&event.session_values);
        evaluator.committed_session = true;
        evaluator.origin = EventOrigin::Session;
        evaluator.from_view = true;
        let mut args = event.args.clone();
        if event.handler.is_none() {
            for &input in verified.handlers[&handler].state.values() {
                args.push(prediction::captured(
                    &Binding::Input { input },
                    None,
                    &evaluator,
                    &mut self.labels,
                    &mut Default::default(),
                )?);
            }
        }
        let run = evaluator.run_handler(
            handler,
            args,
            event.ordinal,
            &mut self.labels,
            HANDLER_BASE_FUEL,
        )?;
        let missing = if queried {
            !tab_lists::knows_result(verified.executable(), handler, &run, &world)
        } else {
            event.handler.is_none() && tab_lists::reads_space(&verified, &run, &world)
        };
        if missing {
            return Err(Refusal::Missing);
        }
        Ok(run)
    }

    /// Puts the session values of the server's run in the place of those that
    /// this browser computed.
    /// Returns the predicted rows that lost their place, or `None` if the
    /// values do not fit the plan. The edits then stay as they are.
    fn replace_session(
        &mut self,
        index: usize,
        result: &SessionResult,
        allocations: &PlanTable<Id, Creation>,
        edits: &mut Vec<Staged>,
    ) -> Option<PlanSet<Id>> {
        let event = &self.pending[index];
        let policy = &self.snapshots[&event.subscription].policy;
        let plan = self.plans[&event.plan].verified();
        let own = (self.session_owner(event)?, policy.partition);
        let values = result
            .restore(&plan, own, allocations, edits, &mut self.labels)
            .ok()?;
        // A kept field or a later local press can still name a row of this
        // prediction. Only a matching creation restores it under that name.
        let mut lost = PlanSet::new();
        edits.retain(|edit| {
            let removed = result.replaces(&plan, edit, own.0, own.1);
            if removed && let RowChange::Create(key, _) = &edit.change {
                lost.insert(key.id);
            }
            !removed
        });
        for edit in &values {
            if let RowChange::Create(key, _) = &edit.change {
                lost.remove(&key.id);
            }
        }
        edits.extend(values);
        Some(lost)
    }

    /// The instance whose session values the handler of `event` writes.
    fn session_owner(&self, event: &Pending) -> Option<[u8; 32]> {
        let Snapshot {
            policy, request, ..
        } = &self.snapshots[&event.subscription];
        let instance = event.instance.as_slice().try_into().ok()?;
        // The view can show a newer version of the pattern than the event.
        let own = request.space == event.space
            && request.instance == event.instance
            && self.plans[&request.plan].verified().header.lineage == event.lineage;
        Some(if own {
            instance
        } else {
            slots::child_owner(policy, event.plan, Id::from_bytes(instance))
        })
    }

    /// Puts what the event `id` left into the later events that name it. Without
    /// `results` this browser cannot know what that is, and the later events have
    /// no value there. The same holds for an event that is no longer pending.
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn answer_named(
        &mut self,
        id: &[u8],
        results: Option<&[&SessionResult]>,
        plans: &PlanMap<PlanHash, SharedPlan>,
    ) {
        let mut pending = self.pending.iter();
        let sender = pending.find(|event| event.id == id);
        let sender: Option<[u8; 32]> =
            sender.and_then(|event| event.instance.as_slice().try_into().ok());
        for index in 0..self.pending.len() {
            let event = &self.pending[index];
            let Some(at) = (event.sent.as_ref())
                .and_then(|sent| sent.after.iter().position(|named| named.event == id))
            else {
                continue;
            };
            let Ok(own) = <[u8; 32]>::try_from(event.instance.as_slice()) else {
                continue;
            };
            let partition = self.snapshots[&event.subscription].policy.partition;
            let sent = self.pending[index].sent.as_mut();
            let sent = sent.expect("an event that names others");
            let named = sent.after.remove(at);
            let known = sender.is_some() && results.is_some();
            let results = results.into_iter().flatten();
            let results: Vec<_> = results.map(|&left| left.clone()).collect();
            if known && results.is_empty() {
                continue;
            }
            let held = results.iter().filter_map(|left| plans.get(&left.plan));
            let held: Vec<_> = held.map(|plan| plan.verified()).collect();
            let held = held.iter().map(|plan| (plan.hash(), plan.executable()));
            let held = held.collect();
            let values = &mut sent.event.spare_values;
            let labels = &mut self.labels;
            let answered = sender.filter(|_| known).is_some_and(|sender| {
                let of = (sender, own);
                (values.answer(&named, &results, of, partition, &held, labels)).is_ok()
            });
            if !answered {
                values.forget(&named, &self.labels);
            }
        }
    }

    /// Sends the events again for which the server lacked a value or that it
    /// cannot read, once this browser has the answers that they name.
    fn state_again(&mut self) {
        for index in 0..self.pending.len() {
            let sent = &mut self.pending[index].sent;
            if !(sent.as_ref()).is_some_and(|sent| sent.again && sent.after.is_empty()) {
                continue;
            }
            let mut event = sent.take().expect("an event to send").event;
            if !self.called_values {
                event.spare_values = TabValues::default();
            }
            let mut fields = event.spare_values.fields.clone();
            fields.extend(event.session_values.fields.clone());
            event.provenance.fields = self.stated_fields(&fields);
            self.staged.push(Change::Restated {
                event: Box::new(event),
            });
        }
    }

    // A finalized session owns current row state, independent of pending capacity.
    fn finalize(&mut self, overlay: SessionOverlay) {
        Self::apply_answer(&mut self.session_local, overlay);
    }

    fn apply_answer(local: &mut Vec<SessionOverlay>, mut overlay: SessionOverlay) {
        if overlay.edits.is_empty() {
            return;
        }
        for current in &mut *local {
            if current.belongs(&overlay.space, &overlay.instance, overlay.lineage) {
                if current.ordinal > overlay.ordinal {
                    overlay.edits.retain(|edit| !current.replaces(edit));
                } else {
                    current.edits.retain(|edit| !overlay.replaces(edit));
                }
            }
        }
        local.retain(|state| !state.edits.is_empty());
        if !overlay.edits.is_empty() {
            local.push(overlay);
        }
    }

    // A second frame can settle a gesture before the host requests a paint.
    fn rebase(&mut self) {
        #[cfg(test)]
        self.reconcile_local_models();
        let mut shifted = Vec::new();
        let page = self.baselines;
        self.replay_pending(0, &mut |event, plan, run, known| {
            event.known = known;
            let before = event.allocations.clone();
            event.record(plan, run);
            for (&id, creation) in &event.allocations {
                if before.get(&id) != Some(creation) {
                    shifted.push((page, event.subscription, id));
                }
            }
            for &id in before.keys() {
                if !event.allocations.contains_key(&id) {
                    shifted.push((page, event.subscription, id));
                }
            }
        });
        self.shifted.extend(shifted);
    }

    fn replay_pending(&mut self, now: i64, record: &mut RecordReplay<'_>) {
        let Some(browser) = self.session.clone() else {
            return;
        };
        let identity = prediction_identity(&self.first_session);
        let mut pending = std::mem::take(&mut self.pending);
        let mut owners = PlanSet::new();
        for event in &pending {
            owners.insert(event.subscription);
        }
        for id in owners {
            let request = self.snapshots[&id].request.clone();
            let installed = self.plans[&request.plan].clone();
            let state = self.delivery_policy(id).and_then(|mut policy| {
                policy.time = policy.time.max(now as u64);
                let (session, _) = policy.session(&browser, now, &self.labels)?;
                let world = self.world(&request, &policy)?;
                Ok((session, world, policy.computed))
            });
            if let Ok((session, mut world, computed)) = state {
                Replay {
                    through: u64::MAX,
                    local: &self.session_local,
                    request: &request,
                    plan: &installed.verified(),
                    computed: &computed,
                    identity: &identity,
                    session: &session,
                }
                .record(&mut pending, &mut world, &mut self.labels, record);
            } else {
                for event in pending.iter_mut().filter(|event| event.subscription == id) {
                    let plan = self.plans[&event.plan].verified();
                    record(event, plan.executable(), None, false);
                }
            }
        }
        self.pending = pending;
    }

    fn refresh(
        &mut self,
        subscriptions: &mut BrowserMounts,
        trees: &mut slots::Trees,
        batch: &mut BrowserBatch,
        now: i64,
        only: Option<u32>,
    ) -> Result<(), Refusal> {
        let Some(browser) = self.session.clone() else {
            return Ok(());
        };
        // A frame records the edits at delivery time. A row or label can
        // expire before the next frame. Replay at paint time then, without
        // changing the allocations that settlement still needs.
        let mut replayed = PlanMap::new();
        if !self.pending.is_empty()
            && self
                .snapshots
                .values()
                .any(|s| s.deadlines.crossed(s.policy.time as i64, now))
        {
            self.replay_pending(now, &mut |event, _, run, _| {
                let changes = match run {
                    Some(prediction::Replayed::Applied(run)) => run.changes,
                    _ => Vec::new(),
                };
                replayed.insert(event.ordinal, changes);
            });
        }
        let identity = prediction_identity(&self.first_session);
        let requests = match only {
            Some(id) => vec![self.snapshots[&id].request.clone()],
            None => crate::map_vec(self.snapshots.values(), |snapshot| snapshot.request.clone()),
        };
        let bindings = PlanTable::new();
        let authority = PlanTable::new();
        for request in requests {
            let policy = self.delivery_policy(request.id);
            let stale = matches!(policy, Err(Refusal::Refused));
            let mut policy = if stale {
                self.snapshots[&request.id].policy.clone()
            } else {
                policy?
            };
            policy.time = policy.time.max(now as u64);
            let (session, display) = policy.session(&browser, now, &self.labels)?;
            let installed = self.plans[&request.plan].clone();
            let verified = installed.verified();

            let public = self.labels.public();
            let sub = Subscription {
                space: request.space.clone(),
                instance: request.instance.clone(),
                plan: request.plan,
                view: request.view,
                session: session.clone(),
                display,
                parameters: crate::map_vec(&request.params, |value| {
                    crate::eval::constant_datum(value, &public)
                }),
                window: request.window.clone(),
            };
            if stale {
                trees.remove(request.id);
                batch
                    .roots
                    .append(subscriptions.browser_scene(request.id, None)?);
                continue;
            }
            let mut world = self.world(&request, &policy)?;
            let snapshot = &self.snapshots[&request.id];
            let views = &snapshot.views;
            let mut delivered = snapshot.delivered.clone();
            let empty_rooms = views::projected_rooms(&verified, &policy, &mut delivered);
            let edits = prediction::visible_edits(
                &verified,
                &request,
                &self.pending,
                &replayed,
                &self.session_local,
                &mut self.labels,
            )?;
            // The values of the tab stand in the finished views too.
            let keep_drafts = |world: &World,
                               predicted: &[Staged],
                               delivered: &mut views::Delivered,
                               labels: &mut LabelDictionary| {
                let own =
                    Evaluator::new(&verified, world, &session, &identity, &bindings, &authority);
                let local = &self.session_local;
                views::overlay(&own, &policy, &request, local, predicted, delivered, labels)
            };
            let mut sub = sub;
            if views.contains_key(&(request.view, 0)) {
                sub.window = ViewWindow::default();
            }
            let support = &snapshot.support;
            let start = self.counters.fuel_used;
            let compose = |world: &World,
                           delivered: &mut views::Delivered,
                           labels: &mut LabelDictionary,
                           counters: &mut EvalCounters| {
                tab_lists::show(
                    &Evaluator::new(&verified, world, &session, &identity, &bindings, &authority),
                    &policy,
                    &sub.parameters,
                    delivered,
                    labels,
                );
                let mut visible;
                let world = if support.is_empty() {
                    world
                } else {
                    visible = world.clone();
                    visible.rows.retain(|key, _| !support.contains(&key.id));
                    &visible
                };
                let mut evaluator =
                    Evaluator::new(&verified, world, &session, &identity, &bindings, &authority);
                evaluator.delivered = Some((delivered, &sub.parameters));
                evaluator.empty_rooms = Some(&empty_rooms);
                evaluator.links = Some(&snapshot.policy.links);
                crate::subs::compose_from(
                    &evaluator,
                    &sub,
                    labels,
                    counters,
                    BUDGET.saturating_sub(counters.fuel_used - start),
                    subscriptions.root(request.id),
                )
                .ok()
            };
            self.counters.limit = None;
            // Ordinary pages need one drawing. Only a protected place needs a
            // second drawing to supply its confirmed values and captures.
            let confirmed = if !edits.is_empty() && render::protected(&verified, request.view) {
                let mut delivered = delivered.clone();
                keep_drafts(&world, &[], &mut delivered, &mut self.labels)?;
                Some(compose(
                    &world,
                    &mut delivered,
                    &mut self.labels,
                    &mut self.counters,
                ))
            } else {
                None
            };
            crate::runtime::apply_rows(&mut world, &edits, session.partition());
            keep_drafts(&world, &edits, &mut delivered, &mut self.labels)?;
            let mut scene = compose(&world, &mut delivered, &mut self.labels, &mut self.counters);
            if let Some(confirmed) = confirmed {
                scene = match (scene, confirmed) {
                    (Some(mut visible), Some(confirmed)) => {
                        visible.restore(confirmed);
                        Some(visible)
                    }
                    (_, confirmed) => confirmed,
                };
            }
            if scene.is_some()
                && (!verified.executable().sub_plans.is_empty()
                    || !verified.executable().interface.requires.is_empty()
                    || !verified.executable().interface.provides.is_empty())
            {
                // The mount owners must see the same pending entries as the scene.
                let visible = &mut world;
                let mut references = crate::runtime::RowTable::default();
                if !support.is_empty() {
                    for (key, row) in &visible.rows {
                        if support.contains(&key.id) {
                            references.insert(key.clone(), row.clone());
                        }
                    }
                    visible.rows.retain(|key, _| !support.contains(&key.id));
                }
                let mut evaluator = Evaluator::new(
                    &verified, visible, &session, &identity, &bindings, &authority,
                );
                evaluator.delivered = Some((&delivered, &sub.parameters));
                evaluator.empty_rooms = Some(&empty_rooms);
                let mut roots = subscriptions.browser_scene(request.id, scene)?;
                let mut labels = std::mem::take(&mut self.labels);
                let mut counters = std::mem::take(&mut self.counters);
                let result = if let Some(mounts) = &snapshot.policy.mounts {
                    let time = policy.time as i64;
                    let ended_since = |from: i64| {
                        let next = snapshot.deadlines.after(from, &self.periods());
                        next.is_some_and(|end| end <= time)
                    };
                    // `delivery_policy` replaced the delivered revisions.
                    policy.position = snapshot.policy.position;
                    let evidence = projected::Evidence {
                        basis: projected::Basis {
                            session: browser.clone(),
                            policy,
                        },
                        time,
                        ended_since: &ended_since,
                    };
                    trees.windows(
                        request.id,
                        subscriptions,
                        &sub,
                        &self.plans,
                        mounts,
                        &snapshot.policy.undrawn,
                        &snapshot.delivered,
                        evidence,
                        &evaluator,
                        &mut roots,
                        &mut batch.children,
                        &mut labels,
                        &mut counters,
                    )
                } else {
                    slots::Library::new(
                        self,
                        &mut labels,
                        &policy,
                        &sub,
                        &evaluator,
                        snapshot,
                        &references,
                    )
                    .and_then(|library| {
                        trees.refresh(
                            slots::Paint {
                                id: request.id,
                                sub: &sub,
                                evaluator: &evaluator,
                                library,
                                root: subscriptions.root(request.id),
                                typed: subscriptions.typed().clone(),
                                remaining: BUDGET
                                    .checked_sub(counters.fuel_used - start)
                                    .ok_or(Refusal::Limit)?,
                                labels: &mut labels,
                                counters: &mut counters,
                            },
                            &mut roots,
                            &mut batch.children,
                        )
                    })
                };
                self.labels = labels;
                self.counters = counters;
                if result == Err(Refusal::Limit)
                    && let Some((limit, value)) = self.counters.limit
                    && evaluator.world.visible(&sub.display, &mut self.labels)
                {
                    // A child gets only the fuel that the page has left.
                    let value = if limit == Limit::Fuel { BUDGET } else { value };
                    self.limit = Some((limit.name(), value));
                }
                result?;
                batch.roots.append(roots);
                continue;
            }
            trees.remove(request.id);
            batch
                .roots
                .append(subscriptions.browser_scene(request.id, scene)?);
        }
        Ok(())
    }
}

/// Visits direct writes in declaration order, stopping at the first match.
fn writes_to(effects: &EffectSummary, matches: impl Fn(&RelationId) -> bool) -> bool {
    effects.creates.iter().any(&matches)
        || effects.removes.iter().any(&matches)
        || effects.writes.iter().any(|field| matches(&field.relation))
}

// A paint can replay an event without changing what settlement knows about it.
type RecordReplay<'a> =
    dyn FnMut(&mut Pending, &ExecutablePlan, Option<prediction::Replayed>, bool) + 'a;

/// Each replay starts from an authenticated snapshot. A failed dependency
/// suppresses later predictions in the same pass.
struct Replay<'a> {
    /// A press that waited sees only the edits of the tab up to that press.
    through: u64,
    local: &'a [SessionOverlay],
    request: &'a BrowserSubscription,
    plan: &'a crate::VerifiedPlan<'a>,
    /// The views that the page computes.
    computed: &'a PlanKeys<ViewId>,
    identity: &'a SpaceIdentity,
    session: &'a Session,
}

impl Replay<'_> {
    /// Gestures and paints observe the world after each successful replay.
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn preview<'e>(
        &self,
        events: &'e [Pending],
        world: &mut World,
        labels: &mut LabelDictionary,
        visit: &mut dyn FnMut(
            &'e Pending,
            crate::runtime::Run,
            &World,
            &mut LabelDictionary,
            prediction::Revisions,
        ),
    ) {
        let mut failed = PlanSet::new();
        for event in events {
            let mut revisions = Vec::new();
            if same_target(self.request, event)
                && let Some(prediction::Replayed::Applied(run)) =
                    event.replay(self, world, labels, Some(&mut revisions), &mut failed)
            {
                visit(event, run, world, labels, revisions);
            }
        }
    }

    /// Only the owning subscription records edits, including failed replays.
    fn record(
        &self,
        events: &mut [Pending],
        world: &mut World,
        labels: &mut LabelDictionary,
        record: &mut RecordReplay<'_>,
    ) {
        let mut failed = PlanSet::new();
        for event in events
            .iter_mut()
            .filter(|event| same_target(self.request, event))
        {
            let run = event.replay(self, world, labels, None, &mut failed);
            if event.subscription == self.request.id {
                let known = matches!((event.handler, &run),
                    (Some(id), Some(prediction::Replayed::Applied(run)))
                        if tab_lists::knows_result(self.plan.executable(), id, run, world)
                );
                record(event, self.plan.executable(), run, known);
            }
        }
    }
}

#[derive(Default)]
struct Deadlines {
    painted_at: Option<i64>,
    rows: Rc<Vec<(Id, i64)>>,
    // A field can expire while its row remains a valid gesture target.
    labels: PlanKeys<i64>,
}

impl Deadlines {
    fn needs_refresh(&self, now: i64) -> bool {
        // A replacement delivered since the last paint may remove the
        // selected mount and its deadlines together.
        let Some(painted_at) = self.painted_at else {
            return true;
        };
        self.crossed(painted_at, now)
    }

    fn crossed(&self, from: i64, now: i64) -> bool {
        self.rows
            .iter()
            .map(|(_, end)| end)
            .chain(&self.labels)
            .any(|&end| from <= end && end < now)
    }

    /// The first second after `time` at which a row or a label has expired, or
    /// one of the `periods` has ended.
    fn after(&self, time: i64, periods: &PlanKeys<i64>) -> Option<i64> {
        self.rows
            .iter()
            .map(|(_, end)| end)
            .chain(&self.labels)
            .filter_map(|end| end.checked_add(1))
            .filter(|end| *end > time)
            .chain(periods.iter().filter_map(|period| {
                let start = time.checked_sub(time.checked_rem_euclid(*period)?)?;
                start.checked_add(*period)
            }))
            .min()
    }

    fn include_plan(&mut self, plan: &ExecutablePlan) {
        for policy in plan.policies.values() {
            for clause in &policy.confidentiality.clauses {
                for atom in &clause.alternatives {
                    if atom.kind == atom_kind::EXPIRES
                        && let [AtomParameter::Time { ticks }] = atom.parameters.as_slice()
                    {
                        self.labels.insert(*ticks);
                    }
                }
            }
        }
    }

    fn include_fields<'a>(&mut self, fields: impl Iterator<Item = &'a views::Field>) {
        for label in fields.flat_map(|field| &field.labels) {
            self.include(&label.confidentiality);
        }
    }

    fn include(&mut self, clauses: &[commonfabric_core_kernel::Clause]) {
        for atom in clauses.iter().flatten() {
            if let Atom::Expires(end) = atom
                && let Ok(end) = i64::try_from(*end)
            {
                self.labels.insert(end);
            }
        }
    }
}

impl BrowserCore {
    // A reconnect can replace one baseline and resume another in either order.
    // Pin only the classes used by this image so a sibling First cannot
    // reinterpret held rows or drop their expiry information.
    fn snapshot_labels(
        &self,
        index: &image::RowIndex,
        policy: &BrowserPolicy,
        views: &views::Image,
        previous: Option<&Snapshot>,
        plans: &PlanMap<PlanHash, SharedPlan>,
    ) -> Result<(Deadlines, PlanTable<u32, TimedLabel>), Refusal> {
        let mut result = Deadlines {
            rows: index.expiry.clone(),
            ..Deadlines::default()
        };
        let mut pinned = PlanTable::new();
        for id in index.classes.keys().chain(policy.bindings.values()) {
            if let Some(label) = previous
                .and_then(|s| s.classes.get(id))
                .or_else(|| self.classes.get(id))
            {
                pinned.insert(*id, label.clone());
                let shape = self.labels.resolve(label).map_err(|_| Refusal::Refused)?;
                result.include(shape.confidentiality());
            }
        }
        for label in policy.looked_up.values().flatten().flat_map(|v| v.labels()) {
            result.include(&label.confidentiality);
        }
        for view in views.values() {
            result.include(&view.existence.confidentiality);
            for row in view
                .rows
                .iter()
                .chain(view.support.values())
                .chain(view.members.values())
            {
                result.include(&row.label.confidentiality);
                result.include_fields(row.fields.values());
            }
        }
        // Each mount carries its own child image as edits against an empty
        // view. Nested slots are entries in the same flat mount table.
        let mut checked = crate::Seen::new();
        for mount in policy.mounts.iter().flatten() {
            // A part can read a policy from its own plan, for example at
            // a trusted hole. Its deadline need not occur in any row.
            if checked.insert(mount.plan)
                && let Some(plan) = plans.get(&mount.plan)
            {
                result.include_plan(plan.verified().executable());
            }
            for edit in mount.changes.values().flatten() {
                match edit {
                    views::Edit::Existence(label) => result.include(&label.confidentiality),
                    views::Edit::Update { label, fields, .. } => {
                        if let Some(label) = label {
                            result.include(&label.confidentiality);
                        }
                        result.include_fields(fields.values().flatten());
                    }
                    views::Edit::Reason(_) | views::Edit::Remove(_) | views::Edit::Place { .. } => {
                    }
                }
            }
        }
        Ok((result, pinned))
    }
}

fn advance(marks: &mut PlanMap<Vec<u8>, MemoPosition>, snapshot: &Snapshot) {
    let mark = marks.entry(snapshot.request.space.clone()).or_default();
    let position = snapshot.policy.position;
    mark.policy = mark.policy.max(position.policy);
    mark.grants = mark.grants.max(position.grants);
}

fn install_plans(
    plans: &mut PlanMap<PlanHash, SharedPlan>,
    incoming: Vec<PlanBytes>,
) -> Result<(), Refusal> {
    let mut missing = PlanMap::new();
    for entry in incoming {
        if !plans.contains_key(&entry.hash) && missing.insert(entry.hash, entry.bytes).is_some() {
            return Err(Refusal::InvalidInput);
        }
    }
    let mut incoming = missing;
    if plans.len() + incoming.len() > MAX_PLANS {
        return Err(Refusal::Limit);
    }
    while !incoming.is_empty() {
        let mut admitted = Vec::new();
        let imports = crate::map_vec(plans.values(), SharedPlan::as_ref);
        for (&hash, bytes) in &incoming {
            if let Ok(plan) = InstalledPlan::install_with_imports(bytes, hash, &imports) {
                admitted.push((hash, SharedPlan::new(plan)));
            }
        }
        if admitted.is_empty() {
            return Err(Refusal::InvalidInput);
        }
        for (hash, plan) in admitted {
            incoming.remove(&hash);
            plans.insert(hash, plan);
        }
    }
    Ok(())
}

fn seconds(now_ms: f64) -> Result<i64, Refusal> {
    if !now_ms.is_finite() || now_ms.is_sign_negative() || now_ms / 1000.0 >= i64::MAX as f64 {
        return Err(Refusal::InvalidInput);
    }
    Ok((now_ms / 1000.0) as i64)
}

/// Returns the session fields that the handler can write, directly or through
/// its state. The state is known by its type, since a page can lack an input
/// that only the server binds.
fn session_writes(plan: &ExecutablePlan, def: &HandlerDef) -> PlanKeys<FieldUse> {
    let effects = &def.effects;
    let mut writes = effects.writes.iter().cloned().collect::<Vec<_>>();
    writes.extend(waiting::through(
        plan,
        def,
        &effects.writes_through_parameters,
    ));
    writes
        .into_iter()
        .filter(|field| plan.relations[&field.relation].scope == Scope::PerSession)
        .collect()
}

fn writes_session(plan: &ExecutablePlan, def: &HandlerDef, world: &World) -> bool {
    let effects = &def.effects;
    let session_row = |id: &RelationId| plan.relations[id].scope == Scope::PerSession;
    writes_to(effects, session_row)
        || effects.writes_through_parameters.keys().any(|param| {
            def.state
                .get(param)
                .and_then(|input| world.inputs.get(input))
                .is_some_and(|(row, _)| session_row(&row.relation))
        })
}

/// CLIENT-50 leaves durable reads to the server. A committed receipt can
/// retire an older local edit only if the submitted event proves the handler
/// leaves that session field at its literal default.
fn session_reset(
    plan: &ExecutablePlan,
    id: HandlerId,
    world: &World,
    fields: &PlanTable<u32, Datum>,
    labels: &LabelDictionary,
) -> Option<(crate::RowKey, FieldId)> {
    let handler = &plan.handlers[&id];
    let body = &plan.functions[handler.function.0 as usize].body;
    // A draft can be cleared before the handler increments a durable counter
    // and appends a row. Ignore only straight-line operations that cannot
    // overwrite a session field. A call or branch ends this proof.
    let last = body.instructions.iter().rposition(|i| match i.operation {
        Operation::Constant { .. }
        | Operation::RowGet { .. }
        | Operation::FieldGet { .. }
        | Operation::NumberArithmetic { .. }
        | Operation::Library { .. }
        | Operation::RecordNew { .. } => false,
        Operation::RowCreate { relation, .. } => {
            plan.relations[&relation].scope == Scope::PerSession
        }
        Operation::FieldSet { reference, .. } => {
            let Some(ty) = body.parameters.get(reference.0 as usize) else {
                return true;
            };
            let TypeDef::Reference {
                kind: RefKind::Writable { row_type, .. },
            } = plan.types[ty.0 as usize]
            else {
                return true;
            };
            plan.relations
                .values()
                .any(|r| r.row_type == row_type && r.scope == Scope::PerSession)
        }
        _ => true,
    })?;
    let (reference, constant) = terminal_assignment(
        body.parameters.len(),
        &body.instructions[..=last],
        fields,
        labels,
    )?;
    let input = handler.state.get(&reference)?;
    let (key, field) = world.inputs.get(input)?;
    let relation = &plan.relations[&key.relation];
    (relation.scope == Scope::PerSession && relation.fields[field].default == Some(constant))
        .then(|| (key.clone(), *field))
}

/// Track only direct references, literals and public event booleans. An
/// unknown condition can hide an early return, so check both branches and
/// never use either branch's conditional write as proof of a reset.
fn terminal_assignment(
    arity: usize,
    instructions: &[Instruction],
    fields: &PlanTable<u32, Datum>,
    labels: &LabelDictionary,
) -> Option<(ParameterId, ConstantId)> {
    #[derive(Clone, Copy)]
    enum Source {
        Parameter(ParameterId),
        Constant(ConstantId),
        Boolean(bool),
        Unknown,
    }
    type Assignment = (ParameterId, ConstantId);

    fn visit(
        instructions: &[Instruction],
        mut values: Vec<Source>,
        fields: &PlanTable<u32, Datum>,
        labels: &LabelDictionary,
    ) -> Result<Option<Assignment>, ()> {
        let mut last = None;
        for i in instructions {
            last = None;
            let source = |id: ValueId| values[id.0 as usize];
            let branch = |arm: &Arm| {
                if matches!(arm.body.exit, Exit::Return { .. }) {
                    return Err(());
                }
                let args = arm.arguments.iter().copied().map(source).collect();
                visit(&arm.body.instructions, args, fields, labels)
            };
            let mut result = Source::Unknown;
            match &i.operation {
                Operation::Constant { constant } => result = Source::Constant(*constant),
                Operation::RowGet { row, field }
                    if matches!(source(*row), Source::Parameter(ParameterId(0))) =>
                {
                    if let Some(value) = fields.get(&field.0)
                        && labels.is_public(&value.label)
                        && let Value::Bool(flag) = *value.value
                    {
                        result = Source::Boolean(flag);
                    }
                }
                Operation::If { condition, yes, no } => {
                    if let Source::Boolean(flag) = source(*condition) {
                        last = branch(if flag { yes } else { no })?;
                    } else {
                        branch(yes)?;
                        branch(no)?;
                    }
                }
                Operation::Block { arm } => {
                    branch(arm)?;
                }
                Operation::Switch { arms, default, .. } => {
                    for arm in arms.values().chain(default.as_deref()) {
                        branch(arm)?;
                    }
                }
                Operation::Loop { body, .. } => {
                    if matches!(body.exit, Exit::Return { .. }) {
                        return Err(());
                    }
                    // A back edge can replace any loop argument.
                    visit(
                        &body.instructions,
                        vec![Source::Unknown; body.parameters.len()],
                        fields,
                        labels,
                    )?;
                }
                Operation::FieldSet { reference, value } => {
                    if let (Source::Parameter(param), Source::Constant(id)) =
                        (source(*reference), source(*value))
                    {
                        last = Some((param, id));
                    }
                }
                _ => {}
            }
            if i.result.is_some() {
                values.push(result);
            }
        }
        Ok(last)
    }

    let parameters = (0..arity)
        .map(|i| Source::Parameter(ParameterId(i as u32)))
        .collect();
    visit(instructions, parameters, fields, labels)
        .ok()
        .flatten()
}

/// Resolves session fields read directly or through a bound state parameter.
pub fn session_reads(
    plan: &ExecutablePlan,
    handler: &HandlerDef,
    policy: &BrowserPolicy,
) -> PlanKeys<FieldUse> {
    let reads = &handler.effects.reads;
    let mut fields = reads.fields.clone();
    for (param, input) in &handler.state {
        if let Some(field) = policy.inputs.get(input)
            && reads
                .through_parameters
                .get(param)
                .is_some_and(|columns| columns.contains(&field.field))
        {
            fields.insert(field.clone());
        }
    }
    fields.retain(|field| {
        plan.relations[&field.relation].scope == Scope::PerSession
            && !plan.relations[&field.relation].presence()
    });
    fields
}

impl BrowserPolicy {
    fn succeeds(&self, old: &Self) -> bool {
        self.partition == old.partition
            && self.position.policy >= old.position.policy
            && self.position.grants >= old.position.grants
            && self.time >= old.time
    }

    pub fn session(
        &self,
        browser: &BrowserSession,
        time: i64,
        labels: &LabelDictionary,
    ) -> Result<(Session, Clearance), Refusal> {
        let now = self
            .time
            .max(time.try_into().map_err(|_| Refusal::InvalidInput)?);
        let mut evidence = self.access.clone();
        let user = Atom::User(browser.principal.clone());
        let display = Atom::DisplayableToUser(browser.principal.clone());
        evidence.facts.push(user.clone());
        evidence.facts.push(display.clone());
        evidence.display.push(user);
        evidence.display.push(display);
        let (clearance, display) = evidence.clearances(now, self.position);
        Ok((
            Session::authenticated(
                Text::from(browser.principal.as_str()),
                labels.public(),
                clearance,
                self.partition.to_le_bytes().to_vec(),
                browser.id.clone(),
                now.try_into().map_err(|_| Refusal::InvalidInput)?,
            )
            .with_role(self.viewer_role)
            // D38 uses the ambient space boundary for local data. Foreign
            // projections carry an explicit source reader clause instead.
            .with_members(&self.space_members, labels.public()),
            display,
        ))
    }
}

/// Mints the identifiers of the rows that a browser computes or predicts. The
/// server never compares them with its own. `session` is the first session of
/// the page, because an element belongs to the identifier of its row and must
/// survive a reconnect.
fn prediction_identity(session: &[u8]) -> SpaceIdentity {
    let mut key = [0; 32];
    for (index, byte) in session.iter().enumerate() {
        key[index % 32] ^= byte;
    }
    SpaceIdentity::new(&key)
}

fn same_target(request: &BrowserSubscription, event: &Pending) -> bool {
    request.space == event.space && request.instance == event.instance && request.plan == event.plan
}

fn rekey_edits(edits: &mut [Staged], rekeys: &PlanMap<Id, Id>) {
    for (&old, &new) in rekeys {
        for edit in &mut *edits {
            match &mut edit.change {
                RowChange::Set(key, _, value) => {
                    if key.id == old {
                        key.id = new;
                    }
                    rewrite_reference(value, old, new);
                }
                RowChange::Create(_, row) => {
                    for value in row.fields.values_mut() {
                        rewrite_reference(value, old, new);
                    }
                }
                RowChange::MoveAfter(key, anchor) => {
                    if key.id == old {
                        key.id = new;
                    }
                    if anchor.id == old {
                        anchor.id = new;
                    }
                }
                RowChange::Remove(key) if key.id == old => key.id = new,
                _ => {}
            }
        }
    }
}

fn rewrite_reference(
    value: &mut Datum,
    old: commonfabric_core_ir::identity::Id,
    new: commonfabric_core_ir::identity::Id,
) {
    let _ =
        visit_value(value, &mut |value| {
            match Rc::make_mut(&mut value.value) {
                Value::Reference(crate::Reference::Handle(id)) if *id == old => *id = new,
                Value::Reference(
                    crate::Reference::Row(row) | crate::Reference::Field { row, .. },
                ) if row.id == old => row.id = new,
                _ => {}
            }
            Ok(())
        });
}

/// Visits a working copy of a value without changing the confirmed projection.
fn visit_value(
    value: &mut Datum,
    visit: &mut impl FnMut(&mut Datum) -> Result<(), Refusal>,
) -> Result<(), Refusal> {
    visit(value)?;
    if value.children().next().is_none() {
        return Ok(());
    }
    let mut child = |v: &mut Datum| visit_value(v, visit);
    match Rc::make_mut(&mut value.value) {
        Value::Record(fields) => fields.values_mut().try_for_each(child),
        Value::Object(fields) => fields.iter_mut().try_for_each(|(_, field)| child(field)),
        Value::Array(values) | Value::Set(values) => values.iter_mut().try_for_each(child),
        Value::Some(inner) | Value::Union { payload: inner, .. } => child(inner),
        Value::Reference(crate::Reference::Pattern { bindings, .. }) => {
            bindings.values_mut().try_for_each(child)
        }
        Value::Map(entries) => entries.iter_mut().try_for_each(|(key, value)| {
            child(key)?;
            child(value)
        }),
        _ => Ok(()),
    }
}

// A delivered query can supply a real reference without shipping the source relation.
fn names_row(value: &Datum, id: Id) -> bool {
    match &*value.value {
        Value::Reference(crate::Reference::Row(row) | crate::Reference::Field { row, .. }) => {
            row.id == id
        }
        _ => value.children().any(|child| names_row(child, id)),
    }
}

/// Returns the relations actually named by a well-typed event. A verb can
/// return a reference without having any read effects on the relation.
pub fn event_relations(
    plan: &ExecutablePlan,
    ty: TypeId,
    event: &Datum,
) -> Option<PlanSet<RelationId>> {
    let mut relations = PlanSet::new();
    visit_event_rows(plan, ty, event, |row| {
        relations.insert(row.relation);
    })?;
    Some(relations)
}

/// Visits the target of each row or field reference after checking the entire
/// event argument against its declared type.
pub fn visit_event_rows(
    plan: &ExecutablePlan,
    ty: TypeId,
    event: &Datum,
    mut visit: impl FnMut(&crate::RowKey),
) -> Option<()> {
    crate::eval::types::check(plan, ty, event).ok()?;
    let mut stack = vec![event];
    while let Some(value) = stack.pop() {
        if let Value::Reference(crate::Reference::Row(row) | crate::Reference::Field { row, .. }) =
            &*value.value
        {
            visit(row);
        }
        stack.extend(value.children());
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_throw_or_limit_is_shown_only_to_a_person_who_may_read_its_cause() {
        use crate::runtime::{FaultObservation, Run, RunFault};
        use commonfabric_core_kernel::Label;

        let browser = BrowserSession {
            id: vec![1],
            principal: "ada".into(),
        };
        let mut labels = LabelDictionary::new();
        let mut policy = BrowserPolicy::default();
        // The session may read what is Bob's, and the page may not show it.
        policy.access.facts.push(Atom::User("bob".into()));
        let (session, display) = policy.session(&browser, 0, &labels).unwrap();
        let mut private = |name: &str| {
            let confidentiality = vec![vec![Atom::User(name.into())]];
            let label = Label {
                confidentiality,
                ..Default::default()
            };
            labels.intern(label).unwrap()
        };
        let [own, unshown, unread] = ["ada", "bob", "carol"].map(&mut private);
        let public = labels.public();
        let mut shown = |branch: &TimedLabel, fault: &TimedLabel| {
            let run = Run {
                branch_label: branch.clone(),
                result: Err(FaultObservation {
                    fault: RunFault::FailedAssertion("Bob is away".into()),
                    label: fault.clone(),
                }),
                changes: vec![],
                observations: Default::default(),
                fuel_used: 0,
                fuel_label: public.clone(),
                bound: None,
            };
            prediction::refusal(&run, &session, &display, &mut labels)
        };
        let text = "Bob is away".into();
        assert_eq!(shown(&own, &own), Ok(Change::Threw { text }));
        for other in [&unshown, &unread] {
            assert_eq!(shown(other, &own), Err(Refusal::Refused));
            assert_eq!(shown(&own, other), Err(Refusal::Refused));
        }
        for work in [&own, &unshown, &unread] {
            let run = Run {
                branch_label: public.clone(),
                result: Err(FaultObservation {
                    fault: RunFault::FuelExhausted,
                    label: own.clone(),
                }),
                changes: vec![],
                observations: Default::default(),
                fuel_used: 5,
                fuel_label: work.clone(),
                bound: Some((Limit::Fuel, 5)),
            };
            let result = prediction::refusal(&run, &session, &display, &mut labels);
            if work == &own {
                let text = "The handler reached the fuel limit (5).".into();
                assert_eq!(result, Ok(Change::Threw { text }));
            } else {
                assert_eq!(result, Err(Refusal::Refused));
            }
        }
    }

    #[test]
    fn decoded_rows_follow_confirmed_edits_and_isolate_working_copies() {
        use crate::browser_fixture as fixture;
        use commonfabric_core_store::schema::Value as Stored;

        let mut core = BrowserCore::default();
        let mut first = fixture::baseline(&fixture::fixture());
        let request = first.subscription.clone();
        first.rows[0].row.occurrence = Some(1u64.to_be_bytes().to_vec());
        first.rows[0].row.field_labels.insert(0, 1);
        first.rows.push(fixture::confirmed(2, 1));
        core.first_with_labels(
            first,
            vec![
                (1, supplied_label("one".into())),
                (2, supplied_label("two".into())),
            ],
        )
        .unwrap();
        let key = |n| crate::RowKey {
            relation: fixture::REL,
            id: image::parse_id(&[n; 32]),
        };
        let read = |core: &mut BrowserCore, time| {
            let mut policy = core.delivery_policy(1).unwrap();
            policy.time = time;
            core.world(&request, &policy).unwrap()
        };
        let value = |world: &World, n| {
            world.rows.get(&key(n)).unwrap().fields[&fixture::KEY]
                .value
                .clone()
        };
        let mut working = read(&mut core, 0);
        let held = value(&working, 2);
        working.rows.remove(&key(2));
        assert!(Rc::ptr_eq(&held, &value(&read(&mut core, 0), 2)));

        let frame = |sequence, edits| Frame {
            sequence,
            plans: vec![],
            settlements: vec![],
            deltas: vec![ConfirmedDelta {
                session: vec![],
                window: None,
                policy: None,
                request_id: None,
                subscription: 1,
                space_position: sequence,
                user_position: None,
                edits,
            }],
        };
        let mut update = fixture::confirmed(1, 2);
        update.row.expiry = Some(7);
        update.row.field_labels.insert(0, 2);
        update.row.fields.insert(0, Stored::Int(9));
        let put = RowEdit::PutSupport(Box::new(update));
        let add = RowEdit::Put(Box::new(fixture::confirmed(3, 1)));
        core.frame(frame(2, vec![put, add])).unwrap();
        let changed = read(&mut core, 7);
        assert!(Rc::ptr_eq(&held, &value(&changed, 2)));
        assert_eq!(*value(&changed, 1), Value::Int(9));
        assert!(!changed.row_order.contains_key(&key(1)));
        assert!(!core.snapshots[&1].classes.contains_key(&1));
        assert_eq!(
            changed.rows.get(&key(1)).unwrap().fields[&fixture::KEY].label,
            core.classes[&2]
        );
        assert!(changed.rows.contains_key(&key(3)));
        assert!(!read(&mut core, 8).rows.contains_key(&key(1)));
        assert!(read(&mut core, 7).rows.contains_key(&key(1)));

        let mut invalid = fixture::confirmed(2, 2);
        invalid.row.fields.insert(0, Stored::Bool(false));
        assert!(
            core.frame(frame(3, vec![RowEdit::Put(Box::new(invalid))]))
                .is_err()
        );
        assert!(Rc::ptr_eq(&held, &value(&read(&mut core, 0), 2)));
        core.frame(frame(
            3,
            vec![RowEdit::Remove {
                relation: fixture::REL,
                id: [1; 32],
            }],
        ))
        .unwrap();
        assert!(!read(&mut core, 0).rows.contains_key(&key(1)));
        assert!(core.snapshots[&1].classes.is_empty());
    }

    #[test]
    fn removing_the_last_subscription_releases_its_plan() {
        use crate::browser_fixture as fixture;
        let mut core = BrowserCore::default();
        let plan = fixture::fixture();
        core.first(fixture::baseline(&plan)).unwrap();
        let mut next = fixture::baseline(&plan);
        next.sequence = 2;
        next.subscription.id = 2;
        next.plans.clear();
        core.first(next).unwrap();
        core.unsubscribe(1);
        assert_eq!(core.held_plan_hashes(None).count(), 1);
        core.unsubscribe(2);
        assert_eq!(core.held_plan_hashes(None).count(), 0);
    }

    #[test]
    fn removing_a_part_keeps_the_plan_of_a_gesture_in_flight() {
        use crate::browser_fixture as fixture;
        let mut core = BrowserCore::default();
        let first = fixture::fixture();
        core.first(fixture::baseline(&first)).unwrap();
        let mut next = fixture::baseline(&first);
        next.sequence = 2;
        next.subscription.id = 2;
        next.plans.clear();
        core.first(next).unwrap();
        core.tick(10_000.).unwrap();
        // A new baseline of the same view keeps its previous drawing for
        // gestures that the person made before that baseline was painted.
        core.first(First {
            sequence: 3,
            request_id: 3,
            ..fixture::baseline(&first)
        })
        .unwrap();
        core.tick(10_000.).unwrap();
        assert!(core.earlier[&1][0].mounts.root(1).is_some());
        let mut second = first.clone();
        second
            .interface
            .verbs
            .get_mut(&VerbId(0))
            .unwrap()
            .name
            .current = "put".into();
        core.first(First {
            sequence: 4,
            request_id: 4,
            ..fixture::baseline(&second)
        })
        .unwrap();
        // The new plan is installed, but the browser has not painted it yet.
        core.unsubscribe(2);
        assert_eq!(core.held_plan_hashes(None).count(), 2);
        core.unsubscribe(1);
        assert_eq!(core.held_plan_hashes(None).count(), 0);
    }

    #[test]
    fn a_page_limits_installed_bytes_across_its_subscriptions() {
        use crate::browser_fixture as fixture;
        let mut core = BrowserCore::default();
        let plan = fixture::fixture();
        let mut first = fixture::baseline(&plan);
        first.plans.push(PlanBytes {
            hash: PlanHash([0; 32]),
            bytes: vec![0; MAX_INSTALLED_BYTES],
        });
        assert_eq!(core.first(first), Err(Refusal::Limit));
        assert_eq!(
            core.take_limit(),
            Some(("plan-bytes", MAX_INSTALLED_BYTES as u64))
        );
        core.first(fixture::baseline(&plan)).unwrap();
        assert_eq!(core.held_plan_hashes(None).count(), 1);
    }

    #[test]
    fn a_page_holds_256_distinct_plans() {
        let mut plans = PlanMap::new();
        let bytes = |id: u16| {
            let mut plan = crate::browser_fixture::fixture();
            plan.header.lineage = LineageId(id.to_le_bytes().repeat(16).try_into().unwrap());
            PlanBytes {
                hash: executable_hash(&plan).unwrap(),
                bytes: encode_executable(&plan).unwrap(),
            }
        };
        install_plans(&mut plans, (1..=256).map(bytes).collect()).unwrap();
        assert_eq!(
            install_plans(&mut plans, vec![bytes(257)]),
            Err(Refusal::Limit)
        );
    }

    #[test]
    fn a_view_names_only_the_version_of_its_pattern_that_it_shows() {
        use crate::browser_fixture as fixture;

        let first = fixture::fixture();
        let mut second = fixture::fixture();
        let verb = second.interface.verbs.get_mut(&VerbId(0)).unwrap();
        verb.name.current = "put".into();
        let mut other = fixture::fixture();
        other.header.lineage = LineageId([7; 32]);
        let [a, b, c] = [&first, &second, &other].map(|plan| executable_hash(plan).unwrap());
        let held = |core: &BrowserCore, shown| core.held_plan_hashes(shown).collect::<Vec<_>>();
        let sorted = |mut hashes: Vec<PlanHash>| {
            hashes.sort();
            hashes
        };

        let mut core = BrowserCore::default();
        let mut message = fixture::baseline(&first);
        message.plans.push(PlanBytes {
            hash: c,
            bytes: encode_executable(&other).unwrap(),
        });
        core.first(message).unwrap();
        assert_eq!(held(&core, Some(1)), sorted(vec![a, c]));
        // The first version is saved again after the second one.
        for (count, plan, shown) in [(2, &second, b), (3, &first, a)] {
            core.first(First {
                request_id: count,
                sequence: count.into(),
                ..fixture::baseline(plan)
            })
            .unwrap();
            assert_eq!(held(&core, Some(1)), sorted(vec![shown, c]));
        }
        assert_eq!(held(&core, None), sorted(vec![a, b, c]));
    }

    #[test]
    fn browser_composes_the_root_once_with_its_child() {
        use crate::browser_fixture as fixture;

        let child = fixture::fixture();
        let hash = executable_hash(&child).unwrap();
        let mut parent = fixture::fixture();
        parent.header.lineage = LineageId([7; 32]);
        let sub_plan = SubPlanUseId(0);
        parent.sub_plans.insert(
            sub_plan,
            SubPlanUse {
                target: SubPlanTarget::Plan { hash },
                mode: SubPlanMode::Once,
                bindings: Default::default(),
                site: SiteId([4; 32]),
            },
        );
        let root = parent.templates.get_mut(&TemplateId(0)).unwrap();
        root.holes.clear();
        root.root = TemplateNode::Application {
            sub_plan,
            bindings: Default::default(),
        };
        parent.handlers.get_mut(&fixture::HANDLER).unwrap().bound = false;
        let mut first = fixture::baseline(&parent);
        first.plans.push(PlanBytes {
            hash,
            bytes: encode_executable(&child).unwrap(),
        });
        let mut core = BrowserCore::default();
        core.first(first).unwrap();
        let batch = core.tick_composed(0.).unwrap();
        assert!(
            batch
                .children
                .iter()
                .any(|cmd| matches!(cmd, render::Command::MountSlot { .. }))
        );
        assert_eq!(core.counters.query_evaluations, 2);
        let steady = core.tick_composed(1.).unwrap();
        assert!(steady.changes.is_empty() && steady.children.is_empty());
        assert_eq!(core.counters.query_evaluations, 4);
    }

    /// A plan that shows one number in each row and can be a part of a page.
    fn part_plan(lineage: u8) -> ExecutablePlan {
        use crate::browser_fixture as fixture;

        let mut plan = fixture::fixture();
        plan.header.lineage = LineageId([lineage; 32]);
        fixture::scan_template(&mut plan, fixture::REL, fixture::ROW).prediction =
            Prediction::ConfirmedOnly;
        plan
    }

    /// Adds `count` slots for `part` to the template of `host`.
    fn embed(host: &mut ExecutablePlan, part: &ExecutablePlan, count: usize) {
        let sub_plan = SubPlanUseId(0);
        host.sub_plans.insert(
            sub_plan,
            SubPlanUse {
                target: SubPlanTarget::Plan {
                    hash: executable_hash(part).unwrap(),
                },
                mode: SubPlanMode::Once,
                bindings: Default::default(),
                site: SiteId([3; 32]),
            },
        );
        let root = &mut host.templates.get_mut(&TemplateId(0)).unwrap().root;
        let TemplateNode::Element { children, .. } = root else {
            unreachable!()
        };
        children.extend((0..count).map(|_| TemplateNode::Application {
            sub_plan,
            bindings: Default::default(),
        }));
    }

    /// The part `plan` in the first slot of the page's row, with a label that
    /// allows second `end`.
    fn mount(plan: &ExecutablePlan, end: u64) -> views::Mount {
        views::Mount {
            parent: 0,
            template: TemplateId(0),
            row: Id::from_bytes([1; 32]),
            slot: 0,
            instance: Id::from_bytes([4; 32]),
            plan: executable_hash(plan).unwrap(),
            view: crate::browser_fixture::VIEW,
            changes: part(0, end),
        }
    }

    /// A `page` that shows `mounts`, whose plans are `parts`, before its first
    /// paint.
    fn page_with(
        page: &ExecutablePlan,
        parts: &[&ExecutablePlan],
        mounts: Vec<views::Mount>,
    ) -> (BrowserCore, BrowserPolicy) {
        let mut first = crate::browser_fixture::baseline(page);
        first.policy.time = 1;
        first.plans.extend(parts.iter().map(|plan| PlanBytes {
            hash: executable_hash(plan).unwrap(),
            bytes: encode_executable(plan).unwrap(),
        }));
        first.policy.mounts = Some(mounts);
        let policy = first.policy.clone();
        let mut core = BrowserCore::default();
        core.first(first).unwrap();
        (core, policy)
    }

    /// A page with one embedded part per second in `parts`. The label of each
    /// part's row expires after that second.
    fn page_of_parts(parts: &[u64]) -> (BrowserCore, BrowserPolicy) {
        use crate::browser_fixture as fixture;

        let child = part_plan(7);
        let mut page = fixture::fixture();
        fixture::scan_template(&mut page, fixture::REL, fixture::ROW);
        embed(&mut page, &child, parts.len());
        let mounts = parts.iter().enumerate().map(|(slot, &end)| views::Mount {
            slot: slot as u32,
            ..mount(&child, end)
        });
        page_with(&page, &[&child], mounts.collect())
    }

    /// A page with one embedded part, the first mount, which embeds the second
    /// mount.
    fn page_of_nested_parts() -> (BrowserCore, BrowserPolicy) {
        use crate::browser_fixture as fixture;

        let inner = part_plan(8);
        let mut outer = part_plan(7);
        embed(&mut outer, &inner, 1);
        let mut page = fixture::fixture();
        fixture::scan_template(&mut page, fixture::REL, fixture::ROW);
        embed(&mut page, &outer, 1);
        let mounts = vec![
            mount(&outer, 1000),
            views::Mount {
                parent: 1,
                row: Id::from_bytes([3; 32]),
                instance: Id::from_bytes([5; 32]),
                ..mount(&inner, 1000)
            },
        ];
        page_with(&page, &[&outer, &inner], mounts)
    }

    /// The delivery of a part that shows one row with the number `shown`.
    fn part(shown: i64, end: u64) -> std::sync::Arc<views::Changes> {
        attributed_part(shown, end, vec![])
    }

    fn attributed_part(
        shown: i64,
        end: u64,
        integrity: Vec<commonfabric_core_kernel::IntegrityAtom>,
    ) -> std::sync::Arc<views::Changes> {
        use crate::browser_fixture as fixture;
        let mut output = views::Output::default();
        output.rows.push(views::Row {
            id: Id::from_bytes([3; 32]),
            label: commonfabric_core_kernel::Label {
                confidentiality: vec![vec![Atom::Expires(end)]],
                ..Default::default()
            },
            fields: [(
                fixture::KEY.0,
                views::Field {
                    wrapped: false,
                    reason: None,
                    value: Some(commonfabric_core_store::schema::Value::Int(shown)),
                    labels: vec![commonfabric_core_kernel::Label {
                        integrity,
                        ..Default::default()
                    }],
                    references: Default::default(),
                },
            )]
            .into(),
        });
        views::diff(&Default::default(), &[((fixture::VIEW, 0), output)].into()).into()
    }

    /// Delivers a policy and paints it. Returns the commands for the parts and
    /// the number of shown parts that the paint computed.
    fn paint(
        core: &mut BrowserCore,
        policy: &BrowserPolicy,
        now_ms: f64,
    ) -> (Vec<render::Command>, usize) {
        let sequence = core.last_sequence + 1;
        core.frame(Frame {
            sequence,
            plans: vec![],
            settlements: vec![],
            deltas: vec![ConfirmedDelta {
                session: vec![],
                window: None,
                policy: Some(policy.clone()),
                request_id: None,
                subscription: 1,
                space_position: sequence,
                user_position: None,
                edits: vec![],
            }],
        })
        .unwrap();
        let before: Vec<_> = core.trees.windows_of(1).drawn().cloned().collect();
        let batch = core.tick_composed(now_ms).unwrap();
        let drawn = core.trees.windows_of(1).drawn();
        let computed = drawn.filter(|part| !before.iter().any(|old| Rc::ptr_eq(old, part)));
        (batch.children, computed.count())
    }

    #[test]
    fn the_browser_draws_only_the_author_of_the_confirmed_value() {
        use crate::browser_fixture as fixture;
        use commonfabric_core_kernel::IntegrityAtom;
        let mut child = part_plan(7);
        let template = child.templates.get_mut(&TemplateId(0)).unwrap();
        let hole = HoleId(0);
        template.holes.get_mut(&hole).unwrap().sink = SinkClass::ComponentProperty {
            property: "value".into(),
        };
        let TemplateNode::Element { children, .. } = &mut template.root else {
            unreachable!()
        };
        children[0] = TemplateNode::Component {
            component: "cf-author".into(),
            properties: [("value".into(), Attribute::Hole { hole })].into(),
            events: Default::default(),
            children: vec![],
        };
        commonfabric_core_verify::verify_plan(&child).unwrap();
        let mut page = fixture::fixture();
        fixture::scan_template(&mut page, fixture::REL, fixture::ROW);
        embed(&mut page, &child, 1);
        let (mut core, mut policy) = page_with(&page, &[&child], vec![mount(&child, 1000)]);
        core.tick_composed(1000.).unwrap();
        let direct = IntegrityAtom::AuthoredBy {
            sender: "reader".into(),
            message_id: None,
        };
        let agent = |name: &str| IntegrityAtom::AuthoredFor {
            principal: name.into(),
            delegate: "delegate".into(),
        };
        for (claim, expected) in [
            (agent("reader"), "Your agent"),
            (direct, "You"),
            (agent("Ben"), "Ben's agent"),
        ] {
            policy.mounts.as_mut().unwrap()[0].changes = attributed_part(10, 1000, vec![claim]);
            let (commands, _) = paint(&mut core, &policy, 2000.);
            let byline = commands.iter().any(|command| {
                let render::Command::Render(Change::SetHole { value, .. }) = command else {
                    return false;
                };
                matches!(&*value.value, Value::Text(name) if name.index_key() == expected.as_bytes())
            });
            assert!(byline, "{commands:?}");
            let (again, _) = paint(&mut core, &policy, 2000.);
            assert!(again.is_empty(), "{again:?}");
        }
    }

    #[test]
    fn an_answer_computes_only_the_parts_that_it_changes() {
        const LATE: u64 = 1000;
        for count in [2, 12] {
            let (mut core, mut policy) = page_of_parts(&vec![LATE; count]);
            core.tick_composed(1000.).unwrap();
            let (commands, unchanged) = paint(&mut core, &policy, 2000.);
            assert_eq!(commands, []);

            policy.mounts.as_mut().unwrap()[1].changes = part(1, LATE);
            let (commands, changed) = paint(&mut core, &policy, 3000.);
            assert!(
                matches!(
                    &commands[..],
                    [render::Command::Render(Change::SetHole { .. })]
                ),
                "{commands:?}"
            );
            assert_eq!((unchanged, changed), (0, 1), "{count} parts");
        }
    }

    /// Delivers the number `shown` for the mount at `index`. Checks that the
    /// paint computes that part alone and changes one text on the page. Returns
    /// the instance that shows the text.
    fn change_one(
        core: &mut BrowserCore,
        policy: &mut BrowserPolicy,
        index: usize,
        shown: i64,
        now_ms: f64,
    ) -> InstanceRef {
        policy.mounts.as_mut().unwrap()[index].changes = part(shown, 1000);
        let before: Vec<_> = core.trees.windows_of(1).drawn().cloned().collect();
        let (commands, computed) = paint(core, policy, now_ms);
        let after: Vec<_> = core.trees.windows_of(1).drawn().cloned().collect();
        assert_eq!((before.len(), after.len(), computed), (2, 2, 1));
        assert!(!Rc::ptr_eq(&before[index], &after[index]));
        let [
            render::Command::Render(Change::SetHole {
                instance, value, ..
            }),
        ] = &commands[..]
        else {
            panic!("{commands:?}")
        };
        assert_eq!(*value.value, Value::Int(shown));
        instance.clone()
    }

    #[test]
    fn a_changed_part_inside_an_unchanged_part_is_computed_alone() {
        let (mut core, mut policy) = page_of_nested_parts();
        core.tick_composed(1000.).unwrap();
        assert_eq!(paint(&mut core, &policy, 2000.), (vec![], 0));
        let inner = change_one(&mut core, &mut policy, 1, 1, 3000.);
        // The next change finds the same text on the page.
        assert_eq!(change_one(&mut core, &mut policy, 1, 2, 4000.), inner);
    }

    #[test]
    fn an_unchanged_part_inside_a_changed_part_stays_on_the_page() {
        let (mut core, mut policy) = page_of_nested_parts();
        core.tick_composed(1000.).unwrap();
        let outer = change_one(&mut core, &mut policy, 0, 1, 2000.);
        // Both parts are still on the page and can change.
        let inner = change_one(&mut core, &mut policy, 1, 2, 3000.);
        assert_ne!(inner, outer);
        assert_eq!(change_one(&mut core, &mut policy, 0, 3, 4000.), outer);
    }

    #[test]
    fn a_part_expires_when_only_its_plan_names_the_deadline() {
        use crate::browser_fixture as fixture;

        let mut child = part_plan(7);
        let policy = PolicyId(0);
        child.policies.insert(
            policy,
            PolicyDef {
                confidentiality: Confidentiality {
                    clauses: [PolicyClause {
                        alternatives: [PolicyAtom {
                            kind: atom_kind::EXPIRES,
                            parameters: vec![AtomParameter::Time { ticks: 3 }],
                            guards: Default::default(),
                            evidence: Default::default(),
                        }]
                        .into(),
                    }]
                    .into(),
                },
                integrity: IntegrityExpr::None,
                authorship: None,
                represented_principal: None,
                authorized_writers: None,
            },
        );
        let view = child.views.get_mut(&fixture::VIEW).unwrap();
        view.label = LabelExpr::Declared { policy };
        view.inputs.insert(ViewInput::PolicyPosition);

        let mut page = fixture::fixture();
        fixture::scan_template(&mut page, fixture::REL, fixture::ROW);
        embed(&mut page, &child, 1);
        // The delivered row lasts much longer than the view that shows it.
        let (mut core, policy) = page_with(&page, &[&child], vec![mount(&child, 1000)]);
        core.tick_composed(1000.).unwrap();
        assert_eq!(core.next_deadline(1000.), Some(4));
        assert_eq!(paint(&mut core, &policy, 3000.), (vec![], 0));
        assert_eq!(core.next_deadline(3000.), Some(4));
        let batch = core.tick_composed(4000.).unwrap();
        assert!(
            matches!(
                batch.children.as_slice(),
                [render::Command::Render(Change::Unmount { .. })]
            ),
            "{:?}",
            batch.children
        );
    }

    #[test]
    fn an_unchanged_part_is_computed_again_when_its_evidence_changes() {
        let (mut core, mut policy) = page_of_parts(&[3, 1000]);
        core.tick_composed(1000.).unwrap();
        // The label allows second 3. Then the part goes, and the other stays.
        assert_eq!(paint(&mut core, &policy, 3000.), (vec![], 0));
        let (commands, computed) = paint(&mut core, &policy, 4000.);
        assert!(
            matches!(
                &commands[..],
                [render::Command::Render(Change::Unmount { .. })]
            ),
            "{commands:?}"
        );
        assert_eq!(computed, 1);

        // The time of a delivery counts also when the browser's clock is late.
        let (mut core, mut policy_late) = page_of_parts(&[3, 1000]);
        core.tick_composed(1000.).unwrap();
        policy_late.time = 4;
        let (commands, _) = paint(&mut core, &policy_late, 1500.);
        assert_eq!(commands.len(), 1, "{commands:?}");

        // Other evidence about the reader computes every part.
        let (mut core, _) = page_of_parts(&[1000, 1000]);
        core.tick_composed(1000.).unwrap();
        policy = core.snapshots[&1].policy.clone();
        policy.access.facts.push(Atom::User("did:key:other".into()));
        assert_eq!(paint(&mut core, &policy, 2000.), (vec![], 2));
        assert_eq!(paint(&mut core, &policy, 3000.), (vec![], 0));
        policy.position.grants += 1;
        assert_eq!(paint(&mut core, &policy, 4000.), (vec![], 2));
    }

    #[test]
    fn a_handler_writes_the_session_fields_of_its_state_whether_or_not_a_page_binds_them() {
        use crate::browser_fixture as fixture;

        let mut plan = fixture::fixture();
        let (input, param) = (InputId(0), ParameterId(1));
        let ty = TypeId(plan.types.len() as u32);
        plan.types.push(TypeDef::Reference {
            kind: RefKind::Writable {
                row_type: fixture::ROW,
                field: fixture::COUNT,
            },
        });
        plan.inputs.insert(
            input,
            InputDef {
                ty,
                kind: InputKind::Reference {
                    reads: Default::default(),
                    writes: [fixture::COUNT].into(),
                },
                default: None,
                requires_integrity: None,
                wish: None,
                scope: None,
            },
        );
        let def = plan.handlers.get_mut(&fixture::HANDLER).unwrap();
        def.state.insert(param, input);
        def.effects = EffectSummary {
            writes_through_parameters: [(param, [fixture::COUNT].into())].into(),
            ..Default::default()
        };
        let writes =
            |plan: &ExecutablePlan| session_writes(plan, &plan.handlers[&fixture::HANDLER]);
        assert!(writes(&plan).is_empty());
        plan.relations.get_mut(&fixture::REL).unwrap().scope = Scope::PerSession;
        let count = FieldUse {
            relation: fixture::REL,
            field: fixture::COUNT,
        };
        assert_eq!(writes(&plan), [count].into());
    }

    #[test]
    fn only_the_server_knows_which_instance_a_lost_press_created() {
        use crate::browser_fixture as fixture;

        let mut plan = fixture::fixture();
        let public = LabelDictionary::new().public();
        let run = crate::runtime::Run {
            result: Ok(Datum::new(Value::Undefined, public.clone())),
            changes: vec![],
            observations: Default::default(),
            branch_label: public.clone(),
            fuel_used: 0,
            fuel_label: public,
            bound: None,
        };
        let world = World::default();
        let known =
            |plan: &ExecutablePlan| tab_lists::knows_result(plan, fixture::HANDLER, &run, &world);
        assert!(known(&plan));
        let handler = plan.handlers.get_mut(&fixture::HANDLER).unwrap();
        handler.effects.creates_instances.insert(SubPlanUseId(0));
        assert!(!known(&plan));
        let handler = plan.handlers.get_mut(&fixture::HANDLER).unwrap();
        handler.effects.creates_instances.clear();
        handler.effects.context.insert(ContextValue::SessionKey);
        assert!(!known(&plan));
    }

    #[test]
    fn confirmed_submission_reuses_only_a_current_paint() {
        use crate::browser_fixture as fixture;

        let mut plan = fixture::fixture();
        fixture::scan_template(&mut plan, fixture::REL, fixture::ROW).prediction =
            Prediction::ConfirmedOnly;
        let view = plan.views.get_mut(&fixture::VIEW).unwrap();
        view.inputs.insert(ViewInput::TimeBucket { seconds: 60 });
        let mut core = BrowserCore::default();
        core.first(fixture::baseline(&plan)).unwrap();
        core.tick(10_000.).unwrap();
        let instance = (*core.subscriptions.nodes(1).keys().next().unwrap()).clone();
        let click = || Gesture {
            instance: instance.clone(),
            binding: 0,
            event_type: "click".into(),
            handles: Default::default(),
            payload: Default::default(),
        };
        let painted = core.counters.query_evaluations;
        assert!(painted > 0);
        // The view reads the minute, so it stays current until second 60.
        for (index, now) in [10_001., 11_000., 59_999.].into_iter().enumerate() {
            let submission = core.submit(click(), now).unwrap();
            assert!(submission.render.changes.is_empty());
            assert_eq!(submission.event.unwrap().id, core.pending[index].id);
            assert_eq!(core.counters.query_evaluations, painted);
        }

        core.submit(click(), 60_000.).unwrap();
        assert!(core.counters.query_evaluations > painted);
    }

    #[test]
    fn a_submission_paints_again_when_the_clock_goes_back() {
        use crate::browser_fixture as fixture;

        let mut core = BrowserCore::default();
        core.first(fixture::baseline(&fixture::fixture())).unwrap();
        core.tick(10_000.).unwrap();
        assert!(core.shows_current(10) && core.shows_current(11));
        assert!(!core.shows_current(9));
    }

    #[test]
    fn a_private_text_draft_can_resume_in_a_field_with_fewer_readers() {
        let ada = Atom::User("ada".into());
        let ben = Atom::User("ben".into());
        let both = [vec![ada.clone(), ben]];
        let own = [vec![ada]];
        assert!(draft_fits(&both, &own));
        assert!(!draft_fits(&own, &both));
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn an_optional_draft_observes_both_presence_and_payload() {
        use commonfabric_core_compiler::{
            CompileRequest, CompileResponse, LockMode, compile_in_process,
        };
        use commonfabric_core_kernel::Label;
        let source = include_str!("../../../../shell/test/optional-draft.fixture.tsx");
        let CompileResponse::Analyzed {
            executable: Some(compiled),
            ..
        } = compile_in_process(&CompileRequest {
            entry: "main.tsx".into(),
            modules: [("main.tsx".into(), source.into())].into(),
            lock: None,
            edits: Default::default(),
            lock_mode: LockMode::Init,
            limits: Default::default(),
        })
        else {
            panic!("expected the draft pattern to compile")
        };
        let plan = decode_executable(&compiled.plan_bytes).unwrap();
        let (&relation, definition) = plan
            .relations
            .iter()
            .find(|(_, r)| r.scope == Scope::PerSession)
            .unwrap();
        let (&field, column) = definition.fields.first_key_value().unwrap();
        let slot = (session_key([1; 32], relation, 0), field);
        let mut labels = LabelDictionary::new();
        let private = |name: &str| Label {
            confidentiality: vec![vec![Atom::User(name.into())]],
            ..Label::default()
        };
        let presence = labels.intern(private("alice")).unwrap();
        let content = labels
            .intern(Label {
                integrity: supplied_label("writer".into()).integrity,
                ..private("bob")
            })
            .unwrap();
        let text = Value::Text("Milk".into());
        let draft = Datum::new(
            Value::Some(Datum::new(text.clone(), content.clone())),
            presence.clone(),
        );
        assert!(!valid_input(&plan, &column.ty, &draft));
        let fields = session_payload(&plan, [(slot.clone(), draft)].into(), &mut labels).unwrap();
        let sent = &fields[&slot];
        assert!(valid_input(&plan, &column.ty, sent));
        assert_eq!(*sent.value, text);
        let expected = labels
            .intern(Label {
                confidentiality: vec![
                    vec![Atom::User("alice".into())],
                    vec![Atom::User("bob".into())],
                ],
                ..supplied_label("writer".into())
            })
            .unwrap();
        assert_eq!(sent.label, expected);
    }

    /// CLIENT-50 rules out a prediction from unseen state. Only the public
    /// branch arguments can prove which of two drafts a commit clears.
    #[test]
    fn terminal_assignment_respects_event_branches_and_early_returns() {
        let arg = |field| Instruction {
            operation: Operation::RowGet {
                row: ValueId(0),
                field: FieldId(field),
            },
            result: Some(TypeId(0)),
        };
        let arm = |exit| {
            Box::new(Arm {
                arguments: vec![],
                body: Block {
                    parameters: vec![],
                    instructions: vec![],
                    result: None,
                    exit,
                },
            })
        };
        let reset = |reference| {
            Box::new(Arm {
                arguments: vec![ValueId(reference)],
                body: Block {
                    parameters: vec![TypeId(1)],
                    instructions: vec![
                        Instruction {
                            result: Some(TypeId(2)),
                            operation: Operation::Constant {
                                constant: ConstantId(4),
                            },
                        },
                        Instruction {
                            result: None,
                            operation: Operation::FieldSet {
                                reference: ValueId(0),
                                value: ValueId(1),
                            },
                        },
                    ],
                    result: None,
                    exit: Exit::Yield { value: None },
                },
            })
        };
        let body = Block {
            parameters: vec![TypeId(3), TypeId(1), TypeId(1)],
            result: None,
            instructions: vec![
                arg(0),
                Instruction {
                    result: None,
                    operation: Operation::If {
                        condition: ValueId(3),
                        yes: arm(Exit::Return { value: None }),
                        no: arm(Exit::Yield { value: None }),
                    },
                },
                arg(1),
                Instruction {
                    result: None,
                    operation: Operation::If {
                        condition: ValueId(4),
                        yes: reset(2),
                        no: reset(1),
                    },
                },
            ],
            exit: Exit::Return { value: None },
        };
        let mut labels = LabelDictionary::new();
        let public = labels.public();
        let author = supplied_label("Ada".into());
        let authored = labels.intern(author.clone()).unwrap();
        let private = [vec![], author.integrity].map(|integrity| {
            let confidentiality = vec![vec![Atom::User("Ada".into())]];
            let label = commonfabric_core_kernel::Label {
                confidentiality,
                integrity,
            };
            labels.intern(label).unwrap()
        });
        let run = |erase, thread, label| {
            let event = PlanTable::from([
                (0, Datum::new(Value::Bool(erase), label)),
                (1, Datum::new(Value::Bool(thread), public.clone())),
            ]);
            terminal_assignment(body.parameters.len(), &body.instructions, &event, &labels)
        };
        assert_eq!(
            run(false, false, public.clone()),
            Some((ParameterId(1), ConstantId(4)))
        );
        assert_eq!(
            run(false, true, public.clone()),
            Some((ParameterId(2), ConstantId(4)))
        );
        assert_eq!(
            run(false, true, authored),
            Some((ParameterId(2), ConstantId(4)))
        );
        assert_eq!(run(true, true, public.clone()), None);
        for private in private {
            assert_eq!(run(false, false, private), None);
        }
    }
}
