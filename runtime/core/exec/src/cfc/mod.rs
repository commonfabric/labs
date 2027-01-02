//! Authenticated execution context and caller-visible delivery gates.

use commonfabric_core_ir::plan::{self as ir, AtomParameter, atom_kind};
use commonfabric_core_kernel::{Atom, IntegrityPattern, MemoPosition, ReadLimit, make_principal};
use std::rc::Rc;

/// Evidence resolved for one viewer at the release position.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Stored {
    pub facts: Vec<Atom>,
    pub display: Vec<Atom>,
    pub required: Vec<IntegrityPattern>,
    /// What the session says it will read at most (IDENT-17).
    pub limit: Option<ReadLimit>,
    /// The person who lets the session read as that person (IDENT-24).
    pub granted: Option<Granted>,
}

/// A person as whom a session of somebody else reads, within the grant's limit.
#[derive(Clone, PartialEq, Eq)]
pub struct Granted {
    pub facts: Vec<Atom>,
    pub limit: Option<ReadLimit>,
}

impl Stored {
    /// The clearance for a read and the one for what is shown.
    pub fn clearances(&self, time: u64, position: MemoPosition) -> (Clearance, Clearance) {
        let resolve = |facts: &[Atom]| {
            let new = |facts: &[Atom]| {
                let principal = make_principal(time, facts);
                Clearance::new(&principal, &self.required, position, self.limit.as_ref())
            };
            let own = new(facts);
            #[cfg(not(target_arch = "wasm32"))]
            let own = match exchange::release_reader(facts) {
                Some(reader) => new(&[facts, &[reader]].concat()),
                None => own,
            };
            match &self.granted {
                Some(Granted { facts, limit }) => own.or_as(facts, limit.as_ref()),
                None => own,
            }
        };
        // A projection checks both the session and its display. Both carry
        // the label all the way to the receiving client.
        (
            resolve(&self.facts).for_labeled_delivery(),
            resolve(&self.display).for_labeled_delivery(),
        )
    }
}

use crate::runtime::{Run, RunFault};
use commonfabric_core_ir::plan::{ContextValue, ParameterSource, Text};
use commonfabric_core_kernel::{
    Clearance, KernelFault, LabelDictionary, LedBy, Observed, TimedLabel,
};

use crate::{Datum, Refusal, RowKey, Value, World};

/// Facts supplied by the authenticated host for one execution or delivery.
#[derive(Clone)]
pub struct Session {
    pub(crate) members: Option<crate::runtime::MemberSnapshot>,
    pub(crate) viewer_role: Option<commonfabric_core_store::schema::Role>,
    principal: Datum,
    session_key: Option<Text>,
    owner: Option<Text>,
    #[cfg(not(target_arch = "wasm32"))]
    review: Option<Rc<ReviewTarget>>,
    #[cfg(not(target_arch = "wasm32"))]
    template_review: Option<(ir::PlanHash, ir::HandlerId, u64, Rc<ir::UiContract>)>,
    #[cfg(not(target_arch = "wasm32"))]
    command: Option<Rc<GivenCommand>>,
    clearance: Clearance,
    partition: Vec<u8>,
    trust_context: Vec<u8>,
    time: i64,
}

impl Session {
    /// Captures the session principal, partition, and trust context from the host.
    pub fn authenticated(
        principal: Text,
        principal_label: TimedLabel,
        clearance: Clearance,
        partition: Vec<u8>,
        trust_context: Vec<u8>,
        time: i64,
    ) -> Self {
        Self {
            members: None,
            viewer_role: None,
            session_key: Some(principal.clone()),
            principal: Datum::new(Value::Principal(principal), principal_label),
            owner: None,
            #[cfg(not(target_arch = "wasm32"))]
            review: None,
            #[cfg(not(target_arch = "wasm32"))]
            template_review: None,
            #[cfg(not(target_arch = "wasm32"))]
            command: None,
            clearance,
            partition,
            trust_context,
            time,
        }
    }

    /// RULING-PENDING(IDENT-4) A delegated session authenticates a separate signing key.
    pub fn bind_session_key(&mut self, key: Text) {
        self.session_key = Some(key);
    }

    /// A replay without an authenticated signer must refuse reads of `sessionKey`.
    pub fn clear_session_key(&mut self) {
        self.session_key = None;
    }

    pub(crate) fn with_members(
        mut self,
        entries: &[crate::runtime::SpaceMember],
        label: TimedLabel,
    ) -> Self {
        if !entries.is_empty()
            && self
                .viewer_role
                .is_some_and(|role| role >= commonfabric_core_store::schema::Role::Reader)
        {
            self.members = Some(crate::runtime::MemberSnapshot::new(entries, label));
        }
        self
    }

    pub(crate) fn with_role(mut self, role: Option<commonfabric_core_store::schema::Role>) -> Self {
        self.viewer_role = role;
        self
    }

    pub(crate) fn viewer_label(
        &self,
        labels: &mut LabelDictionary,
    ) -> Result<TimedLabel, KernelFault> {
        let Value::Principal(name) = &*self.principal.value else {
            unreachable!()
        };
        labels.intern(commonfabric_core_kernel::Label {
            confidentiality: vec![vec![Atom::User(
                String::from_utf8_lossy(name.index_key()).into_owned(),
            )]],
            integrity: vec![],
        })
    }

    /// Binds the owner recorded by the authenticated host for this instance.
    pub fn bind_owner(&mut self, owner: Text) {
        self.owner = Some(owner);
    }

    pub(crate) fn is_reader(&self, reader: &Text) -> bool {
        matches!(&*self.principal.value, Value::Principal(actor) if actor == reader)
    }

    /// The principal that a read by this session is for.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn reader(&self) -> Option<Text> {
        match &*self.principal.value {
            Value::Principal(actor) => Some(actor.clone()),
            _ => None,
        }
    }

    pub(crate) fn owns(&self, required: &Text) -> bool {
        self.acts_for(self.owner.as_ref(), required)
    }

    /// Whether this person is `required`, and `owner` is as well.
    pub(crate) fn acts_for(&self, owner: Option<&Text>, required: &Text) -> bool {
        !required.index_key().is_empty()
            && owner == Some(required)
            && matches!(&*self.principal.value, Value::Principal(actor) if actor == required)
    }

    /// Computes the public address solely from the authenticated subject.
    pub fn home_space(&self) -> [u8; 32] {
        let Value::Principal(text) = &*self.principal.value else {
            unreachable!()
        };
        commonfabric_core_ir::identity::home_space(text.index_key())
    }

    /// The clearance already resolved by the host at the current policy position.
    pub fn clearance(&self) -> &Clearance {
        &self.clearance
    }

    /// Supplies ambient values independently of request parameters.
    pub(crate) fn context(&self, world: &mut World, labels: &LabelDictionary) {
        world
            .context
            .insert(ContextValue::Principal, self.principal.clone());
        if let Some(key) = &self.session_key {
            world.context.insert(
                ContextValue::SessionKey,
                Datum::new(Value::Principal(key.clone()), self.principal_label()),
            );
        } else {
            world.context.remove(&ContextValue::SessionKey);
        }
        world.context.insert(
            ContextValue::Time,
            Datum::new(Value::Time(self.time), labels.public()),
        );
    }

    pub(crate) fn parameter(
        &self,
        source: &ParameterSource,
        labels: &LabelDictionary,
    ) -> Option<Datum> {
        match source {
            ParameterSource::CurrentDate => Some(Datum::new(
                Value::Date(self.time.div_euclid(86400)),
                labels.public(),
            )),
            ParameterSource::Viewer => Some(self.principal.clone()),
            ParameterSource::TimeBucket { seconds } => {
                let seconds = i64::try_from(*seconds).ok()?;
                let time = self
                    .time
                    .checked_div_euclid(seconds)?
                    .checked_mul(seconds)?;
                Some(Datum::new(Value::Time(time), labels.public()))
            }
            _ => None,
        }
    }

    pub fn principal_key(&self) -> &[u8] {
        match &*self.principal.value {
            Value::Principal(name) => name.index_key(),
            _ => self.partition(),
        }
    }

    pub(crate) fn principal_label(&self) -> TimedLabel {
        self.principal.label.clone()
    }

    /// Derives both decisions from the same authenticated grant snapshot.
    pub(crate) fn release(
        &self,
        access: &Stored,
        time: u64,
        position: MemoPosition,
    ) -> Result<(Self, Clearance), Refusal> {
        let (clearance, display) = access.clearances(time, position);
        Ok((
            Self {
                time: time.try_into().map_err(|_| Refusal::InvalidInput)?,
                clearance,
                ..self.clone()
            },
            display,
        ))
    }

    pub fn event_time(&self) -> i64 {
        self.time
    }

    pub(crate) fn at_event_time(&self, time: i64) -> Self {
        Self {
            time,
            ..self.clone()
        }
    }

    pub(crate) fn partition(&self) -> &[u8] {
        &self.partition
    }

    pub(crate) fn sharing_scope(&self) -> (&[u8], &[u8]) {
        (&self.partition, &self.trust_context)
    }
}

/// Checks a compound value's shape and each of its contents through the kernel.
pub fn readable(
    datum: &Datum,
    clearance: &Clearance,
    labels: &mut LabelDictionary,
) -> Result<bool, KernelFault> {
    if !labels.can_access_id(clearance, &datum.label)? {
        return Ok(false);
    }
    for value in datum.children() {
        if !readable(value, clearance, labels)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Checks a value like [`readable`] and uses only the labels that decide the answer.
/// If a part is refused, these are its label and the labels of what holds it. The
/// parts beside it decide nothing.
#[cfg(any(feature = "server", not(target_arch = "wasm32")))]
pub(crate) fn admits(
    datum: &Datum,
    clearance: &Clearance,
    labels: &mut LabelDictionary,
) -> Result<bool, KernelFault> {
    if labels.untraced(|labels| readable(datum, clearance, labels))? {
        return Ok(true);
    }
    let mut refused = vec![datum];
    while let Some(part) = refused.pop() {
        if labels.can_access_id(clearance, &part.label)? {
            for child in part.children() {
                if !labels.untraced(|labels| readable(child, clearance, labels))? {
                    refused.push(child);
                    break;
                }
            }
        }
    }
    Ok(false)
}

/// Checks the event outcome and work label together before exposing any verdict.
pub(crate) fn event_admitted(
    run: &Run,
    clearance: &Clearance,
    labels: &mut LabelDictionary,
) -> Result<(), Refusal> {
    Refusal::checked(labels.check_read(clearance, &run.fuel_label)?)?;
    match &run.result {
        Ok(result) => require_read(result, clearance, labels),
        Err(error) => {
            Refusal::checked(labels.check_read(clearance, &error.label)?)?;
            #[cfg(not(target_arch = "wasm32"))]
            if let Some(reason) = &error.reason {
                use commonfabric_core_store::schema::outcome::ReasonClass;
                return Err(match reason.class() {
                    ReasonClass::Evidence => Refusal::Evidence,
                    ReasonClass::Handler => Refusal::Handler,
                    _ => Refusal::Observed(Box::new(reason.clone())),
                });
            }
            Err(query_fault(error.fault.clone()))
        }
    }
}

/// Preserves the first decision on the value or one of its children.
pub(crate) fn require_read(
    value: &Datum,
    clearance: &Clearance,
    labels: &mut LabelDictionary,
) -> Result<(), Refusal> {
    Refusal::checked(labels.check_read(clearance, &value.label)?)?;
    for child in value.children() {
        require_read(child, clearance, labels)?;
    }
    Ok(())
}

/// A fault crosses the delivery boundary only if both its label and the work label fit.
pub(crate) fn query_fault(fault: RunFault) -> Refusal {
    match fault {
        RunFault::FuelExhausted | RunFault::ResourceLimit | RunFault::CallDepth => Refusal::Limit,
        RunFault::MissingRow => Refusal::Missing,
        RunFault::FailedAssertion(_) => Refusal::Handler,
        fault if fault.is_computation() => Refusal::Handler,
        _ => Refusal::Unavailable,
    }
}

/// Joins two observed labels, refusing evaluation on any kernel error.
#[cfg_attr(target_arch = "wasm32", inline(never))]
pub(crate) fn join(
    labels: &mut LabelDictionary,
    left: &TimedLabel,
    right: &TimedLabel,
) -> Result<TimedLabel, Refusal> {
    labels.join_ids(left, right).map_err(Refusal::from)
}

/// Adds an input to what a result depends on.
pub(crate) fn depend(
    labels: &mut LabelDictionary,
    on: &mut Observed,
    input: &TimedLabel,
) -> Result<(), Refusal> {
    labels.depend(on, input).map_err(Refusal::from)
}

/// What a result depends on that depends on both.
pub(crate) fn both(
    labels: &mut LabelDictionary,
    left: &Observed,
    right: &Observed,
) -> Result<Observed, Refusal> {
    labels.combined(left, right).map_err(Refusal::from)
}

/// Gives a value computed from `label` and from what `on` observed its label.
pub(crate) fn include(
    labels: &mut LabelDictionary,
    on: &Observed,
    label: &mut TimedLabel,
) -> Result<(), Refusal> {
    let mut all = on.clone();
    depend(labels, &mut all, label)?;
    *label = labels.computed(&all);
    Ok(())
}

/// Whether no label within a value restricts a reader. Integrity does not matter.
pub(crate) fn is_public(value: &Datum, labels: &LabelDictionary) -> bool {
    labels.is_public(&value.label) && value.children().all(|child| is_public(child, labels))
}

/// A read observes additional confidentiality without transforming the value.
pub(crate) fn observe(
    labels: &mut LabelDictionary,
    value: &TimedLabel,
    observation: &TimedLabel,
) -> Result<TimedLabel, Refusal> {
    if observation == &labels.public() {
        return Ok(value.clone());
    }
    let by = labels.observed(observation)?;
    labels
        .passed_on(&[value], LedBy::Data(&by))
        .map_err(Refusal::from)
}

/// Adds the label that the plan declares for the place of a value.
pub(crate) fn declare(
    labels: &mut LabelDictionary,
    value: &TimedLabel,
    declared: &TimedLabel,
) -> Result<TimedLabel, Refusal> {
    if declared == &labels.public() {
        return Ok(value.clone());
    }
    labels
        .passed_on(&[value], LedBy::Declared(declared))
        .map_err(Refusal::from)
}

/// The label of a read of a whole collection. The read is refused if the host
/// left out one of the rows (LABEL-39).
pub(crate) fn membership(
    world: &World,
    relation: ir::RelationId,
    labels: &mut LabelDictionary,
) -> Result<TimedLabel, Refusal> {
    if world.withholds_any(relation) {
        return Err(Refusal::Unavailable);
    }
    membership_bound(world, relation, labels)
}

/// The label of a read of one row. The read is refused if the host left out
/// that row, unless this reader finds nothing there (DATA-15). Other rows do not
/// matter.
pub(crate) fn row_membership(
    world: &World,
    key: &RowKey,
    labels: &mut LabelDictionary,
) -> Result<TimedLabel, Refusal> {
    if world.omitted.contains_key(key) && !world.tombstones.contains_key(key) {
        return Err(Refusal::Unavailable);
    }
    membership_bound(world, key.relation, labels)
}

/// Reads of present and absent rows use the same authenticated bound.
pub(crate) fn membership_bound(
    world: &World,
    relation: ir::RelationId,
    labels: &mut LabelDictionary,
) -> Result<TimedLabel, Refusal> {
    let declared = world
        .existence
        .get(&relation)
        .ok_or_else(|| Refusal::fault("collection label"))?;
    // RULING-PENDING(LABEL-80)
    let bound = world.existence_ceilings.get(&relation).or_else(|| {
        world
            .destinations
            .get(&crate::runtime::Destination::Membership(relation))
            .map(|policy| &policy.ceiling)
    });
    match bound {
        Some(bound) => join(labels, declared, bound),
        None => Ok(declared.clone()),
    }
}

/// Applies the stored field's integrity requirement before joining read labels.
pub(crate) fn project_field(
    world: &World,
    field: (ir::RelationId, ir::FieldId),
    ty: &ir::FieldType,
    stored: Option<&Datum>,
    labels: &mut LabelDictionary,
) -> Result<Datum, Refusal> {
    let declared = world
        .field_labels
        .get(&field)
        .ok_or_else(|| Refusal::fault("field declaration"))?;
    let mut value = stored
        .cloned()
        .unwrap_or_else(|| Datum::new(Value::Undefined, declared.clone()));
    value.label = project_label(world, ty, &value.label, declared, labels)?;
    Ok(value)
}

/// Whether a row lacks a value that this plan requires. A later save can have
/// removed the field. Only what a view does with it then fails (VIEW-79). A
/// field that each person has a value of can be without one. The same goes for a
/// stored pattern that cannot be resolved here.
pub(crate) fn lost(
    plan: &ir::ExecutablePlan,
    column: ir::FieldUse,
    stored: Option<&Datum>,
) -> bool {
    if stored.is_some_and(|value| crate::client::unresolved(plan, &column, value)) {
        return true;
    }
    let ty = &plan.relations[&column.relation].fields[&column.field].ty;
    !plan.interface.field_scopes.contains_key(&column)
        && stored.is_none_or(|value| matches!(*value.value, Value::Undefined))
        && !ty.optional
        && !matches!(
            plan.types[ty.ty.0 as usize],
            ir::TypeDef::Optional { .. } | ir::TypeDef::Unit
        )
}

/// Applies field policy to an encoded value without decoding its payload.
pub(crate) fn project_label(
    world: &World,
    ty: &ir::FieldType,
    stored: &TimedLabel,
    declared: &TimedLabel,
    labels: &mut LabelDictionary,
) -> Result<TimedLabel, Refusal> {
    if let Some(floor) = ty.requires_integrity {
        let required = world
            .integrity
            .get(&floor)
            .ok_or_else(|| Refusal::fault("integrity floor"))?;
        // A guard can read the reason even when this check stops the projection.
        labels.note(stored);
        Refusal::checked(labels.check_evidence(required, stored)?)?;
    }
    declare(labels, stored, declared)
}

/// Compares trusted worlds for a conservative viewer class at the current position.
pub(crate) fn same_visibility(
    world: &World,
    arguments: &[Datum],
    a: &Session,
    b: &Session,
    labels: &mut LabelDictionary,
) -> bool {
    if a.time != b.time || a.sharing_scope() != b.sharing_scope() {
        return false;
    }
    let mut compare = |label: &TimedLabel| {
        matches!(
            (labels.can_access_id(a.clearance(), label), labels.can_access_id(b.clearance(), label)),
            (Ok(left), Ok(right)) if left == right
        )
    };
    let mut seen = crate::Seen::new();
    fn walk(
        datum: &Datum,
        seen: &mut crate::Seen<*const Value>,
        compare: &mut impl FnMut(&TimedLabel) -> bool,
    ) -> bool {
        if !compare(&datum.label) {
            return false;
        }
        if !seen.insert(Rc::as_ptr(&datum.value)) {
            return true;
        }
        datum.children().all(|child| walk(child, seen, compare))
    }
    fn order(
        key: &crate::runtime::QueryOrder,
        seen: &mut crate::Seen<*const Value>,
        compare: &mut impl FnMut(&TimedLabel) -> bool,
    ) -> bool {
        use crate::runtime::QueryOrder::*;
        match key {
            Field { value, .. } => walk(value, seen, compare),
            Tuple { keys, .. } => keys.iter().all(|key| order(key, seen, compare)),
            _ => true,
        }
    }
    arguments
        .iter()
        .all(|arg| walk(arg, &mut seen, &mut compare))
        && world.cursors.values().all(|cursor| {
            cursor
                .fields
                .values()
                .all(|v| walk(v, &mut seen, &mut compare))
                && order(&cursor.input_order, &mut seen, &mut compare)
        })
        && world
            .destinations
            .values()
            .all(|policy| compare(&policy.ceiling))
        && world
            .reasons
            .values()
            .all(|v| walk(v, &mut seen, &mut compare))
        && world
            .existence
            .values()
            .chain(world.existence_ceilings.values())
            .chain(world.field_labels.values())
            .chain(world.tombstones.values())
            .chain(world.row_order.values().map(|(_, label)| label))
            .all(&mut compare)
        && world.rows.values().all(|row| {
            compare(&row.existence)
                && row
                    .fields
                    .values()
                    .all(|v| walk(v, &mut seen, &mut compare))
        })
        && world
            .query_parameters
            .values()
            .all(|v| walk(v, &mut seen, &mut compare))
        && world
            .context
            .values()
            .all(|v| walk(v, &mut seen, &mut compare))
}

/// Resolves portable static atoms for flow checking and execution.
pub fn lower_atom(atom: ir::PolicyAtom) -> Result<Option<Atom>, Refusal> {
    if !commonfabric_core_verify::reader_parameters(&atom) {
        return Err(Cause::Policy.refused());
    }
    if !atom.guards.is_empty() || !atom.evidence.is_empty() {
        return Ok(None);
    }
    if let Some((kind, source)) = atom.caveat() {
        return Ok(Atom::caveat(kind, source));
    }
    let atom = match (atom.kind, atom.parameters.as_slice()) {
        (
            kind @ (atom_kind::USER | atom_kind::SERVICE | atom_kind::DISPLAYABLE_TO_USER),
            [AtomParameter::Principal { value }],
        ) => {
            let name = std::str::from_utf8(value.index_key()).map_err(|_| Refusal::Unavailable)?;
            match kind {
                atom_kind::USER => Atom::User(name.into()),
                atom_kind::SERVICE => Atom::Service(name.into()),
                _ => Atom::DisplayableToUser(name.into()),
            }
        }
        (atom_kind::EXPIRES, [AtomParameter::Time { ticks }]) => {
            Atom::Expires((*ticks).try_into().map_err(|_| Refusal::Unavailable)?)
        }
        (atom_kind::TTL, [AtomParameter::Int { value }]) => {
            Atom::Ttl((*value).try_into().map_err(|_| Refusal::Unavailable)?)
        }
        _ => return Ok(None),
    };
    Ok(Some(atom))
}

/// Stands for the reader of a role that nobody has. It is no DID, so no session
/// has it as its person. A clause always keeps an alternative this way, because
/// CFC §8.8 has no meaning for one without, and a place that dropped it would
/// make the value public.
const NOBODY: &str = "nobody";

/// Instantiates role atoms from the authenticated inputs of a single instance.
/// Nobody meets a clause whose roles have no people. A role that is not among
/// `roles` refuses the policy.
pub fn resolve_readers(
    policy: &ir::Confidentiality,
    principal: &str,
    roles: &ir::PlanTable<ir::InputId, Vec<String>>,
) -> Result<Vec<Vec<Atom>>, Refusal> {
    readers(policy, principal, roles, None)
}

/// Binds a module policy to its verified declaring space. A role input
/// naming a literal list of users keeps its distinct plan semantics.
pub fn space_readers(
    plan: &ir::ExecutablePlan,
    policy: &ir::Confidentiality,
    principal: &str,
    space: [u8; 32],
    roles: &ir::PlanTable<ir::InputId, Vec<String>>,
) -> Result<Vec<Vec<Atom>>, Refusal> {
    readers(policy, principal, roles, Some((plan, space)))
}

fn readers(
    policy: &ir::Confidentiality,
    principal: &str,
    roles: &ir::PlanTable<ir::InputId, Vec<String>>,
    source: Option<(&ir::ExecutablePlan, [u8; 32])>,
) -> Result<Vec<Vec<Atom>>, Refusal> {
    let mut result = Vec::new();
    for clause in &policy.clauses {
        let mut alternatives = Vec::new();
        for atom in &clause.alternatives {
            if !atom.guards.is_empty() || !atom.evidence.is_empty() {
                return Err(Refusal::Unavailable);
            }
            match (atom.kind, atom.parameters.as_slice()) {
                (atom_kind::MODULE_POLICY, _) => {
                    let (plan, space) = source.ok_or(Refusal::Unavailable)?;
                    alternatives.push(exchange::reference(plan, atom, Some(space))?);
                }
                (atom_kind::USER, [AtomParameter::Input { input }]) => {
                    let readers = roles.get(input).ok_or(Refusal::Unavailable)?;
                    if readers.iter().any(String::is_empty) {
                        return Err(Refusal::Unavailable);
                    }
                    alternatives.extend(readers.iter().cloned().map(Atom::User));
                }
                (
                    atom_kind::USER,
                    [
                        AtomParameter::Context {
                            value: ir::ContextValue::Principal,
                        },
                    ],
                ) if !principal.is_empty() => alternatives.push(Atom::User(principal.to_owned())),
                _ => alternatives.push(lower_atom(atom.clone())?.ok_or(Refusal::Unavailable)?),
            }
        }
        if alternatives.is_empty() {
            if clause.alternatives.is_empty() {
                return Err(Refusal::Unavailable);
            }
            alternatives.push(Atom::User(NOBODY.into()));
        }
        result.push(alternatives);
    }
    Ok(result)
}

/// Checks each declared role against its own policy and authenticated evidence.
pub(crate) fn check_roles(
    plan: &ir::ExecutablePlan,
    relation: ir::RelationId,
    resolved: Option<&ir::PlanTable<ir::PolicyId, TimedLabel>>,
    authority: Option<&TimedLabel>,
    clearance: &Clearance,
    labels: &mut LabelDictionary,
) -> Result<(), Refusal> {
    let policies = &plan.relations[&relation].policies;
    let mut require = |label: &TimedLabel| Refusal::checked(labels.check_read(clearance, label)?);
    if let Some(label) = authority {
        require(label)?;
    }
    for id in [
        policies.authorship,
        policies.represented_principal,
        policies.authorized_writers,
    ]
    .into_iter()
    .flatten()
    {
        require(
            resolved
                .and_then(|map| map.get(&id))
                .ok_or(Refusal::fault("role policy"))?,
        )?;
    }
    Ok(())
}

/// A page and a part use the same destination for a declared field. The
/// caller supplies its resolved floor, including the existence of the owner.
pub fn field_destination(
    world: &World,
    policies: &ir::RelationPolicies,
    field: &ir::FieldDef,
    declared: TimedLabel,
) -> Result<crate::runtime::WritePolicy, Refusal> {
    let ceiling = match field.write_ceiling.or(policies.write_ceiling) {
        Some(id) => world
            .policies
            .get(&id)
            .cloned()
            .ok_or_else(|| Refusal::fault("declared policy"))?,
        None => declared,
    };
    let integrity = match field.ty.requires_integrity {
        Some(id) => Some(
            world
                .integrity
                .get(&id)
                .cloned()
                .ok_or(Refusal::Unavailable)?,
        ),
        None => field
            .write_policy(policies)
            .and_then(|id| world.integrity.get(&id).cloned()),
    };
    Ok(crate::runtime::WritePolicy { ceiling, integrity })
}

/// Makes the module policies of a plan the ones that later label checks use.
pub(crate) fn install_exchange(
    plan: &ir::ExecutablePlan,
    policy: &crate::client::BrowserPolicy,
    labels: &mut LabelDictionary,
) -> Result<(), Refusal> {
    labels.install_exchange(exchange::records(plan, policy.policy_space)?);
    Ok(())
}

/// Resolves static declarations locally and dynamic declarations from the
/// authenticated bindings at this position. Missing evidence fails closed.
/// Start with a fresh world or refresh the same declarations and bindings
/// after only the clock or consumed evidence position advanced.
pub fn resolve(
    plan: &ir::ExecutablePlan,
    policy: &crate::client::BrowserPolicy,
    classes: &ir::PlanTable<u32, TimedLabel>,
    labels: &mut LabelDictionary,
    world: &mut World,
) -> Result<(), Refusal> {
    use crate::runtime::{Destination, WritePolicy};
    install_exchange(plan, policy, labels)?;
    for (&id, def) in &plan.policies {
        // A dynamic binding supplies its own clause. Independent module
        // clauses still need to be present in the resolved conjunction.
        let mut clauses = Vec::with_capacity(def.confidentiality.clauses.len());
        'clause: for clause in &def.confidentiality.clauses {
            let mut alternatives = Vec::with_capacity(clause.alternatives.len());
            for atom in &clause.alternatives {
                if atom.kind == atom_kind::MODULE_POLICY {
                    alternatives.push(exchange::reference(plan, atom, policy.policy_space)?);
                } else if let Some(atom) = lower_atom(atom.clone())? {
                    alternatives.push(atom);
                } else if policy.bindings.contains_key(&id)
                    && !clause
                        .alternatives
                        .iter()
                        .any(|a| a.kind == atom_kind::MODULE_POLICY)
                {
                    continue 'clause;
                } else {
                    return Err(Cause::Policy.refused());
                }
            }
            clauses.push(alternatives);
        }
        let mut label = labels.intern(commonfabric_core_kernel::Label {
            confidentiality: clauses,
            integrity: vec![],
        })?;
        if let Some(class) = policy.bindings.get(&id) {
            if *class != 0 {
                label = join(
                    labels,
                    &label,
                    classes
                        .get(class)
                        .ok_or_else(|| Refusal::fault("policy binding"))?,
                )?;
            }
        } else if def.authorship.is_some()
            || def.represented_principal.is_some()
            || def.authorized_writers.is_some()
        {
            return Err(Cause::Policy.refused());
        }
        if let Some(floor) = policy.floors.get(&id).filter(|v| !v.is_empty()) {
            let clearance = Clearance::new(
                &make_principal(policy.time, &policy.access.facts),
                floor,
                policy.position,
                None,
            );
            #[cfg(not(target_arch = "wasm32"))]
            world.integrity.refresh_floor(id, clearance);
            #[cfg(target_arch = "wasm32")]
            world.integrity.insert(id, clearance);
        } else if def.integrity != ir::IntegrityExpr::None {
            return Err(Cause::Policy.refused());
        }
        if cfg!(target_arch = "wasm32") || world.policies.get(&id) != Some(&label) {
            world.policies.insert(id, label);
        }
    }
    let public = labels.public();
    let get = |id: Option<ir::PolicyId>| match id {
        None => Ok(public.clone()),
        Some(id) => world
            .policies
            .get(&id)
            .cloned()
            .ok_or_else(|| Refusal::fault("declared policy")),
    };
    let write = |id: Option<ir::PolicyId>| -> Result<_, Refusal> {
        Ok(WritePolicy {
            ceiling: get(id)?,
            integrity: id.and_then(|id| world.integrity.get(&id).cloned()),
        })
    };
    // Field destinations precede all memberships in key order.
    let mut memberships = Vec::new();
    for (&relation, def) in &plan.relations {
        let p = &def.policies;
        let floor = get(p.declared_floor)?;
        let existence = get(p.existence)?;
        let mut membership = write(p.write_ceiling)?;
        // PLAN-87 binds the default membership ceiling to the collection floor.
        if p.write_ceiling.is_none() && p.existence.is_some() && p.existence == p.declared_floor {
            membership.ceiling = existence.clone();
        }
        if cfg!(target_arch = "wasm32") || world.existence.get(&relation) != Some(&existence) {
            world.existence.insert(relation, existence);
        }
        memberships.push((Destination::Membership(relation), membership));
        for (&field, definition) in &def.fields {
            let declared = join(labels, &floor, &get(definition.floor)?)?;
            if cfg!(target_arch = "wasm32")
                || world.field_labels.get(&(relation, field)) != Some(&declared)
            {
                world
                    .field_labels
                    .insert((relation, field), declared.clone());
            }
            let destination = field_destination(world, p, definition, declared)?;
            world
                .destinations
                .insert(Destination::Field(relation, field), destination);
        }
    }
    world.destinations.extend(memberships);
    // A dynamic call cannot assume a private channel to its eventual provider.
    // The provider checks its own caller requirements on the labeled argument.
    for handler in plan.handlers.values() {
        for target in &handler.effects.sends {
            if let ir::EventTarget::Space { .. } = target {
                world.destinations.insert(Destination::Space, write(None)?);
            }
            if let ir::EventTarget::Member { interface, verb } = *target {
                world
                    .destinations
                    .insert(Destination::Member(interface, verb), write(None)?);
            }
        }
    }
    Ok(())
}

#[cfg(not(target_arch = "wasm32"))]
mod review;
#[cfg(not(target_arch = "wasm32"))]
pub use review::{
    GivenCommand, ReviewTarget, TemplateTarget, disclosure_text, hex as review_hex, review_number,
};

mod diagnostics;
pub(crate) use diagnostics::withhold_property;
pub use diagnostics::{Cause, ComponentProperty, SinkKind, diagnose, withheld_properties};

mod exchange;
#[cfg(not(target_arch = "wasm32"))]
pub use exchange::{reader_fact, records as exchange_records, with_release_reader};

mod parts;
pub use parts::{PartPolicies, integrity_floor, meets_requirements, unwrap_singleton};

mod sinks;
pub use sinks::sink_allowed;
pub(crate) use sinks::sink_at;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dynamic_reader_resolution_refuses_unknown_policy_references() {
        let mut reader = ir::PolicyAtom {
            kind: atom_kind::USER,
            parameters: vec![AtomParameter::Context {
                value: ContextValue::Principal,
            }],
            guards: Default::default(),
            evidence: Default::default(),
        };
        assert_eq!(lower_atom(reader.clone()), Ok(None));
        let resolve = |atom| {
            resolve_readers(
                &ir::Confidentiality {
                    clauses: [ir::PolicyClause {
                        alternatives: [atom].into(),
                    }]
                    .into(),
                },
                "alice",
                &Default::default(),
            )
        };
        assert_eq!(
            resolve(reader.clone()).unwrap(),
            [vec![Atom::User("alice".into())]]
        );
        reader
            .parameters
            .push(AtomParameter::Digest { bytes: [7; 32] });
        assert_eq!(lower_atom(reader.clone()), Err(Refusal::Unavailable));
        reader.kind = u32::MAX;
        reader.parameters.remove(0);
        assert_eq!(lower_atom(reader.clone()), Err(Refusal::Unavailable));
        assert_eq!(resolve(reader), Err(Refusal::Unavailable));
    }

    /// A role that nobody has closes its clause, and leaves the other
    /// alternatives and clauses as they are.
    #[test]
    fn a_role_without_people_opens_a_value_to_nobody() {
        let role = |input| ir::PolicyAtom {
            kind: atom_kind::USER,
            parameters: vec![AtomParameter::Input {
                input: ir::InputId(input),
            }],
            guards: Default::default(),
            evidence: Default::default(),
        };
        let people = |names: &[&str]| names.iter().map(|&n| n.to_owned()).collect();
        let roles = [
            (1, people(&[])),
            (2, people(&["alice"])),
            (3, people(&[""])),
        ]
        .map(|(input, names)| (ir::InputId(input), names))
        .into();
        let resolve = |clauses: &[&[u32]]| {
            let clauses = clauses.iter().map(|inputs| ir::PolicyClause {
                alternatives: inputs.iter().map(|&input| role(input)).collect(),
            });
            let policy = ir::Confidentiality {
                clauses: clauses.collect(),
            };
            resolve_readers(&policy, "alice", &roles)
        };
        let nobody = vec![Atom::User(NOBODY.into())];
        let alice = vec![Atom::User("alice".into())];
        assert_eq!(resolve(&[&[1]]), Ok(vec![nobody.clone()]));
        assert_eq!(resolve(&[&[1, 2]]), Ok(vec![alice.clone()]));
        let mut both = resolve(&[&[1], &[2]]).unwrap();
        both.sort();
        assert_eq!(both, [alice, nobody.clone()]);
        // No list, a person without a name, and no alternative at all.
        for clause in [&[4][..], &[3], &[]] {
            assert_eq!(resolve(&[clause]), Err(Refusal::Unavailable), "{clause:?}");
        }
        // A session, a grant and a delegation name a person by a DID.
        assert!(commonfabric_core_identity::parse_mldsa65_did(NOBODY).is_err());
        // The kernel admits no session, not even one that reads for alice.
        let label = commonfabric_core_kernel::Label {
            confidentiality: vec![nobody],
            ..Default::default()
        };
        let mut labels = LabelDictionary::new();
        let label = labels.intern(label).unwrap();
        let facts = [
            Atom::User("alice".into()),
            Atom::Service("alice".into()),
            Atom::DisplayableToUser("alice".into()),
        ];
        let viewer = Clearance::new(
            &commonfabric_core_kernel::make_principal(0, &facts),
            &[],
            Default::default(),
            None,
        );
        assert!(!labels.can_access_id(&viewer, &label).unwrap());
    }

    /// Bob may not read one part of a value. This depends on the labels of what holds
    /// that part, and not on those of the parts beside it, in whatever order they are.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_refused_part_counts_with_what_holds_it() {
        let mut labels = LabelDictionary::new();
        let mut readers = |names: &[&str]| {
            let clause = names.iter().map(|&name| Atom::User(name.into())).collect();
            labels.intern(commonfabric_core_kernel::Label {
                confidentiality: vec![clause],
                ..Default::default()
            })
        };
        let bob = readers(&["Bob"]).unwrap();
        let alice = readers(&["Alice"]).unwrap();
        let both = readers(&["Alice", "Bob"]).unwrap();
        let facts = [Atom::User("Bob".into())];
        let clearance = Clearance::new(
            &make_principal(0, &facts),
            &[],
            MemoPosition::default(),
            None,
        );
        let text = |label: &TimedLabel| Datum::new(Value::Text("text".into()), label.clone());
        for fields in [[&bob, &alice], [&alice, &bob]] {
            let record = Value::Record(crate::table((0..).zip(fields.map(text)).collect()));
            // A second refusal under Bob's label does not decide the answer.
            let sibling = Datum::new(Value::Array(vec![text(&alice)]), bob.clone());
            let list = Value::Array(vec![Datum::new(record, both.clone()), sibling]);
            let value = Datum::new(list, labels.public());
            let (admitted, trace) = labels.traced(|labels| admits(&value, &clearance, labels));
            assert_eq!(admitted, Ok(false));
            assert_eq!(labels.met(&trace, &clearance).unwrap(), both);
        }
    }
}
