//! Checks the stored field and parameter identities at both ends of a binding.

use super::*;
use crate::space_instance::{PrivatePlan, SpaceInstance};
use commonfabric_core_ir::bundle::content_hash;
use commonfabric_core_store::instances::{Leaves, Moving, RetainedBinding, VerbSource};
use commonfabric_core_verify::{PlanSchema, StoredPlan};

/// One pattern before and after an upgrade.
#[derive(Clone, Copy)]
pub(crate) struct Versions<'a> {
    pub old: &'a PlanSchema<'a>,
    pub new: &'a VerifiedPlan<'a>,
}

/// The patterns whose instances one upgrade moves. Those that another pattern
/// creates are listed by the plan that their instances leave.
pub(crate) struct Moves<'a> {
    pub installed: Versions<'a>,
    pub created: BTreeMap<PlanHash, Versions<'a>>,
}

impl<'a> Moves<'a> {
    /// An upgrade that moves no created instance.
    pub fn installed(old: &'a PlanSchema<'a>, new: &'a VerifiedPlan<'a>) -> Self {
        Self {
            installed: Versions { old, new },
            created: BTreeMap::new(),
        }
    }

    fn versions(&self, leaves: Leaves) -> Option<Versions<'a>> {
        match leaves {
            Leaves::Installed => Some(self.installed),
            Leaves::Created(from) => self.created.get(&from).copied(),
        }
    }
}

/// A binding that the versions after an upgrade do not accept.
pub(crate) struct Broken {
    pub reason: UpgradeRejection,
    /// The plans that the created instances at its two ends leave.
    pub created: Vec<PlanHash>,
    /// The plan and the input of a created instance that takes the binding and
    /// does not move. It is absent if this server cannot read that plan.
    pub stays: Option<(PlanHash, InputId)>,
}

/// A verb that a pattern calls under other argument names than the plan of the
/// provider has.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct UnmatchedCall {
    pub caller: LineageId,
    pub provider: LineageId,
    pub verb: Text,
}

/// Finds the calls that end as `plan-changed` after an update that
/// [`broken_binding`] accepts (XSPACE-37). A pattern and the instances that it
/// creates take their new versions together, so calls between them match.
pub fn unmatched_calls(
    space: &SpaceInstance,
    old: &PlanSchema<'_>,
    new: &VerifiedPlan<'_>,
) -> binding::Result<BTreeSet<UnmatchedCall>> {
    let mut calls = BTreeSet::new();
    let removed = |id| space.removed_instance(id);
    check_home(
        space.store(),
        &removed,
        &Moves::installed(old, new),
        &mut calls,
    )?;
    calls.retain(|call| call.caller != call.provider);
    Ok(calls)
}

pub(crate) fn broken_binding(
    store: &Store,
    removed: &dyn Fn(Id) -> bool,
    moves: &Moves<'_>,
) -> binding::Result<Option<Broken>> {
    check_home(store, removed, moves, &mut BTreeSet::new())
}

fn check_home(
    store: &Store,
    removed: &dyn Fn(Id) -> bool,
    moves: &Moves<'_>,
    calls: &mut BTreeSet<UnmatchedCall>,
) -> binding::Result<Option<Broken>> {
    let lineage = moves.installed.old.header.lineage;
    let created = moves.created.keys().copied().collect();
    let moving = store.read(|s| s.moving_instances(lineage, &created))?;
    let version = |instance: Instance| (instance.plan, None);
    check_bindings(
        store,
        View::Home {
            moving: &moving,
            removed,
        },
        moves,
        version,
        calls,
    )
}

pub(super) fn require_generation_bindings(
    home: &Store,
    stores: &[&Store],
    heads: &BTreeMap<LineageId, PlanHash>,
    input: &UpgradeCheckInput<'_>,
) -> Result<()> {
    // The provider and consumer can live in distinct generation stores.
    let lineage = input.current.header.lineage;
    // A release moves no created instance.
    let created = BTreeSet::new();
    let mut moving = home.read(|s| s.moving_instances(lineage, &created))?;
    for store in stores {
        moving.extend(store.read(|s| s.moving_instances(lineage, &created))?);
    }
    let moves = Moves::installed(input.current, input.candidate);
    let check = |snapshot: Option<&binding::Snapshot<'_>>| {
        check_bindings(
            home,
            View::Cutover {
                snapshot,
                stores,
                moving: &moving,
            },
            &moves,
            // The stored hashes authenticate the edge in its physical store.
            // Publication changes the schema selected for an unpinned peer.
            |instance| {
                (
                    heads
                        .get(&instance.lineage)
                        .copied()
                        .unwrap_or(instance.plan),
                    None,
                )
            },
            &mut BTreeSet::new(),
        )
    };
    if let Some(broken) = check(None)? {
        return Err(Error::Rejected(broken.reason));
    }
    for store in stores {
        if let Some(broken) = store.read(|snapshot| check(Some(snapshot)))? {
            return Err(Error::Rejected(broken.reason));
        }
    }
    Ok(())
}

/// Checks a rehearsal against the instances present at the fork and the
/// executables selected by the branch's private installation history.
pub fn rehearsal_bindings_fit<'a>(
    space: &SpaceInstance,
    base: u64,
    removed: &[[u8; 32]],
    input: &UpgradeCheckInput<'_>,
    version: impl Fn(LineageId) -> Option<(PlanHash, Option<PrivatePlan<'a>>)>,
) -> binding::Result<bool> {
    Ok(broken_branch_binding(
        space,
        base,
        removed,
        input.current,
        input.candidate,
        version,
    )?
    .is_none())
}

pub(crate) fn broken_branch_binding<'a>(
    space: &SpaceInstance,
    base: u64,
    removed: &[[u8; 32]],
    old: &PlanSchema<'_>,
    new: &VerifiedPlan<'_>,
    version: impl Fn(LineageId) -> Option<(PlanHash, Option<PrivatePlan<'a>>)>,
) -> binding::Result<Option<UpgradeRejection>> {
    let broken = check_bindings(
        space.store(),
        View::Branch {
            space,
            base,
            removed,
        },
        &Moves::installed(old, new),
        |instance| version(instance.lineage).unwrap_or((instance.plan, None)),
        &mut BTreeSet::new(),
    )?;
    Ok(broken.map(|broken| broken.reason))
}

enum View<'a> {
    Home {
        removed: &'a dyn Fn(Id) -> bool,
        moving: &'a Moving,
    },
    Cutover {
        snapshot: Option<&'a binding::Snapshot<'a>>,
        moving: &'a Moving,
        stores: &'a [&'a Store],
    },
    Branch {
        space: &'a SpaceInstance,
        base: u64,
        removed: &'a [[u8; 32]],
    },
}

impl View<'_> {
    /// Whether this view no longer has a top-level instance. The store keeps the
    /// rows and the bindings of such an instance, because a branch from before the
    /// removal still shows it.
    fn removed(&self, id: Id) -> bool {
        match self {
            Self::Home { removed, .. } => removed(id),
            Self::Branch {
                space,
                base,
                removed,
            } => {
                removed.contains(id.as_bytes())
                    || space.removed_instance(id) && !space.instance_at(id, *base)
            }
            Self::Cutover { .. } => false,
        }
    }

    fn find<T>(
        &self,
        home: &binding::Snapshot<'_>,
        read: impl Fn(&binding::Snapshot<'_>) -> binding::Result<Option<T>>,
    ) -> binding::Result<Option<T>> {
        if let Self::Cutover {
            snapshot: Some(local),
            ..
        } = self
            && let Some(value) = read(local)?
        {
            return Ok(Some(value));
        }
        if let Some(value) = read(home)? {
            return Ok(Some(value));
        }
        if let Self::Cutover { stores, .. } = self {
            for store in *stores {
                if let Some(value) = store.read(&read)? {
                    return Ok(Some(value));
                }
            }
        }
        Ok(None)
    }
}

fn check_bindings<'a>(
    store: &Store,
    view: View<'_>,
    moves: &Moves<'_>,
    version: impl Fn(Instance) -> (PlanHash, Option<PrivatePlan<'a>>),
    calls: &mut BTreeSet<UnmatchedCall>,
) -> binding::Result<Option<Broken>> {
    let mut plans = BTreeMap::new();
    let mut delegates = BTreeMap::new();
    let lineage = moves.installed.old.header.lineage;
    let mut consumer = lineage;
    let mut created = Vec::new();
    let mut stays = None;
    let fits = store.read(|home| {
        // Authenticate a binding against the plan on its stored instance.
        // Compare the endpoints with the versions visible at the fork.
        let linked_plan = |instance: Instance| -> binding::Result<PlanHash> {
            if let View::Branch { base, .. } = &view {
                return Ok(home
                    .plan_before_move(instance.id, *base)?
                    .unwrap_or(instance.plan));
            }
            Ok(instance.plan)
        };
        let accepts = |edge: RetainedBinding| {
            consumer = edge.child.lineage;
            stays = (edge.child_linked && edge.consumer_moves.is_none())
                .then_some((edge.child.plan, edge.input));
            created = [edge.consumer_moves, edge.provider_moves]
                .into_iter()
                .flatten()
                .filter_map(|leaves| match leaves {
                    Leaves::Installed => None,
                    Leaves::Created(from) => Some(from),
                })
                .collect();
            let consumes = edge
                .consumer_moves
                .and_then(|leaves| moves.versions(leaves));
            let provides = edge
                .provider_moves
                .and_then(|leaves| moves.versions(leaves));
            let external = provides.is_none()
                && consumes.is_some()
                && matches!(edge.binding.source, Source::Instance(_))
                && view
                    .find(home, |s| s.external_instance(edge.provider))?
                    .is_some();
            for id in [edge.child.id, edge.provider] {
                if external && id == edge.provider {
                    continue;
                }
                if view.removed(id) {
                    // A surviving consumer still opens with the binding, but
                    // no value can pass through it without the provider.
                    return Ok(id == edge.child.id
                        || consumes.is_none_or(|v| keeps_slot(v.old, v.new, &edge)));
                }
                if let View::Branch { space, base, .. } = view
                    && !space.instance_at(id, base)
                {
                    match home.row_owned_at(id, base)? {
                        Some(true) => {}
                        Some(false) => return Ok(true),
                        None => return Ok(false),
                    }
                }
            }
            if consumes.is_some_and(|v| !input_fits(v.old, v.new, &edge)) {
                return Ok(false);
            }
            // This branch still has the consumer at its base. The main line
            // may have advanced its stored plan to one without this input.
            let historical = matches!(view, View::Branch { space, .. }
                if space.removed_instance(edge.child.id)
                    || !external && space.removed_instance(edge.provider));
            // The remote plan is checked at use. Do not look up its address
            // digest as a local endpoint or permit a stronger minimum.
            if let Some(Versions { old, new }) = consumes.filter(|_| external) {
                return Ok((historical || edge.child.plan == old.hash())
                    && handle_identity_fits(old, &edge)
                    && edge.binding.fields.is_empty()
                    && !edge.binding.allow_skip
                    && new.accepts_export(
                        new.inputs[&edge.input].ty,
                        old,
                        old.inputs[&edge.input].ty,
                    )
                    && retained_queries(old, new, edge.input));
            }
            let handle = matches!(edge.binding.source, Source::Instance(_) | Source::Verb(_));
            let peer = if consumes.is_some() && provides.is_some() {
                None
            } else if consumes.is_some()
                && (handle || matches!(edge.binding.source, Source::Reference(_)))
            {
                let Some((provider, linked)) = view.find(home, |s| {
                    if let View::Branch { base, .. } = view
                        && let Some(endpoint) = s.retired_endpoint(edge.provider, base)?
                    {
                        return Ok(Some(endpoint));
                    }
                    s.binding_endpoint(edge.provider)
                })?
                else {
                    return Ok(false);
                };
                Some(if linked {
                    (linked_plan(provider)?, None)
                } else {
                    version(provider)
                })
            } else if handle {
                Some(if edge.child_linked {
                    (linked_plan(edge.child)?, None)
                } else {
                    version(edge.child)
                })
            } else {
                None
            };
            // Signature and collection numbers belong to the authenticated
            // consumer. Its selected executable can intern those types anew.
            if handle && !historical {
                let hash = edge.child.plan;
                let stored;
                let schema = if let Some(v) = consumes.filter(|v| v.old.hash() == hash) {
                    v.old
                } else {
                    if !load_plan(store, home, &view, hash, None, &mut plans)? {
                        stays = None;
                        return Ok(false);
                    }
                    stored = plans[&hash].schema();
                    &stored
                };
                if !handle_identity_fits(schema, &edge) {
                    return Ok(false);
                }
            }
            let installed;
            let other: &PlanSchema<'_> = if let Some((hash, bytes)) = peer {
                if !load_plan(store, home, &view, hash, bytes, &mut plans)? {
                    return Ok(false);
                }
                installed = plans[&hash].schema();
                &installed
            } else {
                // Without a peer, the end that does not move is not compared.
                moves.installed.new
            };
            let reader: &PlanSchema<'_> = consumes.map_or(other, |v| v.new);
            let provider: &PlanSchema<'_> = provides.map_or(other, |v| v.new);
            if handle {
                let bound: &PlanSchema<'_> = match provides {
                    Some(v) => v.old,
                    None => provider,
                };
                if !edge.binding.fields.is_empty() || edge.binding.allow_skip {
                    return Ok(false);
                }
                let mut chain = Vec::new();
                let mut ends = false;
                if matches!(edge.binding.source, Source::Instance(_)) {
                    // Read the authenticated links from the same snapshot as
                    // the binding. IDs on either side of a link are local.
                    let mut seen = BTreeSet::new();
                    let mut owner = edge.provider;
                    let mut delegate = provider.interface.delegate;
                    while let Some(input) = delegate {
                        // An input can lead into another space, back to a wrapper, or
                        // to an instance that not everyone may know of. Reads check
                        // what is there. The minimum that the wrapper declares for
                        // the input holds wherever it leads.
                        ends = true;
                        if seen.len() >= 16 || !seen.insert(owner) {
                            break;
                        }
                        let Some(next) = view.find(home, |s| {
                            let Some(child) = s.instance(owner)? else {
                                return Ok(None);
                            };
                            let bindings = s.authenticated_bindings(child)?;
                            let Some(Source::Instance(link)) =
                                bindings.get(&input).map(|b| &b.source)
                            else {
                                return Ok(None);
                            };
                            Ok((link.label == 0).then_some(Id::from_bytes(link.instance)))
                        })?
                        else {
                            break;
                        };
                        if seen.contains(&next) || view.removed(next) {
                            break;
                        }
                        let Some((installed, linked)) =
                            view.find(home, |s| s.binding_endpoint(next))?
                        else {
                            break;
                        };
                        ends = false;
                        owner = next;
                        if linked && let Some(&v) = moves.created.get(&installed.plan) {
                            chain.push(Link::Moves(v));
                            delegate = v.new.interface.delegate;
                            continue;
                        }
                        let (hash, private) = if linked {
                            (linked_plan(installed)?, None)
                        } else {
                            version(installed)
                        };
                        if !load_plan(store, home, &view, hash, private, &mut delegates)? {
                            return Ok(false);
                        }
                        chain.push(Link::Stays(hash));
                        delegate = delegates[&hash].schema().interface.delegate;
                    }
                }
                let stays = chain
                    .iter()
                    .map(|link| match link {
                        Link::Moves(_) => None,
                        Link::Stays(hash) => Some(delegates[hash].schema()),
                    })
                    .collect::<Vec<_>>();
                let inherited = chain
                    .iter()
                    .zip(&stays)
                    .filter_map(|(link, stays)| match (link, stays) {
                        (Link::Moves(v), _) => {
                            let new: &PlanSchema<'_> = v.new;
                            Some((v.old, new))
                        }
                        (_, Some(plan)) => Some((plan, plan)),
                        _ => None,
                    })
                    .collect::<Vec<_>>();
                return Ok(handle_fits(
                    reader, provider, bound, &edge, &inherited, ends, calls,
                ));
            }
            if consumes.is_some()
                && let Source::Reference(link) = &edge.binding.source
                && !reference_fits(reader, provider, &edge, link)
            {
                return Ok(false);
            }
            Ok(provides.is_none_or(|v| provider_fits(v.old, v.new, &edge)))
        };
        match view {
            View::Cutover {
                snapshot, moving, ..
            } => snapshot
                .unwrap_or(home)
                .generation_bindings_fit(moving, accepts),
            View::Branch { space, base, .. } => home.branch_bindings_fit(
                lineage,
                base,
                |id, input| {
                    (space.instance_at(id, base) && !view.removed(id))
                        .then(|| space.prior_binding_batch(id, input, base))
                        .flatten()
                },
                accepts,
            ),
            View::Home { moving, .. } => home.generation_bindings_fit(moving, accepts),
        }
    })?;
    Ok((!fits).then_some(Broken {
        reason: UpgradeRejection::ConsumerContractBroken(consumer),
        created,
        stays,
    }))
}

/// One instance in the chain that supplies an inherited member.
enum Link<'a> {
    Stays(PlanHash),
    Moves(Versions<'a>),
}

fn provider_fits(old: &PlanSchema<'_>, new: &VerifiedPlan<'_>, edge: &RetainedBinding) -> bool {
    match &edge.binding.source {
        Source::Reference(link) => {
            let id = RelationId(link.relation);
            let Some((a, b)) = old.relations.get(&id).zip(new.relations.get(&id)) else {
                return false;
            };
            // The rows of a list stay in the partitions of its old scope.
            if a.scope != b.scope {
                return false;
            }
            std::iter::once(&link.field)
                .chain(edge.binding.fields.values())
                .all(|&f| {
                    let field = FieldId(f);
                    let scope = own_scope(new, id, field);
                    a.fields
                        .get(&field)
                        .zip(b.fields.get(&field))
                        .is_some_and(|(x, y)| {
                            x.storage == y.storage && field_fits(old, &x.ty, new, &y.ty)
                        })
                        // A link gives every reader one value, so it cannot follow a
                        // field that gets a value for each of them. A link to a field
                        // that already had them does not stop other updates.
                        && (scope.is_none() || scope == own_scope(old, id, field))
                })
        }
        Source::Query { query_id, .. } => {
            let id = QueryId(*query_id);
            let columns = edge.binding.fields.values().copied().map(FieldId).collect();
            // The reader's own plan has the parameters of the query, also those that
            // the core binds.
            let parameters = old.queries.get(&id).zip(new.queries.get(&id));
            parameters.is_some_and(|(a, b)| same_parameters(old, &a.parameters, new, &b.parameters))
                && query_fits(old, id, new, id, &columns)
                && old
                    .interface
                    .queries
                    .iter()
                    .filter(|(_, q)| q.query == id)
                    .all(|(key, _)| {
                        new.interface
                            .queries
                            .get(key)
                            .is_some_and(|q| q.query == id)
                    })
        }
        Source::Value(_) | Source::Verb(_) | Source::Instance(_) => true,
    }
}

// Load the declarations of the requested executable and its named imports. A
// linked child can retain an older plan even when both endpoints share a
// lineage. The other end of a binding can be a plan that this build refuses
// to run, and its declarations still bind this upgrade.
fn load_plan(
    store: &Store,
    home: &binding::Snapshot<'_>,
    view: &View<'_>,
    root: PlanHash,
    private: Option<PrivatePlan<'_>>,
    plans: &mut BTreeMap<PlanHash, StoredPlan>,
) -> binding::Result<bool> {
    if plans.contains_key(&root) {
        return Ok(true);
    }
    if let Some(private) = private
        && !private.imports.is_empty()
    {
        let mut imports = Vec::with_capacity(private.imports.len());
        for import in private.imports {
            let hash = PlanHash(content_hash(&import.value));
            let checked = imports.iter().collect::<Vec<_>>();
            let Ok(plan) = StoredPlan::read(&import.value, hash, &checked) else {
                return Ok(false);
            };
            imports.push(plan);
        }
        let imports = imports.iter().collect::<Vec<_>>();
        let Ok(plan) = StoredPlan::read(private.root, root, &imports) else {
            return Ok(false);
        };
        plans.insert(root, plan);
        return Ok(true);
    }
    let mut stack = vec![(root, None::<Vec<u8>>)];
    while let Some((hash, pending)) = stack.pop() {
        if plans.contains_key(&hash) {
            continue;
        }
        if let Some(bytes) = pending {
            let imports = plans.values().collect::<Vec<_>>();
            let Ok(plan) = StoredPlan::read(&bytes, hash, &imports) else {
                return Ok(false);
            };
            plans.insert(hash, plan);
        } else {
            let bytes = if let Some(private) = private.filter(|_| hash == root) {
                private.root.to_vec()
            } else if let Some(bytes) = view.find(home, |s| s.plan_bytes(hash))? {
                bytes
            } else if let Some(bytes) =
                crate::space_instance::following::release_bytes(store, hash)?
            {
                bytes
            } else {
                return Ok(false);
            };
            let Ok(plan) = decode_executable(&bytes) else {
                return Ok(false);
            };
            if executable_hash(&plan).ok() != Some(hash) {
                return Ok(false);
            }
            stack.push((hash, Some(bytes)));
            for sub in plan.sub_plans.values() {
                if let SubPlanTarget::Plan { hash } = sub.target {
                    stack.push((hash, None));
                }
            }
        }
    }
    Ok(true)
}

/// Returns the scope of a field that has another one than its row.
fn own_scope(plan: &PlanSchema<'_>, relation: RelationId, field: FieldId) -> Option<Scope> {
    let column = FieldUse { relation, field };
    plan.interface.field_scopes.get(&column).copied()
}

/// Compares two stored fields.
fn field_fits(old: &PlanSchema<'_>, a: &FieldType, new: &PlanSchema<'_>, b: &FieldType) -> bool {
    let (a, b) = (a.held(&old.types), b.held(&new.types));
    a.optional == b.optional && old.accepts_export(a.ty, new, b.ty)
}

fn referenced_row(ty: &TypeDef) -> Option<(TypeId, Option<FieldId>, bool)> {
    let TypeDef::Reference { kind } = ty else {
        return None;
    };
    match *kind {
        RefKind::RowRef { row_type } => Some((row_type, None, false)),
        RefKind::FieldRef { row_type, field } => Some((row_type, Some(field), false)),
        RefKind::Writable { row_type, field } => Some((row_type, Some(field), true)),
        _ => None,
    }
}

// A consumer can change an unused column's declaration. Only the provider
// establishes the type of the value when the consumer starts using it again.
fn reference_fits(
    reader: &PlanSchema<'_>,
    provider: &PlanSchema<'_>,
    edge: &RetainedBinding,
    link: &commonfabric_core_store::instances::Link,
) -> bool {
    let slot = &reader.inputs[&edge.input];
    let InputKind::Reference { reads, writes } = &slot.kind else {
        return false;
    };
    let Some((row, direct, writable)) = referenced_row(&reader.types[slot.ty.0 as usize]) else {
        return false;
    };
    let TypeDef::Row { fields } = &reader.types[row.0 as usize] else {
        return false;
    };
    let Some(relation) = provider.relations.get(&RelationId(link.relation)) else {
        return false;
    };
    reads.union(writes).chain(direct.as_ref()).all(|id| {
        let Some(&column) = edge.binding.fields.get(&id.0) else {
            return false;
        };
        if direct == Some(*id) && column != link.field {
            return false;
        }
        fields
            .get(id)
            .zip(relation.fields.get(&FieldId(column)))
            .is_some_and(|(local, actual)| {
                let local = local.held(&reader.types);
                let actual = actual.ty.held(&provider.types);
                accepts_field(reader, &local, provider, &actual)
                    && (!(writable || writes.contains(id))
                        || accepts_field(provider, &actual, reader, &local))
            })
    })
}

// An external provider cannot participate in this upgrade. The two
// declarations must still accept the same named arguments and results.
fn retained_queries(old: &PlanSchema<'_>, new: &VerifiedPlan<'_>, input: InputId) -> bool {
    let contract = |plan: &PlanSchema<'_>| {
        let ty = plan.inputs[&input].ty;
        let ty = match plan.types[ty.0 as usize] {
            TypeDef::Optional { value } => value,
            _ => ty,
        };
        if let TypeDef::Reference {
            kind: RefKind::Instance { interface },
        } = plan.types[ty.0 as usize]
        {
            Some(interface)
        } else {
            None
        }
    };
    let Some(before) = contract(old).and_then(|id| old.interface.requires.get(&id)) else {
        return true;
    };
    let Some(after) = contract(new).and_then(|id| new.interface.requires.get(&id)) else {
        return !before.has_member_queries();
    };
    before.queries.values().all(|query| {
        matches!(old.types[query.row_type.0 as usize], TypeDef::Row { .. })
            || after.queries.values().any(|next| {
                old.inherits_query(query, new, next) && new.inherits_query(next, old, query)
            })
    })
}

fn input_fits(old: &PlanSchema<'_>, new: &VerifiedPlan<'_>, edge: &RetainedBinding) -> bool {
    let Some((a, b)) = old.inputs.get(&edge.input).zip(new.inputs.get(&edge.input)) else {
        return false;
    };
    let binding = &edge.binding;
    let before = &old.types[a.ty.0 as usize];
    let after = &new.types[b.ty.0 as usize];
    match &binding.source {
        Source::Reference(_) => {
            crate::space_instance::compatible(new, b, binding)
                && referenced_row(before)
                    .zip(referenced_row(after))
                    .is_some_and(|((_, previous, was_writable), (_, current, writable))| {
                        previous == current && was_writable == writable
                    })
        }
        Source::Query { .. } => {
            let (InputKind::Query { parameters: x }, InputKind::Query { parameters: y }) =
                (&a.kind, &b.kind)
            else {
                return false;
            };
            same_parameters(old, x, new, y)
                && crate::space_instance::compatible(new, b, binding)
                && old.accepts_export(a.ty, new, b.ty)
        }
        // `handle_fits` compares the new type with what is bound, which can give
        // more than the old type asked for.
        Source::Instance(_) | Source::Verb(_) => {
            // Both plans can add a column to a list they share. The
            // relation that holds their rows must stay the same.
            if edge.child_linked
                && let Some((from, to)) = passed_list(old, a.ty).zip(passed_list(new, b.ty))
            {
                return from == to;
            }
            matches!(before, TypeDef::Optional { .. }) == matches!(after, TypeDef::Optional { .. })
                && handle_kind(old, edge.input)
                    .zip(handle_kind(new, edge.input))
                    .is_some_and(|(x, y)| std::mem::discriminant(x) == std::mem::discriminant(y))
        }
        Source::Value(_) => true,
    }
}

/// The relation of an input that takes a list of another instance.
pub(crate) fn passed_list(plan: &ExecutablePlan, ty: TypeId) -> Option<RelationId> {
    let ty = match plan.types[ty.0 as usize] {
        TypeDef::Optional { value } => value,
        _ => ty,
    };
    let TypeDef::Reference {
        kind: RefKind::Collection { row_type },
    } = plan.types[ty.0 as usize]
    else {
        return None;
    };
    let mut relations = plan.relations.iter();
    relations
        .find(|(_, r)| r.row_type == row_type)
        .map(|(&id, _)| id)
}

/// A consumer can drop the input of a removed provider. If it keeps the
/// input, the binding still needs a slot of its kind.
fn keeps_slot(old: &PlanSchema<'_>, new: &VerifiedPlan<'_>, edge: &RetainedBinding) -> bool {
    let Some(input) = new.inputs.get(&edge.input) else {
        return true;
    };
    if matches!(edge.binding.source, Source::Instance(_) | Source::Verb(_)) {
        return matches!(
            (handle_kind(old, edge.input), handle_kind(new, edge.input)),
            (
                Some(RefKind::Instance { .. }),
                Some(RefKind::Instance { .. })
            ) | (Some(RefKind::Verb { .. }), Some(RefKind::Verb { .. }))
                | (
                    Some(RefKind::Collection { .. }),
                    Some(RefKind::Collection { .. })
                )
        );
    }
    crate::space_instance::compatible(new, input, &edge.binding)
}

fn handle_kind(plan: &ExecutablePlan, input: InputId) -> Option<&RefKind> {
    let slot = plan.inputs.get(&input)?;
    let ty = match plan.types[slot.ty.0 as usize] {
        TypeDef::Optional { value } => value,
        _ => slot.ty,
    };
    match &plan.types[ty.0 as usize] {
        TypeDef::Reference { kind } => Some(kind),
        _ => None,
    }
}

fn handle_identity_fits(stored: &PlanSchema<'_>, edge: &RetainedBinding) -> bool {
    let Some(kind) = handle_kind(stored, edge.input) else {
        return false;
    };
    match (&edge.binding.source, kind) {
        (Source::Instance(t), RefKind::Instance { interface }) => t.interface == interface.0,
        (Source::Instance(t), RefKind::Collection { row_type }) => t.interface == row_type.0,
        (Source::Verb(v), RefKind::Verb { signature }) => v.target.interface == signature.0,
        _ => false,
    }
}

/// Checks a handle against `provider` and the plans that it passes on, in their order.
/// `ends` states that nobody can follow the input of the last one here.
fn handle_fits(
    reader: &PlanSchema<'_>,
    provider: &PlanSchema<'_>,
    bound: &PlanSchema<'_>,
    edge: &RetainedBinding,
    // The plan of each instance in the chain before and after the upgrade.
    inherited: &[(&PlanSchema<'_>, &PlanSchema<'_>)],
    ends: bool,
    calls: &mut BTreeSet<UnmatchedCall>,
) -> bool {
    let Some(kind) = handle_kind(reader, edge.input) else {
        return false;
    };
    let id = match (&edge.binding.source, kind) {
        (Source::Verb(v), RefKind::Verb { signature }) => {
            let TypeDef::Signature { parameters, result } = &reader.types[signature.0 as usize]
            else {
                return false;
            };
            let id = HandlerId(v.handler);
            let Some((h, received)) = provider
                .handlers
                .get(&id)
                .zip(Arguments::received(provider, id))
            else {
                return false;
            };
            return keeps_arguments(
                reader,
                Arguments::unnamed(parameters[0]),
                provider,
                received,
            ) && reader.accepts_export(*result, provider, h.result)
                && verb_fits(bound, provider, v);
        }
        (Source::Instance(t), RefKind::Collection { row_type }) => {
            if t.label != 0 {
                return false;
            }
            if !edge.child_linked {
                return reader.hash() == provider.hash();
            }
            // Linked children keep their own executable and address the
            // parent's collection by the shared relation and column IDs.
            let Some((id, expected)) = reader
                .relations
                .iter()
                .find(|(_, r)| r.row_type == *row_type)
            else {
                return false;
            };
            let Some(actual) = provider.relations.get(id) else {
                return false;
            };
            return expected.scope == Scope::PerSpace
                && actual.scope == expected.scope
                && expected.kind == actual.kind
                // The child does not see a field that only the list has. A
                // required one needs a default (LIFE-12).
                && actual.fields.iter().all(|(field, column)| {
                    expected.fields.contains_key(field)
                        || column.ty.optional
                        || column.default.is_some()
                })
                && expected.fields.iter().all(|(&field, declared)| {
                    // The child reads the field in the scope of its own plan. A
                    // child whose plan already differs does not stop other updates.
                    let scope = own_scope(provider, *id, field);
                    actual.fields.get(&field).is_some_and(|column| {
                        let wanted = declared.ty.held(&reader.types);
                        let given = column.ty.held(&provider.types);
                        declared.storage == column.storage
                            && accepts_field(reader, &wanted, provider, &given)
                            && accepts_field(provider, &given, reader, &wanted)
                    }) && (scope == own_scope(reader, *id, field)
                        || scope == own_scope(bound, *id, field))
                });
        }
        // The number of the contract belongs to the plan that made the binding.
        (Source::Instance(_), RefKind::Instance { interface }) => interface,
        _ => return false,
    };
    let id = *id;
    let Some(minimum) = reader.interface.requires.get(&id) else {
        return false;
    };
    // A local declaration reserves its name across kinds. Compare stable
    // column, handler and query numbers only within the declaring plan.
    let mut remaining = minimum.clone();
    let mut current = provider;
    let mut prior = bound;
    for &(old, new) in inherited {
        let local = take_declared(&mut remaining, prior, current);
        if !minimum_fits(reader, current, prior, id, &local, calls) {
            return false;
        }
        prior = old;
        current = new;
    }
    if !ends {
        return minimum_fits(reader, current, prior, id, &remaining, calls);
    }
    let local = take_declared(&mut remaining, prior, current);
    minimum_fits(reader, current, prior, id, &local, calls)
        && reader.accepts_inherited(&remaining, current)
}

/// Moves the members that either version of a wrapper declares itself out of a contract.
fn take_declared(
    remaining: &mut MinimumInterface,
    prior: &PlanSchema<'_>,
    current: &PlanSchema<'_>,
) -> MinimumInterface {
    let owns = |name: &ExportName| {
        prior.interface.declares_member(name) || current.interface.declares_member(name)
    };
    let mut local = remaining.clone();
    local.outputs.retain(|_, f| owns(&f.name));
    local.verbs.retain(|_, v| owns(&v.name));
    local.queries.retain(|_, q| owns(&q.name));
    remaining
        .outputs
        .retain(|k, _| !local.outputs.contains_key(k));
    remaining.verbs.retain(|k, _| !local.verbs.contains_key(k));
    remaining
        .queries
        .retain(|k, _| !local.queries.contains_key(k));
    local
}

fn minimum_fits(
    reader: &PlanSchema<'_>,
    provider: &PlanSchema<'_>,
    bound: &PlanSchema<'_>,
    interface: InterfaceId,
    minimum: &MinimumInterface,
    calls: &mut BTreeSet<UnmatchedCall>,
) -> bool {
    if !reader.accepts_minimum(minimum, provider) {
        return false;
    }
    let mut contract = ConsumerContract {
        consumer: reader.header.lineage,
        bound,
        verbs: Default::default(),
        views: Default::default(),
        read: Default::default(),
        queries: Default::default(),
    };
    let retain_columns =
        |contract: &mut ConsumerContract<'_>,
         name: &ExportName,
         result: &commonfabric_core_verify::MemberResult| {
            let view = result.view;
            let Some(previous) = bound.interface.outputs.get(&view) else {
                return false;
            };
            if !previous.name.accepts(name) {
                return false;
            }
            let columns = contract.views.entry(view).or_default();
            for (&key, field) in &provider.interface.outputs[&view].fields {
                if result.selects(field.field) {
                    if !previous
                        .fields
                        .get(&key)
                        .is_some_and(|old| field.name.accepts(&old.name))
                    {
                        return false;
                    }
                    columns.insert(key);
                    contract.read.insert((view, key));
                }
            }
            true
        };
    for field in minimum.outputs.values() {
        let optional = field.ty.held(&reader.types).optional;
        if let Some(shape) = reader.field_result(field, provider) {
            if optional
                && !bound
                    .interface
                    .outputs
                    .values()
                    .any(|o| o.name.accepts(&field.name))
            {
                continue;
            }
            if !retain_columns(&mut contract, &field.name, &shape) {
                return false;
            }
            continue;
        }
        let copies = reader.copies_field(field, provider);
        for (&view, output) in &bound.interface.outputs {
            if output.name.accepts(&field.name) {
                for (&column, f) in &output.fields {
                    if f.name.accepts(&field.name) {
                        contract.views.entry(view).or_default().insert(column);
                        // A column that is copied whole can lack its value
                        // only for a reader that expects this.
                        let next = provider.interface.outputs.get(&view);
                        let next = next.and_then(|output| output.fields.get(&column));
                        if copies && (optional || next.is_some_and(|f| !f.ty.optional)) {
                            contract.read.insert((view, column));
                        }
                    }
                }
            }
        }
    }
    for (&id, verb) in &minimum.verbs {
        let Some((&key, _)) = bound
            .interface
            .verbs
            .iter()
            .find(|(_, v)| v.name.accepts(&verb.name))
        else {
            return false;
        };
        let Some(v) = provider.interface.verbs.get(&key) else {
            return false;
        };
        // The provider can then take less or give more than it did, since only
        // what this reader sends and expects counts.
        let sent = Arguments::required(reader, interface, id);
        let received = Arguments::exported(provider, key);
        let Some((sent, received)) = sent.zip(received) else {
            return false;
        };
        if !keeps_arguments(reader, sent, provider, received)
            || !reader.accepts_export(verb.result, provider, v.result)
            || !same_callers(bound, provider, key)
        {
            return false;
        }
        if !accepts_arguments(reader, sent, provider, received) {
            calls.insert(UnmatchedCall {
                caller: reader.header.lineage,
                provider: provider.header.lineage,
                verb: verb.name.current.clone(),
            });
        }
    }
    for query in minimum.queries.values() {
        if let Some(binding) = reader.member_query(query, provider) {
            if !retain_columns(&mut contract, &query.name, &binding.result) {
                return false;
            }
            continue;
        }
        // Instance contracts include a mount point with no required columns.
        // Only the provider knows how its web view binds state inputs.
        let mount = query.name.current.index_key() == b"[UI]"
            && query.parameters.is_empty()
            && matches!(&reader.types[query.row_type.0 as usize], TypeDef::Row { fields } if fields.is_empty());
        let Some((&key, _)) = bound
            .interface
            .queries
            .iter()
            .find(|(_, q)| q.name.accepts(&query.name))
        else {
            if mount {
                continue;
            }
            return false;
        };
        let Some(q) = provider.interface.queries.get(&key) else {
            return false;
        };
        let parameters = &provider.queries[&q.query].parameters;
        if mount {
            if parameters
                .iter()
                .any(|p| p.source == ParameterSource::Caller)
            {
                return false;
            }
        } else if !same_parameters(reader, &query.parameters, provider, parameters) {
            return false;
        }
        let (TypeDef::Row { fields }, TypeDef::Row { fields: actual }) = (
            &reader.types[query.row_type.0 as usize],
            &provider.types[q.row_type.0 as usize],
        ) else {
            return false;
        };
        if !fields.iter().all(|(id, f)| {
            actual
                .get(id)
                .is_some_and(|a| accepts_field(reader, f, provider, a))
        }) {
            return false;
        }
        contract
            .queries
            .insert(key, fields.keys().copied().collect());
    }
    contract.accepts(provider)
}

fn verb_fits(old: &PlanSchema<'_>, new: &PlanSchema<'_>, v: &VerbSource) -> bool {
    let id = HandlerId(v.handler);
    let Some((a, b)) = old.handlers.get(&id).zip(new.handlers.get(&id)) else {
        return false;
    };
    let captures = |plan: &ExecutablePlan| {
        plan.interface
            .verb_captures
            .values()
            .flat_map(|map| map.values())
            .any(|capture| capture.handler == id && capture.input.0 == v.captured_input)
    };
    let contract = ConsumerContract {
        consumer: old.header.lineage,
        bound: old,
        verbs: a.exported_verb.into_iter().collect(),
        views: Default::default(),
        read: Default::default(),
        queries: Default::default(),
    };
    contract.accepts(new)
        && Arguments::received(old, id)
            .zip(Arguments::received(new, id))
            .is_some_and(|(sent, received)| keeps_arguments(old, sent, new, received))
        && old.accepts_export(a.result, new, b.result)
        && a.bound == b.bound
        && a.exported_verb == b.exported_verb
        && new.relations.contains_key(&RelationId(v.relation))
        && (!a.bound
            || (captures(old)
                && captures(new)
                && a.state == b.state
                // The handler reads the captured row from its own space.
                && old
                    .inputs
                    .get(&InputId(v.captured_input))
                    .zip(new.inputs.get(&InputId(v.captured_input)))
                    .is_some_and(|(input, next)| old.keeps_stored(input.ty, new, next.ty))))
        && old.interface.owner_handlers.contains(&id) == new.interface.owner_handlers.contains(&id)
        && old.interface.sender_handlers.contains(&id)
            == new.interface.sender_handlers.contains(&id)
}
