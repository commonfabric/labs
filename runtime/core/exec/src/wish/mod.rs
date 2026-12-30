//! Reads through an authenticated root snapshot without creating a binding.

use crate::{
    Datum, Refusal, Value, VerifiedPlan, World, cfc,
    eval::{EvalCounters, Evaluator, QueryOutput, types},
};
pub use commonfabric_core_ir::identity::home_space;
use commonfabric_core_ir::{
    identity::{Id, SpaceIdentity},
    plan::*,
};
use commonfabric_core_kernel::{LabelDictionary, TimedLabel};
use commonfabric_core_store::schema::outcome::{Detail, Disposition, Reason};
use commonfabric_core_verify::MemberResult;
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
    sync::Arc,
};

/// An immutable source image with the same label dictionary as the read.
pub trait Root {
    fn plan(&self) -> VerifiedPlan<'_>;
    fn identity(&self) -> &SpaceIdentity;
    /// Checks the supplier decision at this snapshot, independently of
    /// the plan's cached structural match.
    fn refused(&self, _name: &Text) -> bool {
        false
    }

    fn materialize(&self, time: u64, labels: &mut LabelDictionary) -> Result<World, Refusal>;

    /// The handle by which the space `reader` names the instance that this root
    /// names `id` (DATA-95).
    fn handle(&self, _reader: [u8; 32], id: Id) -> Id {
        id
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unavailable {
    Space,
    Root,
    Export,
    Shape,
    Refused,
    /// The reader may not read the offer.
    Withheld,
    Integrity,
    /// This space, which has the root, cannot be opened now.
    Closed([u8; 32]),
}

#[derive(Clone)]
struct Match {
    view: ViewId,
    field: Option<FieldId>,
    optional: bool,
    /// How to make the list that the reader's type names from the offer.
    list: Option<Rc<MemberResult>>,
}

type Matches = BTreeMap<(PlanHash, PlanHash, InputId), Result<Match, Unavailable>>;

/// What a space offers to the wishes of a reader.
#[derive(Clone)]
enum Offers {
    Nothing,
    /// The session does not cover this space.
    OutsideScope,
    /// The reader may not read the space.
    Unread,
    /// This space, which has the root, cannot be opened now, so nobody knows.
    Closed([u8; 32]),
    From(Arc<dyn Root>),
}

/// A wish of `plan` that asks for another type than `provider` offers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Misfit {
    pub plan: PlanHash,
    pub input: InputId,
    pub provider: PlanHash,
    /// A field of the wished type whose required integrity nothing checks.
    pub unchecked: Option<u32>,
}

/// Sources are attached by the authenticated host. No source identifier comes
/// from a plan parameter. Only the shape comparison survives a snapshot change.
#[derive(Clone, Default)]
pub struct Sources {
    local: Option<[u8; 32]>,
    roots: BTreeMap<[u8; 32], Offers>,
    absent: BTreeSet<(PlanHash, InputId)>,
    withheld: BTreeMap<(PlanHash, InputId), TimedLabel>,
    matches: Rc<RefCell<Matches>>,
    /// Hears of a wish that asks for another type than the one on offer.
    pub misfit: Option<Rc<dyn Fn(Misfit)>>,
}

impl Sources {
    pub fn reset(&mut self, local: [u8; 32]) {
        self.local = Some(local);
        self.roots.clear();
        self.absent.clear();
        self.withheld.clear();
    }

    /// Records that the root which answers this wish of a plan has no such
    /// export. A host uses it when it checks the root without attaching it.
    pub fn no_export(&mut self, plan: PlanHash, input: InputId) {
        self.absent.insert((plan, input));
    }

    /// Whether a host has recorded that nothing answers this wish of a plan.
    pub fn lacks_export(&self, plan: PlanHash, input: InputId) -> bool {
        self.absent.contains(&(plan, input))
    }

    /// Records that the host binds this wish of a plan without a value,
    /// because the reader may not read the offer. `label` is as
    /// [`Evaluator::withheld_wish`] gives it.
    pub fn withhold(&mut self, plan: PlanHash, input: InputId, label: TimedLabel) {
        self.withheld.insert((plan, input), label);
    }

    /// A wish for this space cannot tell whether a root exists.
    pub fn outside_scope(&mut self, space: [u8; 32]) {
        self.roots.insert(space, Offers::OutsideScope);
    }

    pub fn no_root(&mut self, space: [u8; 32]) {
        self.roots.insert(space, Offers::Nothing);
    }

    /// Leaves open what `space` offers, because the reader may not read it.
    pub fn unread(&mut self, space: [u8; 32]) {
        self.roots.insert(space, Offers::Unread);
    }

    /// Records that nobody knows what the root of `space` offers, because
    /// `holder`, which has the root, cannot be opened now. A wish from it is not
    /// absent. It waits.
    pub fn close(&mut self, space: [u8; 32], holder: [u8; 32]) {
        self.roots.insert(space, Offers::Closed(holder));
    }

    /// The space whose root answers `wish` in `session`.
    fn space(&self, wish: &WishSpec, session: &cfc::Session) -> Option<[u8; 32]> {
        match wish.source {
            WishSource::Space => self.local,
            WishSource::Home => Some(session.home_space()),
        }
    }

    /// The space that `wish` waits for, if that cannot be opened now.
    pub fn waits(&self, wish: &WishSpec, session: &cfc::Session) -> Option<[u8; 32]> {
        match self.roots.get(&self.space(wish, session)?)? {
            Offers::Closed(holder) => Some(*holder),
            _ => None,
        }
    }

    pub fn designate(&mut self, space: [u8; 32], root: Arc<dyn Root>) {
        self.roots.insert(space, Offers::From(root));
    }
}

fn resolve(
    reader: &VerifiedPlan<'_>,
    def: &InputDef,
    spec: &WishSpec,
    provider: &VerifiedPlan<'_>,
) -> Result<Match, Unavailable> {
    let mut matches = provider
        .interface
        .outputs
        .iter()
        .filter(|(_, o)| o.name.current == spec.name);
    let (&view, output) = matches.next().ok_or(Unavailable::Export)?;
    if matches.next().is_some() {
        return Err(Unavailable::Shape);
    }
    // A limit, and no rule: a reader may require integrity of a field
    // (LABEL-92), but no later step checks it for a wish. The compiler refuses
    // such a wish. A server also runs plans of other compilers.
    if unchecked_field(reader, def.ty).is_some() {
        return Err(Unavailable::Shape);
    }
    if let Some(list) = list(reader, def.ty, &output.name, provider) {
        return Ok(Match {
            view,
            field: None,
            optional: matches!(reader.types[def.ty.0 as usize], TypeDef::Optional { .. }),
            list: Some(list.into()),
        });
    }
    let (ty, optional) = match reader.types[def.ty.0 as usize] {
        TypeDef::Optional { value } => (value, true),
        TypeDef::Array { element } => (element, false),
        TypeDef::Reference {
            kind: RefKind::Collection { row_type } | RefKind::Output { row_type },
        } => (row_type, false),
        _ => (def.ty, false),
    };
    let field = if reader.accepts_export(ty, provider, output.row_type) {
        None
    } else {
        let mut fields = output.fields.values();
        let field = fields.next().ok_or(Unavailable::Shape)?;
        if fields.next().is_some()
            || (!optional && field.ty.optional)
            || !(reader.accepts_export(ty, provider, field.ty.ty)
                || reader.accepts_export(def.ty, provider, field.ty.ty))
        {
            return Err(Unavailable::Shape);
        }
        Some(field.field)
    };
    Ok(Match {
        view,
        field,
        optional,
        list: None,
    })
}

/// A field, at any depth of the type of a wish, that requires integrity.
fn unchecked_field(plan: &ExecutablePlan, ty: TypeId) -> Option<u32> {
    let mut seen = BTreeSet::new();
    let mut open = vec![ty];
    while let Some(ty) = open.pop() {
        if !seen.insert(ty) {
            continue;
        }
        let fields: Vec<_> = match &plan.types[ty.0 as usize] {
            TypeDef::Record { fields } => fields.iter().map(|(&id, field)| (id, field)).collect(),
            TypeDef::Row { fields } => fields.iter().map(|(id, field)| (id.0, field)).collect(),
            TypeDef::Array { element } | TypeDef::Set { element } => {
                open.push(*element);
                continue;
            }
            TypeDef::Optional { value } | TypeDef::Available { value } => {
                open.push(*value);
                continue;
            }
            TypeDef::Map { key, value } => {
                open.extend([*key, *value]);
                continue;
            }
            TypeDef::Union { cases } => {
                open.extend(cases.values());
                continue;
            }
            _ => continue,
        };
        for (id, field) in fields {
            if field.requires_integrity.is_some() {
                return Some(id);
            }
            open.push(field.ty);
        }
    }
    None
}

/// Matches a list by the names of the fields that its records have in the two
/// plans (DATA-34). The offer can be one value, or a view with a row for each
/// item.
fn list(
    reader: &VerifiedPlan<'_>,
    ty: TypeId,
    name: &ExportName,
    provider: &VerifiedPlan<'_>,
) -> Option<MemberResult> {
    if !reader.is_list(ty) {
        return None;
    }
    let result = |ty| reader.member_result(name, ty, provider);
    result(ty).or_else(|| match reader.types[ty.0 as usize] {
        TypeDef::Optional { value } => result(value),
        _ => None,
    })
}

/// The most work that one read of an offer may take.
const WORK: u64 = 1_048_576;

fn name(wish: &WishSpec) -> String {
    String::from_utf8_lossy(wish.name.index_key()).into_owned()
}

impl Evaluator<'_> {
    /// The root and the output that the wish `id` matches. This reads no rows.
    fn matched(&self, id: InputId) -> Result<(&dyn Root, Match), Unavailable> {
        let sources = &self.world.wishes;
        let def = self.plan.inputs.get(&id).ok_or(Unavailable::Shape)?;
        let spec = def.wish.as_ref().ok_or(Unavailable::Shape)?;
        // LABEL-98: Use the reader's session and clearance through the entire
        // source query, including reads by a rule.
        let space = sources
            .space(spec, self.session)
            .ok_or(Unavailable::Space)?;
        let root = match sources.roots.get(&space) {
            Some(Offers::From(root)) => root,
            Some(Offers::Nothing) => return Err(Unavailable::Root),
            Some(Offers::Unread) => return Err(Unavailable::Withheld),
            Some(Offers::OutsideScope) => return Err(Unavailable::Refused),
            Some(Offers::Closed(holder)) => return Err(Unavailable::Closed(*holder)),
            None if sources.absent.contains(&(self.plan.hash(), id)) => {
                return Err(Unavailable::Export);
            }
            None => return Err(Unavailable::Space),
        };
        if root.refused(&spec.name) {
            return Err(Unavailable::Refused);
        }
        let provider = root.plan();
        let shape = sources
            .matches
            .borrow_mut()
            .entry((self.plan.hash(), provider.hash(), id))
            .or_insert_with(|| {
                let found = resolve(self.plan, def, spec, &provider);
                if matches!(found, Err(Unavailable::Shape))
                    && let Some(report) = &sources.misfit
                {
                    report(Misfit {
                        plan: self.plan.hash(),
                        input: id,
                        provider: provider.hash(),
                        unchecked: unchecked_field(self.plan, def.ty),
                    });
                }
                found
            })
            .clone();
        Ok((&**root, shape?))
    }

    /// Whether `id` is a wish that has no value because nothing matches it.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn unmatched(&self, id: InputId) -> bool {
        use Unavailable::{Export, Root, Space};
        !self.world.inputs.contains_key(&id)
            && matches!(self.matched(id), Err(Space | Root | Export))
    }

    /// Whether the pattern can go on where nothing answers the wish `id`.
    pub fn optional_wish(&self, id: InputId) -> bool {
        self.plan.inputs.get(&id).is_some_and(|input| {
            matches!(
                self.plan.types[input.ty.0 as usize],
                TypeDef::Optional { .. }
            )
        })
    }

    /// The refusal of an event whose handler reads the input `id`, if that is a
    /// wish without a value. The plan holds the name, so everyone who can send
    /// the event may read it (LABEL-50).
    pub fn wish_refusal(&self, id: InputId) -> Option<Disposition> {
        let wish = self.plan.inputs.get(&id)?.wish.as_ref()?;
        let sources = &self.world.wishes;
        if let Some(space) = sources.space(wish, self.session)
            && matches!(sources.roots.get(&space), Some(Offers::OutsideScope))
        {
            return Some(Disposition::Refused {
                reason: Reason::new(commonfabric_core_store::schema::outcome::ReasonClass::SCOPE),
            });
        }
        let message = format!("The wish \"{}\" is not available.", name(wish));
        Some(Disposition::Refused {
            reason: Reason::detailed(Detail::Handler(message.encode_utf16().collect())),
        })
    }

    fn offer(
        &self,
        id: InputId,
        labels: &mut LabelDictionary,
    ) -> Result<(Match, QueryOutput), Unavailable> {
        let (root, shape) = self.matched(id)?;
        let provider = root.plan();
        let time = self.session.event_time();
        let time: u64 = time.try_into().map_err(|_| Unavailable::Refused)?;
        // This prepares the labels of all that the root holds. The offer depends
        // only on those that its query reads.
        let world = labels
            .untraced(|labels| root.materialize(time, labels))
            .map_err(|_| Unavailable::Refused)?;
        let mut counters = EvalCounters::default();
        let output = Evaluator::new(
            &provider,
            &world,
            self.session,
            root.identity(),
            &PlanTable::new(),
            &PlanTable::new(),
        )
        .query(
            provider.views[&shape.view].query,
            &[],
            labels,
            WORK,
            &mut counters,
        );
        let mut output = output.map_err(|_| match counters.clearance_denied {
            true => Unavailable::Withheld,
            false => Unavailable::Refused,
        })?;
        // A browser reads what its server resolved and attaches no root.
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(reader) = self.world.wishes.local
            && provider.holds_instance(provider.interface.outputs[&shape.view].row_type, None)
        {
            for row in &mut output.rows {
                crate::instances::rename_handles(&mut row.record, &|id| root.handle(reader, id));
            }
        }
        let declared = match provider.interface.outputs[&shape.view].label {
            LabelExpr::Declared { policy } => world
                .policies
                .get(&policy)
                .cloned()
                .ok_or(Unavailable::Refused)?,
            _ => labels.public(),
        };
        if declared != labels.public() {
            output.existence = cfc::observe(labels, &output.existence, &declared)
                .map_err(|_| Unavailable::Refused)?;
        }
        Ok((shape, output))
    }

    /// The value of a wish. A handler, an effect and a rule go on without an
    /// optional wish whose offer is withheld, as they do where nothing is
    /// offered. A view can tell the two apart.
    pub fn wish(&self, id: InputId, labels: &mut LabelDictionary) -> Result<Datum, Unavailable> {
        if self.isolated || !self.optional_wish(id) {
            return self.resolved(id, labels);
        }
        let absent = |label| Datum::new(Value::Undefined, label);
        Ok(self.unless_withheld(id, labels)?.unwrap_or_else(absent))
    }

    /// The label of the absence of the wish `id`, if the host has bound it without a
    /// value and a handler or a rule goes on without it.
    pub(crate) fn goes_without(&self, id: InputId) -> Option<&TimedLabel> {
        let label = self.world.wishes.withheld.get(&(self.plan.hash(), id))?;
        (!self.isolated && self.optional_wish(id)).then_some(label)
    }

    /// The label of the absence of the wish `id`, if the reader may not read its offer.
    pub fn withheld_wish(&self, id: InputId, labels: &mut LabelDictionary) -> Option<TimedLabel> {
        self.unless_withheld(id, labels).ok()?.err()
    }

    /// Resolves a wish. If the offer is withheld, gives the label of its absence, which
    /// covers everything that decided this and that the reader may read (DATA-93).
    fn unless_withheld(
        &self,
        id: InputId,
        labels: &mut LabelDictionary,
    ) -> Result<Result<Datum, TimedLabel>, Unavailable> {
        match labels.traced(|labels| self.resolved(id, labels)) {
            (Err(Unavailable::Withheld), trace) => {
                let label = labels.met(&trace, self.session.clearance());
                label.map(Err).map_err(|_| Unavailable::Refused)
            }
            (result, _) => result.map(Ok),
        }
    }

    /// Resolves one scalar or record, preserving the source's observations.
    fn resolved(&self, id: InputId, labels: &mut LabelDictionary) -> Result<Datum, Unavailable> {
        if self.world.inputs.contains_key(&id) {
            return self.input(id, labels).map_err(|_| Unavailable::Refused);
        }
        let def = self.plan.inputs.get(&id).ok_or(Unavailable::Shape)?;
        let (shape, mut output) = match self.offer(id, labels) {
            Err(Unavailable::Export | Unavailable::Root) if self.optional_wish(id) => {
                return Ok(Datum::new(Value::Undefined, labels.public()));
            }
            result => result?,
        };
        let collection = matches!(
            self.plan.types[self.plan.inputs[&id].ty.0 as usize],
            TypeDef::Array { .. }
        );
        #[cfg(not(target_arch = "wasm32"))]
        let listed = shape.list.as_deref().map(|list| {
            crate::eval::member::result(list, &output, None, labels, &mut { WORK })
                .map(|(value, _)| value)
                .map_err(|_| Unavailable::Refused)
        });
        // Only a host resolves a wish.
        #[cfg(target_arch = "wasm32")]
        let listed = shape.list.as_ref().map(|_| Err(Unavailable::Refused));
        let mut value = match output.rows.len() {
            _ if let Some(list) = listed => list?,
            _ if collection && shape.field.is_none() => {
                let rows = output.rows.into_iter().map(|r| r.record).collect();
                Datum::new(Value::Array(rows), output.existence.clone())
            }
            0 if shape.optional => Datum::new(Value::Undefined, output.existence.clone()),
            1 => {
                let row = output.rows.pop().unwrap();
                if let Some(field) = shape.field {
                    let mut value = match row.field(field) {
                        Ok(v) => v.clone(),
                        Err(_) if shape.optional => {
                            Datum::new(Value::Undefined, row.record.label.clone())
                        }
                        _ => return Err(Unavailable::Shape),
                    };
                    if row.record.label != labels.public() {
                        value.label = cfc::observe(labels, &value.label, &row.record.label)
                            .map_err(|_| Unavailable::Refused)?;
                    }
                    value
                } else {
                    row.record
                }
            }
            _ => {
                labels.note(&output.existence);
                return Err(Unavailable::Shape);
            }
        };
        // LABEL-98: The root supplies the evidence. The reader cannot release
        // confidentiality or assert integrity here.
        if output.existence != labels.public() {
            value.label = cfc::observe(labels, &value.label, &output.existence)
                .map_err(|_| Unavailable::Refused)?;
        }
        if !cfc::admits(&value, self.session.clearance(), labels)
            .map_err(|_| Unavailable::Refused)?
        {
            return Err(Unavailable::Withheld);
        }
        if !matches!(*value.value, Value::Undefined) {
            let payload = match &*value.value {
                Value::Some(inner) => inner,
                _ => &value,
            };
            let array = match &*payload.value {
                Value::Array(rows) => Some(rows.as_slice()),
                _ => None,
            };
            self.wish_integrity(
                def.requires_integrity,
                std::iter::once(&payload.label)
                    .chain(array.map(|_| &output.existence))
                    .chain(array.into_iter().flatten().map(|r| &r.label)),
                labels,
            )?;
        }
        if shape.optional && !matches!(*value.value, Value::Some(_) | Value::Undefined) {
            value = Datum::new(Value::Some(value.clone()), value.label);
        }
        types::check(self.plan, def.ty, &value).map_err(|_| {
            labels.note(&value.label);
            Unavailable::Shape
        })?;
        Ok(value)
    }

    /// The value of a wish as an expression reads it. A wish without a value
    /// reads as a reason, which only a guard can read (LANG-92). An `optional`
    /// one whose offer is below its floor reads as absent. Both have the label of
    /// everything that decided them and that the reader may read (DATA-93).
    pub fn looked_up(
        &self,
        id: InputId,
        optional: bool,
        labels: &mut LabelDictionary,
    ) -> Result<Datum, Refusal> {
        let (wish, trace) = labels.traced(|labels| self.wish(id, labels));
        let value = match wish {
            Ok(value) => return Ok(value),
            Err(Unavailable::Integrity) if optional => Value::Undefined,
            Err(error) if self.waits_for(error) => Value::Reason(UnavailableReason::Syncing),
            // Only a mismatch between the two plans is an error (VIEW-79). It
            // depends on no stored value, so every other cause reads as
            // refused (VIEW-83).
            Err(_) => Value::Reason(match self.matched(id) {
                Err(Unavailable::Shape) => UnavailableReason::Error,
                _ => UnavailableReason::Refused,
            }),
        };
        let label = labels.met(&trace, self.session.clearance());
        Ok(Datum::new(value, label.map_err(|_| Refusal::Refused)?))
    }

    /// Whether a read failed only because a space cannot be opened now. The host
    /// then runs an event that made the read later.
    pub(crate) fn waits_for(&self, error: Unavailable) -> bool {
        let Unavailable::Closed(holder) = error else {
            return false;
        };
        self.world.withheld.record(Some(holder));
        true
    }

    fn wish_integrity<'a>(
        &self,
        policy: Option<PolicyId>,
        mut observations: impl Iterator<Item = &'a commonfabric_core_kernel::TimedLabel>,
        labels: &mut LabelDictionary,
    ) -> Result<(), Unavailable> {
        let Some(policy) = policy else {
            return Ok(());
        };
        // Without the policy, no label satisfies it.
        let floor = self.world.integrity.get(&policy);
        if observations.all(|label| {
            labels.note(label);
            floor.is_some_and(|floor| labels.satisfies_integrity_id(floor, label).unwrap_or(false))
        }) {
            Ok(())
        } else {
            Err(Unavailable::Integrity)
        }
    }

    /// The items of a wished list as rows. An item of a view keeps the identity
    /// that its row has there.
    fn wished_items(
        &self,
        id: InputId,
        labels: &mut LabelDictionary,
    ) -> Result<QueryOutput, Refusal> {
        let value = self.resolved(id, labels).map_err(|error| {
            self.waits_for(error);
            Refusal::Refused
        })?;
        let wish = self.plan.inputs[&id].wish.as_ref();
        let space = wish.and_then(|wish| self.world.wishes.space(wish, self.session));
        let space = Id::from_bytes(space.ok_or(Refusal::Refused)?);
        // Whether there is a list decides whether there can be rows.
        let list = match &*value.value {
            Value::Undefined => Datum::new(Value::Array(vec![]), value.label.clone()),
            Value::Some(list) => {
                let label = cfc::observe(labels, &list.label, &value.label)?;
                let mut list = list.clone();
                list.label = label;
                list
            }
            _ => value,
        };
        QueryOutput::array_rows(self.identity, space, id, &list, true).ok_or(Refusal::InvalidInput)
    }

    pub(crate) fn wish_rows(
        &self,
        id: InputId,
        labels: &mut LabelDictionary,
    ) -> Result<QueryOutput, Refusal> {
        // An installed plan can take the rows of an offer as they are.
        let rows = |shape: Match| shape.list.is_none() && shape.field.is_none();
        let offered = self.matched(id).is_ok_and(|(_, shape)| rows(shape));
        if !offered || self.world.inputs.contains_key(&id) {
            return self.wished_items(id, labels);
        }
        let (_, output) = self.offer(id, labels).map_err(|_| Refusal::Refused)?;
        let existence = Datum::new(Value::Undefined, output.existence.clone());
        if !cfc::readable(&existence, self.session.clearance(), labels).unwrap_or(false) {
            return Err(Refusal::Refused);
        }
        self.wish_integrity(
            self.plan.inputs[&id].requires_integrity,
            std::iter::once(&output.existence).chain(output.rows.iter().map(|r| &r.record.label)),
            labels,
        )
        .map_err(|_| Refusal::Refused)?;
        for row in &output.rows {
            if !cfc::readable(&row.record, self.session.clearance(), labels).unwrap_or(false) {
                return Err(Refusal::Refused);
            }
        }
        Ok(output)
    }
}
