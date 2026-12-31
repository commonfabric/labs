//! Checks durable instance inputs before installing them in a space transaction.

use std::collections::BTreeMap;

use commonfabric_core_ir::{
    identity::{Cause, Id, SiteId, SpaceIdentity, mint},
    partition::Partition,
    plan::{
        FieldId, InputId, InputKind, LineageId, ParameterId, PlanHash, QueryId, RelationId, ViewId,
    },
};
use commonfabric_core_kernel::{Clearance, LabelDictionary, TimedLabel};
use commonfabric_core_store::{
    binding::{self, Snapshot, Writer},
    instances::{Binding, Instance, Labeled, Link, PatternReference, Source, StateKey},
    schema::key::{self, Kind},
};

use super::{BoundQuery, Shape};
use crate::{Datum, Refusal};

/// The contract of one required input in the reader's lock.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Contract {
    Value(Kind),
    Reference(Shape),
    Query(Shape),
}

impl Contract {
    /// Checks a typed source, excluding captured keys from the caller signature.
    pub fn bind(&self, source: Source, exports: &Shape) -> Result<Binding, Refusal> {
        let fields = match (self, &source) {
            (Self::Value(kind), Source::Value(value)) if *kind != Kind::Ref => {
                key::encode(*kind, Some(&value.value), false).map_err(|_| Refusal::InvalidInput)?;
                BTreeMap::new()
            }
            (Self::Reference(required), Source::Reference(link)) => {
                let fields = required.bind(exports)?;
                if !fields.values().any(|field| field.0 == link.field) {
                    return Err(Refusal::InvalidInput);
                }
                fields
            }
            (Self::Query(required), Source::Query { parameters, .. }) => {
                let mut available = exports.clone();
                for (&key, value) in parameters {
                    let kind = available
                        .parameters
                        .remove(&ParameterId(key))
                        .ok_or(Refusal::InvalidInput)?;
                    key::encode(kind, Some(&value.value), false)
                        .map_err(|_| Refusal::InvalidInput)?;
                }
                required.bind(&available)?
            }
            _ => return Err(Refusal::InvalidInput),
        };
        Ok(Binding {
            source,
            fields: fields.into_iter().map(|(a, b)| (a.0, b.0)).collect(),
            allow_skip: exports.allow_skip,
        })
    }
}

/// Resolves the captured values once when planning a bound query.
pub fn plan_query(
    binding: &Binding,
    mut resolve: impl FnMut(&Labeled) -> Result<Datum, Refusal>,
) -> Result<BoundQuery, Refusal> {
    let Source::Query {
        target_instance,
        query_id,
        parameters,
    } = &binding.source
    else {
        return Err(Refusal::InvalidInput);
    };
    Ok(BoundQuery {
        target_instance: Id::from_bytes(*target_instance),
        query_id: QueryId(*query_id),
        parameters: parameters
            .iter()
            .map(|(&id, v)| Ok((ParameterId(id), resolve(v)?)))
            .collect::<Result<_, Refusal>>()?,
        fields: binding
            .fields
            .iter()
            .map(|(&a, &b)| (FieldId(a), FieldId(b)))
            .collect(),
    })
}

/// A partially bound plan. The host obtains its contract from the verified plan.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Pattern {
    pub home: Id,
    pub hash: PlanHash,
    pub lineage: LineageId,
    required: BTreeMap<InputId, Contract>,
    bindings: BTreeMap<InputId, Binding>,
}

impl Pattern {
    /// Creates a reference without loading or executing the plan at its destination.
    pub fn new(
        home: Id,
        hash: PlanHash,
        lineage: LineageId,
        required: BTreeMap<InputId, Contract>,
    ) -> Self {
        Self {
            home,
            hash,
            lineage,
            required,
            bindings: BTreeMap::new(),
        }
    }

    /// Binds one open input, preserving the supplier of a reference.
    pub fn bind(&mut self, input: InputId, source: Source, exports: &Shape) -> Result<(), Refusal> {
        let contract = self.required.get(&input).ok_or(Refusal::InvalidInput)?;
        if self.bindings.contains_key(&input) {
            return Err(Refusal::InvalidInput);
        }
        self.bindings.insert(input, contract.bind(source, exports)?);
        Ok(())
    }

    /// Verifies the executable received from the home before installing its schema.
    pub fn install(
        &self,
        store: &mut binding::Store,
        fetch: impl FnOnce(Id, PlanHash) -> binding::Result<Vec<u8>>,
    ) -> binding::Result<crate::InstalledPlan> {
        let bytes = fetch(self.home, self.hash)?;
        let installed = crate::InstalledPlan::install(&bytes, self.hash)
            .map_err(|_| binding::Error::Format("Invalid pattern executable"))?;
        let verified = installed.verified();
        if verified.executable().header.lineage != self.lineage {
            return Err(binding::Error::Format("Unexpected pattern lineage"));
        }
        store.install_plan(verified.executable())?;
        Ok(installed)
    }

    /// Requires host admission and a verified installation at the named hash.
    pub fn instantiate<'a>(
        &self,
        writer: &Writer<'_>,
        creation: Creation<'_>,
        admit_and_resolve: impl FnOnce(Id, PlanHash) -> binding::Result<&'a crate::VerifiedPlan<'a>>,
    ) -> binding::Result<Instance> {
        let installed = admit_and_resolve(self.home, self.hash)?;
        let plan = installed.executable();
        if installed.hash() != self.hash
            || plan.header.lineage != self.lineage
            || plan.inputs.keys().ne(self.required.keys())
        {
            return Err(binding::Error::Format("Unexpected plan hash"));
        }
        for (id, input) in &plan.inputs {
            let Some(binding) = self.bindings.get(id) else {
                if input.wish.is_some() {
                    continue;
                }
                return Err(binding::Error::Format("Missing required input"));
            };
            let compatible = match (&input.kind, &binding.source) {
                (InputKind::Value, Source::Value(_)) => true,
                (InputKind::Query { parameters }, Source::Query { .. }) => {
                    let Contract::Query(shape) = &self.required[id] else {
                        return Err(binding::Error::Format("Expected query contract"));
                    };
                    parameters.len() == shape.parameters.len()
                        && parameters
                            .iter()
                            .all(|p| shape.parameters.contains_key(&p.id))
                }
                (InputKind::Reference { writes, reads }, Source::Reference(link)) => {
                    (writes.is_empty() || link.writable)
                        && reads
                            .iter()
                            .chain(writes)
                            .all(|field| binding.fields.contains_key(&field.0))
                }
                _ => false,
            };
            if !compatible {
                return Err(binding::Error::Format(
                    "Binding differs from verified input",
                ));
            }
        }
        let instance = Instance {
            id: creation.id(),
            plan: self.hash,
            owner: creation.owner,
            lineage: self.lineage,
        };
        writer.create_instance(instance, &self.bindings)?;
        Ok(instance)
    }
}

/// A host-issued event allocation. Ordinals are local to the site.
pub struct Creation<'a> {
    pub space: &'a SpaceIdentity,
    pub ingress: u64,
    pub site: SiteId,
    pub ordinal: u64,
    pub owner: Option<Id>,
}

impl Creation<'_> {
    /// Returns the same identity on replay of this exact ingress.
    pub fn id(&self) -> Id {
        mint(
            self.space,
            &Cause::Created {
                ingress: self.ingress,
                site: self.site,
                ordinal: self.ordinal,
            },
        )
    }
}

/// Two paths to the same inner application name different state.
pub fn part_site(parent: Option<SiteId>, site: SiteId) -> SiteId {
    let Some(parent) = parent else { return site };
    let mut path = b"CF/part/site/1".to_vec();
    path.extend(parent.0);
    path.extend(site.0);
    SiteId(commonfabric_core_ir::bundle::content_hash(&path))
}

/// A choice belongs to the declaration, even when two references use
/// different bindings or a save changes its plan hash. Each declaration's
/// view has its own number in the lineage's lock (DATA-77).
pub fn chosen_site(site: SiteId, lineage: LineageId, view: ViewId) -> SiteId {
    let mut path = b"CF/part/choice/1".to_vec();
    path.extend(site.0);
    path.extend(lineage.0);
    path.extend(view.0.to_be_bytes());
    SiteId(commonfabric_core_ir::bundle::content_hash(&path))
}

/// The stable column of a sparse state relation. A save looks for the
/// same key that the writer used, including after a change to the markup.
pub fn state_column(site: SiteId, relation: RelationId, field: FieldId) -> SiteId {
    let mut bytes = b"CF/part/column/1".to_vec();
    bytes.extend(site.0);
    bytes.extend(relation.0.to_be_bytes());
    bytes.extend(field.0.to_be_bytes());
    SiteId(commonfabric_core_ir::bundle::content_hash(&bytes))
}

/// Shared state declaration for one per-row application.
pub struct State {
    pub lineage: LineageId,
    pub site: SiteId,
    pub default: Labeled,
}

impl State {
    fn partition(&self, partition: Partition<'_>) -> binding::Result<Vec<u8>> {
        match partition {
            Partition::Space { .. } => Ok(vec![0]),
            Partition::User { actor, .. } => {
                let mut bytes = vec![1];
                bytes.extend_from_slice(actor.as_bytes());
                Ok(bytes)
            }
            Partition::Session { .. } => Err(binding::Error::Format(
                "Session state belongs on the client",
            )),
        }
    }

    /// Left joins a window against the sparse relation, retaining duplicates.
    pub fn window(
        &self,
        snapshot: &Snapshot<'_>,
        partition: Partition<'_>,
        owners: &[Id],
    ) -> binding::Result<Vec<Labeled>> {
        let key = StateKey {
            site: self.site,
            lineage: self.lineage,
            partition: &self.partition(partition)?,
        };
        let values = snapshot.owned_state(key, owners)?;
        Ok(owners
            .iter()
            .map(|id| values.get(id).unwrap_or(&self.default).clone())
            .collect())
    }

    /// Materializes state on the first admitted handler write.
    pub fn handle(
        &self,
        writer: &Writer<'_>,
        partition: Partition<'_>,
        owner: Id,
        handler: impl FnOnce(Id, &Labeled) -> binding::Result<Labeled>,
    ) -> binding::Result<()> {
        let key = StateKey {
            site: self.site,
            lineage: self.lineage,
            partition: &self.partition(partition)?,
        };
        writer.handle_state(key, owner, &self.default, handler)
    }
}

impl Pattern {
    /// Exports the home, digest and bindings without copying plan bytes.
    pub fn reference(&self) -> PatternReference {
        PatternReference {
            home: *self.home.as_bytes(),
            hash: self.hash.0,
            lineage: self.lineage.0,
            inputs: self
                .bindings
                .iter()
                .map(|(id, b)| (id.0, b.clone()))
                .collect(),
        }
    }

    /// Rechecks supplied bindings against the contract at the destination.
    pub fn restore(
        reference: PatternReference,
        required: BTreeMap<InputId, Contract>,
        mut exports: impl FnMut(&Source) -> Result<Shape, Refusal>,
    ) -> Result<Self, Refusal> {
        let mut pattern = Self::new(
            Id::from_bytes(reference.home),
            PlanHash(reference.hash),
            LineageId(reference.lineage),
            required,
        );
        for (input, binding) in reference.inputs {
            let shape = exports(&binding.source)?;
            pattern.bind(InputId(input), binding.source, &shape)?;
        }
        Ok(pattern)
    }
}

/// Resolves a link only inside its designated provider. The caller supplies
/// the current durable class dictionary for that space.
pub fn field_reference(
    link: &Link,
    instance: Id,
    classes: &BTreeMap<u32, TimedLabel>,
    write_floor: Option<&Clearance>,
    labels: &mut LabelDictionary,
) -> Result<Datum, Refusal> {
    if link.instance != *instance.as_bytes() {
        return Err(Refusal::Missing);
    }
    let label = classes.get(&link.label).ok_or(Refusal::Refused)?;
    let supplier = classes.get(&link.supplier).ok_or(Refusal::Refused)?;
    if link.writable
        && let Some(floor) = write_floor
        && labels.satisfies_integrity_id(floor, supplier) != Ok(true)
    {
        return Err(Refusal::Refused);
    }
    let label = labels
        .join_ids(label, supplier)
        .map_err(|_| Refusal::Refused)?;
    Ok(Datum::new(
        crate::Value::Reference(crate::Reference::Field {
            row: crate::RowKey {
                relation: RelationId(link.relation),
                id: Id::from_bytes(link.row),
            },
            field: FieldId(link.field),
            writable: link.writable,
        }),
        label,
    ))
}
