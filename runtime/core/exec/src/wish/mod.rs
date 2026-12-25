//! Reads through an authenticated root snapshot without creating a binding.

use crate::{
    Datum, Refusal, Value, VerifiedPlan, World, cfc,
    eval::{Evaluator, QueryOutput, types},
};
pub use commonfabric_core_ir::identity::home_space;
use commonfabric_core_ir::{
    identity::{Id, SpaceIdentity},
    plan::*,
};
use commonfabric_core_kernel::{LabelDictionary, TimedLabel};
use commonfabric_core_store::schema::outcome::{Detail, Disposition, Reason};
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

/// An output that a root passes on from another instance. The host reads it as
/// a member of that root, with the session and the label dictionary of the
/// reader that wishes for it.
pub trait Passed {
    /// The plan that declares the output.
    fn plan(&self) -> VerifiedPlan<'_>;
    fn output(&self) -> &QueryOutput;
}

/// What the host found of an output that a root passes on.
#[derive(Clone)]
pub struct Supplied {
    pub output: Result<Rc<dyn Passed>, Unavailable>,
    /// The label of what decided whether there is a value. A lookup without a
    /// value has it, in the dictionary of the reader (VIEW-83).
    pub label: TimedLabel,
}

impl Supplied {
    pub fn without(reason: Unavailable, label: TimedLabel) -> Self {
        Self {
            output: Err(reason),
            label,
        }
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
    /// The value cannot be computed, or its path is a cycle or goes too far
    /// (XSPACE-59).
    Error,
    /// The value is still arriving from another space.
    Syncing,
    /// An event asks for a value of this space, which the server cannot read
    /// while it admits the event.
    Away([u8; 32]),
}

#[derive(Clone, Copy)]
struct Match {
    view: ViewId,
    field: Option<FieldId>,
    optional: bool,
}

type Matches = BTreeMap<(PlanHash, PlanHash, InputId), Result<Match, Unavailable>>;

/// What a space offers to the wishes of a reader.
#[derive(Clone)]
enum Offers {
    Nothing,
    /// The reader may not read the space.
    Unread,
    From(Arc<dyn Root>),
}

/// What serves a wish.
enum Supplier<'a> {
    Root(&'a dyn Root),
    /// The output, and the root that passes it on if the host attached it.
    Passed(&'a dyn Passed, Option<&'a dyn Root>),
}

impl<'a> Supplier<'a> {
    fn plan(&self) -> VerifiedPlan<'a> {
        match *self {
            Self::Root(root) => root.plan(),
            Self::Passed(passed, _) => passed.plan(),
        }
    }
}

/// A wish of `plan` that asks for another type than `provider` offers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Misfit {
    pub plan: PlanHash,
    pub input: InputId,
    pub provider: PlanHash,
}

/// Sources are attached by the authenticated host. No source identifier comes
/// from a plan parameter. Only the shape comparison survives a snapshot change.
#[derive(Clone, Default)]
pub struct Sources {
    local: Option<[u8; 32]>,
    roots: BTreeMap<[u8; 32], Offers>,
    passed: BTreeMap<(WishSource, Text), Supplied>,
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
        self.passed.clear();
        self.absent.clear();
        self.withheld.clear();
    }

    /// Records that the root which answers this wish of a plan has no such
    /// export. A host uses it when it checks the root without attaching it.
    pub fn no_export(&mut self, plan: PlanHash, input: InputId) {
        self.absent.insert((plan, input));
    }

    /// Records that the host binds this wish of a plan without a value,
    /// because the reader may not read the offer. `label` is that of the reason.
    pub fn withhold(&mut self, plan: PlanHash, input: InputId, label: TimedLabel) {
        self.withheld.insert((plan, input), label);
    }

    /// Reads the wish `input` again after [`Self::withhold`].
    pub fn release(&mut self, plan: PlanHash, input: InputId) {
        self.withheld.remove(&(plan, input));
    }

    pub fn no_root(&mut self, space: [u8; 32]) {
        self.roots.insert(space, Offers::Nothing);
    }

    /// Leaves open what `space` offers, because the reader may not read it.
    pub fn unread(&mut self, space: [u8; 32]) {
        self.roots.insert(space, Offers::Unread);
    }

    pub fn designate(&mut self, space: [u8; 32], root: Arc<dyn Root>) {
        self.roots.insert(space, Offers::From(root));
    }

    /// Supplies the output `name` that the root of `source` passes on from
    /// another instance, or the reason why it has no value. Every wish for that
    /// name reads this and not the root's own rows.
    pub fn pass_on(&mut self, source: WishSource, name: Text, supplied: Supplied) {
        self.passed.insert((source, name), supplied);
    }

    /// Makes an event that reads `name` wait for `space`, if the value is still
    /// arriving. An event that reads a value which waits for no space is refused.
    pub fn await_arrival(&mut self, source: WishSource, name: &Text, space: [u8; 32]) {
        if let Some(supplied) = self.passed.get_mut(&(source, name.clone()))
            && matches!(supplied.output, Err(Unavailable::Syncing))
        {
            supplied.output = Err(Unavailable::Away(space));
        }
    }

    /// Whether the host supplied the output `name` of the root of `source`.
    pub fn passes_on(&self, source: WishSource, name: &Text) -> bool {
        self.passed.contains_key(&(source, name.clone()))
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
        .filter(|(_, o)| o.name.answers(&spec.name));
    let (&view, output) = matches.next().ok_or(Unavailable::Export)?;
    if matches.next().is_some() {
        return Err(Unavailable::Shape);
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
    })
}

fn name(wish: &WishSpec) -> String {
    String::from_utf8_lossy(wish.name.index_key()).into_owned()
}

impl Evaluator<'_> {
    /// What the host supplied for the wish `id`.
    fn passed(&self, id: InputId) -> Option<&Supplied> {
        // A browser reads what its server resolved, so nothing is supplied there.
        if cfg!(target_arch = "wasm32") {
            return None;
        }
        let spec = self.plan.inputs.get(&id)?.wish.as_ref()?;
        let passed = &self.world.wishes.passed;
        passed.get(&(spec.source, spec.name.clone()))
    }

    /// The label of the wish `id` where it has no value. It is public unless the
    /// path to the offer has a label.
    pub(crate) fn absence(&self, id: InputId, labels: &LabelDictionary) -> TimedLabel {
        let supplied = self.passed(id);
        supplied.map_or_else(|| labels.public(), |supplied| supplied.label.clone())
    }

    /// What serves the wish `id`, and the output that matches it. This reads no
    /// rows.
    fn matched(&self, id: InputId) -> Result<(Supplier<'_>, Match), Unavailable> {
        let sources = &self.world.wishes;
        let def = self.plan.inputs.get(&id).ok_or(Unavailable::Shape)?;
        let spec = def.wish.as_ref().ok_or(Unavailable::Shape)?;
        // LABEL-98: Use the reader's session and clearance through the entire
        // source query, including reads by a rule.
        let space = match spec.source {
            WishSource::Space => sources.local.ok_or(Unavailable::Space)?,
            WishSource::Home => self.session.home_space(),
        };
        let passed = self.passed(id);
        let root = match sources.roots.get(&space) {
            Some(Offers::From(root)) => Some(&**root),
            _ if passed.is_some() => None,
            Some(Offers::Nothing) => return Err(Unavailable::Root),
            Some(Offers::Unread) => return Err(Unavailable::Withheld),
            None if sources.absent.contains(&(self.plan.hash(), id)) => {
                return Err(Unavailable::Export);
            }
            None => return Err(Unavailable::Space),
        };
        if root.is_some_and(|root| root.refused(&spec.name)) {
            return Err(Unavailable::Refused);
        }
        let supplier = match (passed, root) {
            (Some(passed), root) => {
                Supplier::Passed(&**passed.output.as_ref().map_err(|&error| error)?, root)
            }
            (None, Some(root)) => Supplier::Root(root),
            (None, None) => return Err(Unavailable::Space),
        };
        let provider = supplier.plan();
        let shape = *sources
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
                    });
                }
                found
            });
        Ok((supplier, shape?))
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
        let ty = self.plan.inputs[&id].ty;
        matches!(self.plan.types[ty.0 as usize], TypeDef::Optional { .. })
    }

    /// The refusal of an event whose handler reads the input `id`, if that is a
    /// wish without a value. The plan holds the name, so everyone who can send
    /// the event may read it (LABEL-50).
    pub fn wish_refusal(&self, id: InputId) -> Option<Disposition> {
        let wish = self.plan.inputs.get(&id)?.wish.as_ref()?;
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
        let (supplier, shape) = self.matched(id).inspect_err(|error| {
            if let Unavailable::Away(space) = *error {
                self.world.withheld.record(Some(space));
            }
        })?;
        let provider = supplier.plan();
        let root = match supplier {
            Supplier::Root(root) => root,
            Supplier::Passed(passed, root) => {
                let mut output = passed.output().clone();
                if let Some(root) = root {
                    self.name_instances(root, &provider, shape.view, &mut output);
                }
                return Ok((shape, output));
            }
        };
        let world = root
            .materialize(
                self.session
                    .event_time()
                    .try_into()
                    .map_err(|_| Unavailable::Refused)?,
                labels,
            )
            .map_err(|_| Unavailable::Refused)?;
        let mut output = Evaluator::new(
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
            1_048_576,
            &mut Default::default(),
        )
        .map_err(|_| Unavailable::Refused)?;
        self.name_instances(root, &provider, shape.view, &mut output);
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

    /// Names the instances in the output `view` of `provider` as the reader's
    /// space names them.
    fn name_instances(
        &self,
        root: &dyn Root,
        provider: &VerifiedPlan<'_>,
        view: ViewId,
        output: &mut QueryOutput,
    ) {
        // A browser reads what its server resolved and attaches no root.
        if !cfg!(target_arch = "wasm32")
            && let Some(reader) = self.world.wishes.local
            && provider.holds_instance(provider.interface.outputs[&view].row_type, None)
        {
            for row in &mut output.rows {
                crate::instances::rename_handles(&mut row.record, &|id| root.handle(reader, id));
            }
        }
    }

    /// The value of a wish. A handler, an effect and a rule go on without an
    /// optional wish whose offer is withheld, as they do where nothing is
    /// offered. A view can tell the two apart.
    pub fn wish(&self, id: InputId, labels: &mut LabelDictionary) -> Result<Datum, Unavailable> {
        match self.resolved(id, labels) {
            Err(Unavailable::Withheld) if !self.isolated && self.optional_wish(id) => {
                Ok(Datum::new(Value::Undefined, self.absence(id, labels)))
            }
            result => result,
        }
    }

    /// The label of the wish `id`, if the host has bound it without a value and a
    /// handler or a rule goes on without it.
    pub(crate) fn goes_without(&self, id: InputId) -> Option<&TimedLabel> {
        if self.isolated {
            return None;
        }
        let bound = self.world.wishes.withheld.get(&(self.plan.hash(), id));
        bound.filter(|_| self.optional_wish(id))
    }

    /// Whether the reader may not read the offer for the wish `id`.
    pub fn withheld_wish(&self, id: InputId, labels: &mut LabelDictionary) -> bool {
        matches!(self.resolved(id, labels), Err(Unavailable::Withheld))
    }

    /// Resolves one scalar or record, preserving the source's observations.
    fn resolved(&self, id: InputId, labels: &mut LabelDictionary) -> Result<Datum, Unavailable> {
        if self.world.inputs.contains_key(&id) {
            return self.input(id, labels).map_err(|_| Unavailable::Refused);
        }
        let def = self.plan.inputs.get(&id).ok_or(Unavailable::Shape)?;
        let (shape, mut output) = match self.offer(id, labels) {
            Err(Unavailable::Export | Unavailable::Root) if self.optional_wish(id) => {
                return Ok(Datum::new(Value::Undefined, self.absence(id, labels)));
            }
            result => result?,
        };
        let collection = matches!(
            self.plan.types[self.plan.inputs[&id].ty.0 as usize],
            TypeDef::Array { .. }
        );
        let mut value = match output.rows.len() {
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
            _ => return Err(Unavailable::Shape),
        };
        // LABEL-98: The root supplies the evidence. The reader cannot release
        // confidentiality or assert integrity here.
        if output.existence != labels.public() {
            value.label = cfc::observe(labels, &value.label, &output.existence)
                .map_err(|_| Unavailable::Refused)?;
        }
        if !cfc::readable(&value, self.session.clearance(), labels)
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
        types::check(self.plan, def.ty, &value).map_err(|_| Unavailable::Shape)?;
        Ok(value)
    }

    /// The value of a wish as an expression reads it. A wish without a value
    /// reads as a reason, which only a guard can read (LANG-92). An `optional`
    /// one whose offer is below its floor reads as absent.
    pub fn looked_up(&self, id: InputId, optional: bool, labels: &mut LabelDictionary) -> Datum {
        let value = match self.wish(id, labels) {
            Ok(value) => return value,
            Err(Unavailable::Integrity) if optional => Value::Undefined,
            // A mismatch between the two plans is an error (VIEW-79), and so is
            // an output that the host could not read. Every other cause can
            // depend on a stored value without telling its label, so it reads as
            // refused (VIEW-83).
            Err(_) => Value::Reason(match self.matched(id) {
                Err(Unavailable::Shape | Unavailable::Error) => UnavailableReason::Error,
                Err(Unavailable::Syncing | Unavailable::Away(_)) => UnavailableReason::Syncing,
                _ => UnavailableReason::Refused,
            }),
        };
        Datum::new(value, self.absence(id, labels))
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
        let floor = self
            .world
            .integrity
            .get(&policy)
            .ok_or(Unavailable::Integrity)?;
        if observations.all(|l| labels.satisfies_integrity_id(floor, l).unwrap_or(false)) {
            Ok(())
        } else {
            Err(Unavailable::Integrity)
        }
    }

    pub(crate) fn wish_rows(
        &self,
        id: InputId,
        labels: &mut LabelDictionary,
    ) -> Result<QueryOutput, Refusal> {
        let (shape, output) = self.offer(id, labels).map_err(|_| Refusal::Refused)?;
        if shape.field.is_some() {
            return Err(Refusal::InvalidInput);
        }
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
