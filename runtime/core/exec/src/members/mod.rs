//! Reads a window of instance references in one evaluation per distinct plan.

use std::collections::{BTreeMap, BTreeSet};

use commonfabric_core_ir::{
    identity::Id,
    plan::{FieldId, PlanHash, PlanTable, TypeDef},
};
use commonfabric_core_kernel::LabelDictionary;
use commonfabric_core_verify::upgrade::Arguments;

use crate::{
    Datum, Refusal, Value,
    availability::{Outcome, Reason, Unavailable},
    instances::{FieldMap, Shape},
};

/// Gives each sent argument the number that the provider uses for it, and
/// supplies the optional arguments that were not sent with the label of the
/// sent record.
pub fn member_argument(
    provider: &crate::VerifiedPlan,
    sent: Arguments<'_>,
    received: Arguments<'_>,
    event: &Datum,
) -> Result<Datum, Refusal> {
    let (TypeDef::Row { fields }, Value::Record(values)) =
        (&provider.types[received.row.0 as usize], &*event.value)
    else {
        return Err({
            eprintln!("REF {}:{}", file!(), line!());
            Refusal::InvalidInput
        });
    };
    let mut record = PlanTable::new();
    for (&id, value) in values {
        let slot = sent.slot(FieldId(id), &received);
        record.insert(
            slot.ok_or_else(|| {
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::InvalidInput
            })?
            .0,
            value.clone(),
        );
    }
    for (id, field) in fields {
        if field.optional && !record.contains_key(&id.0) {
            record.insert(id.0, Datum::new(Value::Undefined, event.label.clone()));
        }
    }
    Ok(Datum::new(Value::Record(record), event.label.clone()))
}

/// A typed reference resolved by the host at the current snapshot.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Member {
    pub instance: Id,
    pub plan: PlanHash,
}

impl Member {
    /// Looks up the actual field in this member's authenticated world.
    /// Callers still read or stage it under the acting session's policy.
    pub fn resolve_text(
        &self,
        reader: &crate::VerifiedPlan,
        provider: &crate::VerifiedPlan,
        world: &crate::runtime::World,
        interface: commonfabric_core_ir::plan::InterfaceId,
        field: commonfabric_core_ir::plan::ExportFieldId,
        write: bool,
    ) -> Result<crate::runtime::collaborative::Address, Refusal> {
        if self.plan != provider.hash() {
            return Err({
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::Refused
            });
        }
        let input = reader
            .member_text(interface, field, provider, write)
            .map_err(|_| {
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::Refused
            })?;
        world.inputs.get(&input).cloned().ok_or_else(|| {
            eprintln!("REF {}:{}", file!(), line!());
            Refusal::Refused
        })
    }

    /// Resolves an admitted send against the host's current instance binding.
    /// The host binds provider state and runs the returned handler under the
    /// original acting session, including the provider's caller requirements.
    pub fn resolve_send(
        &self,
        reader: &crate::VerifiedPlan,
        provider: &crate::VerifiedPlan,
        send: &crate::runtime::Staged,
        labels: &mut LabelDictionary,
    ) -> Result<(commonfabric_core_ir::plan::HandlerId, crate::Datum), Refusal> {
        use crate::runtime::{Change, Destination};
        let Change::SendMember(target, interface, verb, event) = &send.change else {
            return Err({
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::InvalidInput
            });
        };
        if self.plan != provider.hash()
            || !matches!(&*target.value, crate::Value::Reference(crate::Reference::Handle(id)) if *id == self.instance)
            || send.destination != Destination::Member(*interface, *verb)
        {
            return Err(Refusal::Refused);
        }
        let handler = reader
            .member_verb(*interface, *verb, provider)
            .map_err(|_| {
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::Refused
            })?;
        let sent = Arguments::required(reader, *interface, *verb).ok_or_else(|| {
            eprintln!("REF {}:{}", file!(), line!());
            Refusal::Refused
        })?;
        let received = Arguments::received(provider, handler).ok_or_else(|| {
            eprintln!("REF {}:{}", file!(), line!());
            Refusal::Refused
        })?;
        let mut argument = member_argument(provider, sent, received, event)?;
        let selection = crate::cfc::join(labels, &send.label, &target.label)?;
        argument.label = crate::cfc::join(labels, &selection, &event.label)?;
        Ok((handler, argument))
    }
}

#[cfg(not(target_arch = "wasm32"))]
mod interface;
#[cfg(not(target_arch = "wasm32"))]
pub use interface::*;
#[cfg(not(target_arch = "wasm32"))]
mod search;
#[cfg(not(target_arch = "wasm32"))]
pub use search::*;

struct Export {
    fields: FieldMap,
    allow_skip: bool,
}

/// Occurrences have independent identities, including repeated members.
pub struct Collection {
    minimum: Shape,
    plans: BTreeMap<PlanHash, Export>,
    occurrences: BTreeMap<Id, Member>,
    order: Vec<Id>,
}

impl Collection {
    /// Starts a collection before any of its providers are known.
    pub fn new(minimum: Shape) -> Self {
        Self {
            minimum,
            plans: BTreeMap::new(),
            occurrences: BTreeMap::new(),
            order: vec![],
        }
    }

    /// Checks the plan on first use and records one occurrence.
    pub fn add(&mut self, occurrence: Id, member: Member, exports: &Shape) -> Result<(), Refusal> {
        if self.occurrences.contains_key(&occurrence) {
            return Err({
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::InvalidInput
            });
        }
        if let std::collections::btree_map::Entry::Vacant(entry) = self.plans.entry(member.plan) {
            entry.insert(Export {
                fields: self.minimum.bind(exports)?,
                allow_skip: exports.allow_skip,
            });
        }
        self.occurrences.insert(occurrence, member);
        self.order.push(occurrence);
        Ok(())
    }

    /// Inserts another occurrence without rewriting existing references.
    pub fn insert_before(
        &mut self,
        occurrence: Id,
        member: Member,
        exports: &Shape,
        before: Id,
    ) -> Result<(), Refusal> {
        if !self.occurrences.contains_key(&before) {
            return Err({
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::Missing
            });
        }
        self.add(occurrence, member, exports)?;
        self.move_before(occurrence, before)
    }

    /// Moves an occurrence while keeping its state key.
    pub fn move_before(&mut self, occurrence: Id, before: Id) -> Result<(), Refusal> {
        let index = |target| {
            self.order
                .iter()
                .position(|&key| key == target)
                .ok_or_else(|| {
                    eprintln!("REF {}:{}", file!(), line!());
                    Refusal::Missing
                })
        };
        let from = index(occurrence)?;
        let to = index(before)?;
        self.order.remove(from);
        self.order.insert(to - usize::from(from < to), occurrence);
        Ok(())
    }

    /// Removes one occurrence while preserving other references to the member.
    pub fn remove(&mut self, occurrence: Id) -> Option<Member> {
        let member = self.occurrences.remove(&occurrence)?;
        self.order.retain(|&id| id != occurrence);
        Some(member)
    }

    /// The occurrence order determines which owners enter the window.
    pub fn order(&self) -> &[Id] {
        &self.order
    }

    /// Returns the provider's declared row-set permission.
    pub fn allows_skip(&self, plan: PlanHash) -> bool {
        self.plans
            .get(&plan)
            .is_some_and(|export| export.allow_skip)
    }

    /// Runs each plan over its distinct instances and restores occurrence order.
    pub fn read<T: Clone>(
        &self,
        labels: &LabelDictionary,
        query: impl FnMut(PlanHash, &FieldMap, &[Id]) -> Outcome<BTreeMap<Id, Outcome<T>>>,
    ) -> Vec<Outcome<T>> {
        self.window(&self.order, labels, query)
    }

    /// Preserves unavailable entries when a provider or one instance is missing.
    pub fn window<T: Clone>(
        &self,
        window: &[Id],
        labels: &LabelDictionary,
        mut query: impl FnMut(PlanHash, &FieldMap, &[Id]) -> Outcome<BTreeMap<Id, Outcome<T>>>,
    ) -> Vec<Outcome<T>> {
        let mut groups = BTreeMap::<_, BTreeSet<_>>::new();
        for occurrence in window {
            if let Some(member) = self.occurrences.get(occurrence) {
                groups
                    .entry(member.plan)
                    .or_default()
                    .insert(member.instance);
            }
        }
        let mut results = BTreeMap::new();
        for (plan, group) in groups {
            let ids = Vec::from_iter(group);
            results.insert(plan, query(plan, &self.plans[&plan].fields, &ids));
        }
        let missing = || Unavailable {
            label: labels.public(),
            reason: Reason::Syncing,
        };
        window
            .iter()
            .map(|key| {
                let member = self.occurrences.get(key).ok_or_else(missing)?;
                let rows = results[&member.plan].as_ref().map_err(Clone::clone)?;
                rows.get(&member.instance).cloned().ok_or_else(missing)?
            })
            .collect()
    }
}
