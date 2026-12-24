//! Reads through an authenticated root snapshot without creating a binding.

use crate::{
    Datum, Refusal, Value, VerifiedPlan, World, cfc,
    eval::{Evaluator, QueryOutput, types},
};
pub use commonfabric_core_ir::identity::home_space;
use commonfabric_core_ir::{identity::SpaceIdentity, plan::*};
use commonfabric_core_kernel::LabelDictionary;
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
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unavailable {
    Space,
    Root,
    Export,
    Shape,
    Refused,
    Integrity,
    /// This space, which has the root, cannot be opened now.
    Closed([u8; 32]),
}

#[derive(Clone, Copy)]
struct Match {
    view: ViewId,
    field: Option<FieldId>,
    optional: bool,
}

type Matches = BTreeMap<(PlanHash, PlanHash, InputId), Result<Match, Unavailable>>;

/// Sources are attached by the authenticated host. No source identifier comes
/// from a plan parameter. Only the shape comparison survives a snapshot change.
#[derive(Clone, Default)]
pub struct Sources {
    local: Option<[u8; 32]>,
    roots: BTreeMap<[u8; 32], Option<Arc<dyn Root>>>,
    absent: BTreeSet<(PlanHash, InputId)>,
    /// For each space that cannot be opened now, the space to wait for. A home
    /// has an address of its own.
    closed: BTreeMap<[u8; 32], [u8; 32]>,
    matches: Rc<RefCell<Matches>>,
}

impl Sources {
    pub fn reset(&mut self, local: [u8; 32]) {
        self.local = Some(local);
        self.roots.clear();
        self.absent.clear();
        self.closed.clear();
    }

    /// Records that the root which answers this wish of a plan has no such
    /// export. A host uses it when it checks the root without attaching it.
    pub fn no_export(&mut self, plan: PlanHash, input: InputId) {
        self.absent.insert((plan, input));
    }

    pub fn no_root(&mut self, space: [u8; 32]) {
        self.roots.insert(space, None);
    }

    /// Records that nobody knows what the root of `space` offers, because
    /// `holder`, which has the root, cannot be opened now. A wish from it is not
    /// absent. It waits.
    pub fn close(&mut self, space: [u8; 32], holder: [u8; 32]) {
        self.roots.remove(&space);
        self.closed.insert(space, holder);
    }

    /// Whether a wish can have to wait for a space that cannot be opened now.
    pub fn wait(&self) -> bool {
        !self.closed.is_empty()
    }

    pub fn designate(&mut self, space: [u8; 32], root: Arc<dyn Root>) {
        self.roots.insert(space, Some(root));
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

impl Evaluator<'_> {
    /// The root and the output that the wish `id` matches. This reads no rows.
    fn matched(&self, id: InputId) -> Result<(&dyn Root, Match), Unavailable> {
        let sources = &self.world.wishes;
        let def = self.plan.inputs.get(&id).ok_or(Unavailable::Shape)?;
        let spec = def.wish.as_ref().ok_or(Unavailable::Shape)?;
        // LABEL-98: Use the reader's session and clearance through the entire
        // source query, including reads by a rule.
        let space = match spec.source {
            WishSource::Space => sources.local.ok_or(Unavailable::Space)?,
            WishSource::Home => self.session.home_space(),
        };
        let Some(root) = sources.roots.get(&space) else {
            let absent = sources.absent.contains(&(self.plan.hash(), id));
            return Err(if let Some(&holder) = sources.closed.get(&space) {
                Unavailable::Closed(holder)
            } else if absent {
                Unavailable::Export
            } else {
                Unavailable::Space
            });
        };
        let root = root.as_ref().ok_or(Unavailable::Root)?;
        if root.refused(&spec.name) {
            return Err(Unavailable::Refused);
        }
        let provider = root.plan();
        let shape = *sources
            .matches
            .borrow_mut()
            .entry((self.plan.hash(), provider.hash(), id))
            .or_insert_with(|| resolve(self.plan, def, spec, &provider));
        Ok((&**root, shape?))
    }

    /// Whether `id` is a wish that has no value because nothing matches it.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn unmatched(&self, id: InputId) -> bool {
        use Unavailable::{Closed, Export, Root, Space};
        !self.world.inputs.contains_key(&id)
            && matches!(self.matched(id), Err(Space | Root | Export | Closed(_)))
    }

    /// Whether the wish `id` waits for a space that cannot be opened now.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn wish_waits(&self, id: InputId) -> bool {
        self.matched(id).is_err_and(|error| self.waits_for(error))
    }

    fn offer(
        &self,
        id: InputId,
        labels: &mut LabelDictionary,
    ) -> Result<(Match, QueryOutput), Unavailable> {
        let (root, shape) = self.matched(id)?;
        let provider = root.plan();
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

    /// Resolves one scalar or record, preserving the source's observations.
    pub fn wish(&self, id: InputId, labels: &mut LabelDictionary) -> Result<Datum, Unavailable> {
        if self.world.inputs.contains_key(&id) {
            return self.input(id, labels).map_err(|_| Unavailable::Refused);
        }
        let def = self.plan.inputs.get(&id).ok_or(Unavailable::Shape)?;
        let optional = matches!(self.plan.types[def.ty.0 as usize], TypeDef::Optional { .. });
        let (shape, mut output) = match self.offer(id, labels) {
            Err(Unavailable::Export | Unavailable::Root) if optional => {
                return Ok(Datum::new(Value::Undefined, labels.public()));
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
            return if optional {
                Ok(Datum::new(Value::Undefined, labels.public()))
            } else {
                Err(Unavailable::Refused)
            };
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
        match self.wish(id, labels) {
            Ok(value) => value,
            Err(Unavailable::Integrity) if optional => {
                Datum::new(Value::Undefined, labels.public())
            }
            Err(error) => {
                let reason = match self.waits_for(error) {
                    true => UnavailableReason::Syncing,
                    false => UnavailableReason::Refused,
                };
                Datum::new(Value::Reason(reason), labels.public())
            }
        }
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
