//! Resolve a released occurrence against its configured provider at the writer's
//! committed prefix. The occurrence, opaque handle and state owner are distinct.

use super::*;
use crate::{
    exec_core::{Bootstrap, MemberInput, install},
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

pub(in crate::directory) struct Members(Arc<Catalog>);
struct Catalog {
    assets: Arc<PlanAssets>,
    collections: BTreeMap<u32, MemberInput>,
    inputs: Vec<[u32; 3]>,
    owners: BTreeMap<PlanHash, Id>,
}
struct Providers {
    catalog: Arc<Catalog>,
    reader: Reader,
}

impl Members {
    pub(in crate::directory) fn new(
        store: &Store,
        assets: &Arc<PlanAssets>,
        seed: &Bootstrap,
    ) -> HostResult<Option<Self>> {
        if seed.members.is_empty() {
            return Ok(None);
        }
        let mut owners = BTreeMap::new();
        for (&hash, asset) in assets.installed_plans() {
            let plan = asset.installed.verified();
            if !plan.interface.provides.is_empty()
                && let Some(instance) = install::configured(store, plan.header.lineage)?
                && instance.plan == hash
            {
                owners.insert(hash, instance.id);
            }
        }
        Ok(Some(Self(Arc::new(Catalog {
            assets: assets.clone(),
            collections: seed.members.clone(),
            inputs: seed.inputs.clone(),
            owners,
        }))))
    }
    pub(in crate::directory) fn source(
        &self,
        store: &Store,
    ) -> HostResult<Box<dyn member::Source>> {
        Ok(Box::new(Providers {
            catalog: self.0.clone(),
            reader: store.reader()?,
        }))
    }
}

impl member::Source for Providers {
    fn project(
        &mut self,
        request: member::Request<'_>,
        rows: &mut BTreeMap<RowKey, views::Row>,
    ) -> Result<(), Refusal> {
        let catalog = &self.catalog;
        let actor = PrincipalId(
            crate::auth::parse_did(&request.viewer)
                .ok_or(Refusal::Refused)?
                .digest(),
        );
        let binding = catalog
            .collections
            .get(&request.input.0)
            .ok_or(Refusal::Missing)?;
        let collection = Id::from_bytes(binding.collection);
        self.reader
            .read(|snapshot| {
                let Ok(store) = LabelStore::load(snapshot) else {
                    return Ok(());
                };
                let clearance = crate::describe::clearance(actor, &store);
                let visible = |class| {
                    store
                        .label(class)
                        .and_then(|l| store.dictionary().resolve(l).ok())
                        .is_some_and(|l| clearance.allows(l))
                };
                let ui = Ui {
                    inputs: Some(catalog.inputs.clone()),
                    edits: Default::default(),
                };
                let context = ProviderRead {
                    catalog,
                    snapshot,
                    store: &store,
                    request: &request,
                    ui: &ui,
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
                    let Some(&owner) = catalog.owners.get(&hash) else {
                        continue;
                    };
                    if !visible(entry.existence)
                        || snapshot
                            .instance_label(owner)?
                            .is_some_and(|class| !visible(class))
                        || snapshot
                            .instance_label(handle)?
                            .is_some_and(|class| !visible(class))
                        || snapshot.instance(owner)?.is_none_or(|p| p.plan != hash)
                        || !seen.insert((handle, hash, view))
                    {
                        continue;
                    }
                    if let Some(selected) = context.inputs(hash, owner, view, handle) {
                        rows.extend(selected);
                    }
                }
                Ok(())
            })
            .map_err(|_| Refusal::Refused)
    }
}

struct ProviderRead<'a> {
    catalog: &'a Catalog,
    snapshot: &'a Snapshot<'a>,
    store: &'a LabelStore,
    request: &'a member::Request<'a>,
    ui: &'a Ui,
    actor: PrincipalId,
}

impl ProviderRead<'_> {
    // Missing and denied inputs both withhold the provider's support rows.
    fn inputs(
        &self,
        hash: PlanHash,
        owner: Id,
        view: ViewId,
        handle: Id,
    ) -> Option<BTreeMap<RowKey, views::Row>> {
        let Self {
            catalog,
            snapshot,
            store,
            request,
            ui,
            actor,
        } = *self;
        let provider = catalog.assets.entries[&hash].installed.verified();
        let view = request
            .reader
            .member_view(request.interface, view, &provider)
            .ok()??;
        let mut policy = BrowserPolicy {
            instance: *owner.as_bytes(),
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
        let browser = BrowserSession {
            principal: request.viewer.clone(),
            id: vec![],
        };
        let (session, display) = policy.session(&browser, 0, &labels).ok()?;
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
        member::inputs(&evaluator, view, &display, handle, &mut labels).ok()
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
    let mut rows = vec![];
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
        let row = snapshot
            .get(RelationKey { lineage, relation }, id.as_bytes())
            .ok()??;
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
                .intern(ui::portable(store.class_shape(class)?)?)
                .ok()?,
        );
    }
    client::materialize(policy, plan, rows, labels, &classes).ok()
}
