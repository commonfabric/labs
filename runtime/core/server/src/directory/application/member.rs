//! Resolve a released occurrence against its configured provider at the writer's
//! committed prefix. The occurrence, opaque handle and state owner are distinct.

use super::*;
use crate::{
    exec_core::{MemberInput, bound_columns, install, missing_singletons},
    http::PlanAssets,
};
use commonfabric_core_exec::{
    Refusal, RowKey,
    client::{member, views},
    eval::Evaluator,
    space_instance::PrincipalId,
};
use commonfabric_core_ir::identity::{Cause, Partition, mint};
use commonfabric_core_store::binding::{Reader, Snapshot};
use std::{collections::BTreeSet, sync::Arc};

#[derive(Clone)]
pub(in crate::directory) struct Members(Arc<Catalog>);
struct Catalog {
    assets: Arc<PlanAssets>,
    collections: BTreeMap<(PlanHash, InputId), MemberInput>,
    providers: BTreeMap<Id, (PlanHash, Vec<[u32; 3]>)>,
    // Reuse the connection, never its snapshot. Opening a reader for every
    // event would scan the SQLite schema even for an untouched collection.
    reader: std::sync::Mutex<Reader>,
}

impl Members {
    pub(in crate::directory) fn new(
        space: &commonfabric_core_exec::space_instance::SpaceInstance,
        assets: &Arc<PlanAssets>,
    ) -> HostResult<Option<Self>> {
        let store = space.store();
        let mut providers = BTreeMap::new();
        let mut collections = BTreeMap::new();
        for (&hash, asset) in assets.installed_plans() {
            let plan = asset.installed.verified();
            let Some(instance) = install::installed(space, plan.header.lineage)? else {
                continue;
            };
            if instance.plan != hash {
                continue;
            }
            let seed = install::local_bindings(store, &plan, hash)?;
            for (input, binding) in seed.members {
                collections.insert((hash, InputId(input)), binding);
            }
            if !plan.interface.provides.is_empty() {
                providers.insert(instance.id, (hash, seed.inputs));
            }
        }
        if collections.is_empty() {
            return Ok(None);
        }
        Ok(Some(Self(Arc::new(Catalog {
            assets: assets.clone(),
            collections,
            providers,
            reader: std::sync::Mutex::new(store.reader()?),
        }))))
    }
    pub(in crate::directory) fn source(&self) -> Box<dyn member::Source> {
        Box::new(self.clone())
    }
}

impl member::Source for Members {
    fn for_worker(&self) -> Box<dyn member::Source + Send> {
        Box::new(self.clone())
    }

    fn project(
        &mut self,
        request: member::Request<'_>,
        rows: &mut BTreeMap<RowKey, views::Row>,
    ) -> Result<(), Refusal> {
        let catalog = &self.0;
        let actor = PrincipalId(
            crate::auth::parse_did(&request.viewer)
                .ok_or(Refusal::Unavailable)?
                .digest(),
        );
        let binding = catalog
            .collections
            .get(&(request.reader.hash(), request.input))
            .ok_or(Refusal::Missing)?;
        let collection = Id::from_bytes(binding.collection);
        catalog
            .reader
            .lock()
            .map_err(|_| Refusal::Unavailable)?
            .read(|snapshot| {
                let Ok(store) = LabelStore::load(snapshot) else {
                    return Ok(());
                };
                let visible = |class| {
                    store
                        .label(class)
                        .and_then(|l| store.dictionary().resolve(l).ok())
                        .is_some_and(|l| request.clearance.allows(l) && request.display.allows(l))
                };
                let context = ProviderRead {
                    catalog,
                    snapshot,
                    store: &store,
                    request: &request,
                    actor,
                };
                let mut seen = BTreeSet::new();
                for (&occurrence, &(handle, view)) in &request.mounts {
                    let Some(entry) = snapshot.interface_row(collection, occurrence)? else {
                        continue;
                    };
                    if entry.instance != *handle.as_bytes() {
                        continue;
                    }
                    let hash = PlanHash(entry.plan);
                    if !visible(entry.existence)
                        || snapshot
                            .instance_label(handle)?
                            .is_some_and(|class| !visible(class))
                        || snapshot.instance(handle)?.is_none_or(|p| p.plan != hash)
                        || !seen.insert((handle, hash, view))
                    {
                        continue;
                    }
                    if let Some(selected) = context.inputs(hash, view, handle) {
                        rows.extend(selected);
                    }
                }
                Ok(())
            })
            .map_err(|_| Refusal::Unavailable)
    }
}

struct ProviderRead<'a> {
    catalog: &'a Catalog,
    snapshot: &'a Snapshot<'a>,
    store: &'a LabelStore,
    request: &'a member::Request<'a>,
    actor: PrincipalId,
}

impl ProviderRead<'_> {
    // A missing shared row and a denied input both withhold the provider's
    // support rows.
    fn inputs(
        &self,
        hash: PlanHash,
        view: ViewId,
        handle: Id,
    ) -> Option<BTreeMap<RowKey, views::Row>> {
        let Self {
            catalog,
            snapshot,
            store,
            request,
            actor,
        } = *self;
        let (installed, inputs) = catalog.providers.get(&handle)?;
        if *installed != hash {
            return None;
        }
        let ui = Ui {
            inputs: Some(inputs.clone()),
            edits: Default::default(),
            named: Default::default(),
            returned: Default::default(),
        };
        let provider = catalog.assets.entries[&hash].installed.verified();
        let view = request
            .reader
            .member_view(request.interface, view, &provider)
            .ok()??;
        let mut policy = BrowserPolicy {
            instance: *handle.as_bytes(),
            partition: u32::from_le_bytes(actor.0[..4].try_into().unwrap()).max(1),
            position: store.position(),
            time: request.time,
            ..Default::default()
        };

        ui.bind(provider.executable(), &mut policy, store, actor)?;
        let mut labels = LabelDictionary::new();
        let world = world(
            snapshot,
            store,
            &policy,
            request,
            &provider,
            actor,
            &mut labels,
        )?;
        let session = commonfabric_core_exec::cfc::Session::authenticated(
            request.viewer.as_str().into(),
            labels.public(),
            request.clearance.clone(),
            policy.partition.to_le_bytes().to_vec(),
            vec![],
            request.time.try_into().ok()?,
        );
        let bindings = BTreeMap::new();
        let authority = BTreeMap::new();
        let evaluator = Evaluator::new(
            &provider,
            &world,
            &session,
            request.identity,
            &bindings,
            &authority,
        );
        member::inputs(&evaluator, view, request.display, handle, &mut labels).ok()
    }
}

fn world(
    snapshot: &Snapshot,
    store: &LabelStore,
    policy: &BrowserPolicy,
    request: &member::Request,
    plan: &ExecutablePlan,
    actor: PrincipalId,
    labels: &mut LabelDictionary,
) -> Option<World> {
    let mut rows: Vec<ConfirmedRow> = vec![];
    let user = request.viewer.encode_utf16().collect::<Vec<_>>();
    for relation in policy
        .inputs
        .values()
        .map(|f| f.relation)
        .collect::<BTreeSet<_>>()
    {
        let scope = plan.relations.get(&relation)?.scope;
        let partition = match scope {
            Scope::PerSpace => Partition::Space,
            Scope::PerUser => Partition::User(&user),
            Scope::PerSession => continue,
        };
        let lineage = plan.header.lineage;
        let mut site = lineage.0;
        site[..4].copy_from_slice(&relation.0.to_le_bytes());
        let id = mint(
            request.identity,
            &Cause::State {
                owner: Id::from_bytes(policy.instance),
                site: SiteId(site),
                partition,
            },
        );
        let row = snapshot.get(RelationKey { lineage, relation }, id.as_bytes());
        let Some(row) = row.ok()? else {
            if scope == Scope::PerUser {
                continue;
            }
            return None;
        };
        if (scope == Scope::PerSpace && row.partition != 0)
            || (scope == Scope::PerUser
                && (row.partition != policy.partition || row.owner != actor.0))
            || row.labels.declared != 0
            || row.labels.integrity != 0
            || row.labels.link != 0
            || !row.reference_labels.is_empty()
        {
            return None;
        }
        rows.push(ConfirmedRow {
            relation,
            row: row.into(),
        });
    }
    super::layout::fit_earlier_plan(plan, snapshot, &mut rows).ok()?;
    // The store has no row of a person who has not written one.
    let held = |key: RelationKey, _: &[u8; 32]| {
        let mut relations = rows.iter().map(|row| row.relation);
        Ok(relations.any(|relation| relation == key.relation))
    };
    let bindings = snapshot.bindings(Id::from_bytes(policy.instance)).ok()?;
    let bound = bound_columns(&policy.inputs, &bindings);
    let identity = request.identity;
    let missing = missing_singletons(identity, plan, policy, &bound, actor, store, held);
    rows.extend(missing.ok()?);
    labels.advance_positions(policy.position).ok()?;
    let mut classes = BTreeMap::new();
    for class in policy
        .bindings
        .values()
        .copied()
        .chain(rows.iter().flat_map(|r| {
            r.row
                .field_labels
                .values()
                .copied()
                .chain([r.row.labels.existence, r.row.labels.derived])
        }))
    {
        classes.insert(
            class,
            labels
                .intern(bindings::portable(store.class_shape(class)?)?)
                .ok()?,
        );
    }
    client::materialize(policy, plan, rows, labels, &classes).ok()
}
