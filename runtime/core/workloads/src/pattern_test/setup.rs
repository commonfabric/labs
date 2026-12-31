//! Genesis, signed grants, and installation in a fresh test-owned store.

use super::*;

use commonfabric_core_identity::{SigningKey, derive_child_seed, verify_signature};
use commonfabric_core_kernel::{
    Label,
    trusted::{Evidence, SessionCrypto, Values},
};
use commonfabric_core_store::{
    binding::{SourceFiles, SourcePlan},
    instances::{Binding, Labeled, Source},
    labels::LabelStore,
    schema::{Value as Stored, outcome::Disposition},
};
use commonfabric_core_verify::upgrade::{LockScope, LockSnapshot};
use space::{
    CompiledSave, Genesis, Review, ReviewSurface, SaveCondition, SaveRequest, SaveResult,
    SignedReview, SpaceInstance, SpaceVerb, Subject,
};

#[path = "memory.rs"]
mod memory;

enum Setup {
    Standalone(Box<SpaceInstance>),
    Sequenced(Box<Store>),
}

impl Setup {
    /// Records the class of a label that a first value or row has.
    fn class(&mut self, label: Label) -> Result<u32> {
        match self {
            Self::Standalone(space) => space.admin_class(label).map_err(debug),
            Self::Sequenced(store) => LabelStore::open(store)
                .map_err(debug)?
                .write(store, |tx| tx.intern_class(label))
                .map_err(debug),
        }
    }
}

/// The label of what the installer gives for a place: the readers that it
/// declares through the acting person (LABEL-130).
fn installed_label(
    plan: &ExecutablePlan,
    (relation, field): (RelationId, Option<FieldId>),
    installer: &str,
    bindings: &Map<InputId, Binding>,
) -> Result<Label> {
    let mut label = Label::default();
    for policy in plan.stored_readers(relation, field) {
        let role = |input| match bindings.get(&input).map(|binding| &binding.source) {
            Some(Source::Value(value)) => execution::role_members(&value.value),
            None => {
                let id = plan.inputs[&input].default.ok_or("missing role value")?;
                let Constant::Value { ty, value } = &plan.constants[id.0 as usize] else {
                    return Err("expected a role value".into());
                };
                let public = LabelDictionary::new().public();
                let datum = commonfabric_core_exec::eval::constant_datum(value, &public);
                let stored = client::encode_field(plan, *ty, &datum).map_err(debug)?;
                execution::role_members(&stored)
            }
            _ => Err("missing role value".into()),
        };
        let readers = execution::dynamic_readers(&plan.policies[&policy], installer, role)?;
        let readers = readers.into_iter().flat_map(|label| label.confidentiality);
        label.confidentiality.extend(readers);
    }
    Ok(label)
}

pub(super) struct Actor {
    role: Role,
    pub key: SigningKey,
    pub session: space::Session,
}

impl Actor {
    pub(super) fn new(seed: &[u8; 32], name: &str, role: Role) -> Self {
        let key = SigningKey::from_seed(&derive_child_seed(seed, name));
        let digest = key.did().digest();
        Self {
            role,
            key,
            session: space::Session {
                principal: space::PrincipalId(digest),
                session_signing_key: digest,
                acts_for: false,
            },
        }
    }

    fn grant(
        &self,
        space: &mut SpaceInstance,
        target: space::PrincipalId,
        role: space::Role,
    ) -> Result<()> {
        let verb = SpaceVerb::Grant(Subject::Principal(target), role);
        let space_id = space.space_id();
        let nonce = space
            .reviews()
            .issue_nonce(
                space_id,
                verb.id(),
                self.session.principal,
                false,
                START,
                60000,
            )
            .map_err(debug)?
            .nonce;
        let review = Review {
            space_id,
            verb_id: verb.id(),
            args_digest: verb.args_digest(),
            nonce,
            gesture_time_ms: START,
            surface: ReviewSurface::Terminal,
        };
        let bytes = commonfabric_core_identity::cose::to_be_signed(
            &space::space_review_signing_bytes(&review),
        );
        let signature = self
            .key
            .try_sign_deterministic(&bytes)
            .map_err(debug)?
            .to_vec();
        let key = self.key.public_key().to_vec();
        let receipt = space
            .invoke(
                self,
                self.session,
                &nonce,
                verb,
                Some(&SignedReview {
                    review,
                    key,
                    signature,
                }),
                START,
            )
            .map_err(debug)?;
        if !matches!(receipt.disposition, Disposition::Committed { .. })
            || space.role(target) != Some(role)
        {
            return Err(format!("grant failed: {:?}", receipt.disposition));
        }
        Ok(())
    }
}

// The reserved review protocol checks the signature over fixed-width fields.
impl SessionCrypto for Actor {
    fn verify_principal(
        &self,
        key: &[u8; 32],
        public_key: &[u8],
        bytes: &[u8],
        signature: &[u8],
    ) -> bool {
        *key == self.key.did().digest()
            && public_key == self.key.public_key()
            && verify_signature(self.key.public_key(), bytes, signature).is_ok()
    }
    fn decode(&self, payload: &str) -> Option<Evidence> {
        serde_json::from_str(payload).ok()
    }
    fn disclosure_digest(&self, values: &Values) -> String {
        let pairs = values.iter().collect::<Vec<_>>();
        let bytes = serde_json::to_vec(&pairs).expect("string pairs serialize");
        commonfabric_core_exec::cfc::review_hex(&content_hash(&bytes))
    }
}

// Creation slots carry the same DID that the evaluator exposes as viewer.
fn session_identities(actors: &[Actor], sessions: &[usize]) -> Vec<Json> {
    sessions
        .iter()
        .map(|&i| Json::String(actors[i].key.did().to_string()))
        .collect()
}

/// The space of a test before its instances exist.
pub(super) enum Origin<'a> {
    /// A new space, in memory or in a file.
    New {
        space_id: [u8; 32],
        /// Names the store in the identifiers of the rows that it makes.
        store_id: [u8; 32],
        path: Option<&'a Path>,
    },
    /// A space that a server's directory has created for the test's owner.
    Created { space_id: [u8; 32], path: &'a Path },
}

impl<'a> Origin<'a> {
    pub fn seeded(seed: &[u8; 32], path: Option<&'a Path>) -> Self {
        Self::New {
            space_id: derive_child_seed(seed, "space"),
            store_id: derive_child_seed(seed, "store"),
            path,
        }
    }

    fn space_id(&self) -> [u8; 32] {
        match self {
            Self::New { space_id, .. } | Self::Created { space_id, .. } => *space_id,
        }
    }

    fn open(&self, first_owner: space::PrincipalId) -> Result<(SpaceInstance, u32)> {
        let mut store = match self {
            Self::New { store_id, path, .. } => seeded_store(*path, store_id)?,
            Self::Created { path, .. } => Store::open(path).map_err(debug)?,
        };
        let public = LabelStore::open(&store)
            .map_err(debug)?
            .write(&mut store, |tx| tx.intern_class(Default::default()))
            .map_err(debug)?;
        let space = match self {
            Self::New { space_id, .. } => {
                let genesis = Genesis {
                    space_id: *space_id,
                    first_owner,
                    root_lineage: None,
                    created_at_ms: START,
                };
                SpaceInstance::create(store, genesis, true)
            }
            Self::Created { .. } => SpaceInstance::open(store, true),
        };
        Ok((space.map_err(debug)?, public))
    }
}

pub(super) fn open<'a>(
    plan: &'a TestPlan,
    test: &Test,
    seed: [u8; 32],
    origin: Origin<'_>,
) -> Result<Runner<'a>> {
    // A principal has one signing key and one grant, even across sessions.
    let mut principals = Map::new();
    let mut actors = vec![];
    let mut sessions = vec![];
    for (name, role) in &test.principals {
        let index = *principals.entry(name).or_insert_with(|| {
            actors.push(Actor::new(&seed, name, *role));
            actors.len() - 1
        });
        if actors[index].role != *role {
            return Err("conflicting roles for one principal".into());
        }
        sessions.push(index);
    }
    let owner = actors
        .iter()
        .position(|a| a.role == Role::Owner)
        .ok_or("missing owner")?;
    let founder = &actors[owner];
    let space_id = origin.space_id();
    let (mut space, public) = origin.open(founder.session.principal)?;
    for (i, actor) in actors.iter().enumerate() {
        let role = match actor.role {
            Role::Owner if i == owner => continue,
            Role::Owner => space::Role::Owner,
            Role::Writer => space::Role::Writer,
            Role::Reader => space::Role::Reader,
            Role::Sender => space::Role::Sender,
            Role::Stranger => continue,
        };
        founder.grant(&mut space, actor.session.principal, role)?;
    }
    let members = space
        .members(founder.session.principal)
        .map_err(debug)?
        .into_iter()
        .map(|m| space.store().members().entry(m.subject).map(Into::into))
        .collect::<Option<Vec<_>>>()
        .ok_or("missing member entry")?;
    // SpaceInstance::save verifies each plan in isolation. A linked root
    // needs its imports, so install the whole bundle through the sequencer.
    let mut space = if test
        .instances
        .iter()
        .any(|(path, _)| plan.patterns[path].plans.len() > 1)
    {
        Setup::Sequenced(Box::new(space.into_store().map_err(debug)?))
    } else {
        Setup::Standalone(Box::new(space))
    };
    let mut identities = session_identities(&actors, &sessions);
    let mut instances = vec![];
    let mut saved = std::collections::BTreeSet::new();
    let labels = LabelDictionary::new();
    for (index, (path, inputs)) in test.instances.iter().enumerate() {
        let source = &plan.patterns[path];
        let programs = source
            .plans
            .iter()
            .map(|a| decode_executable(&a.bytes).map_err(debug))
            .collect::<Result<Vec<_>>>()?;
        let root = programs.last().ok_or("missing pattern")?;
        let lineage = root.header.lineage;
        if saved.insert(lineage) {
            save(&mut space, founder.session, source, &programs)?;
        }
        let created_ids: Vec<[u8; 32]> = instances.iter().map(|i: &Instance| i.id).collect();
        let values = value::evaluate(
            inputs,
            &space_id,
            &created_ids,
            &mut |_, _| Err("inputs cannot read exports".into()),
            &mut identities,
        )?;
        let root_name = &source.plans.last().unwrap().root;
        let mut bindings = Map::new();
        let Shape::Record(input_shapes) = &source.inputs else {
            return Err("expected input record schema".into());
        };
        let event = derive_child_seed(&seed, &format!("instance/{index}"));
        let mut collections = Map::new();
        for (name, v) in values.as_object().ok_or("expected input record")? {
            let id =
                InputId(source.names[&ScopeName::Export][&format!("input:{root_name}.{name}")]);
            let slot = &root.inputs[&id];
            // DATA-43 allocates an empty member collection on the instance.
            // There is no scalar reference to encode at creation time.
            if matches!(
                root.types[slot.ty.0 as usize],
                TypeDef::Reference {
                    kind: commonfabric_core_ir::plan::RefKind::Members { .. }
                }
            ) && v.as_array().is_some_and(Vec::is_empty)
            {
                continue;
            }
            if v.is_null() && matches!(input_shapes[name], Shape::Optional(_)) {
                continue;
            }
            if let Some(&r) = source.names[&ScopeName::Relation].get(&format!("{root_name}.{name}"))
            {
                collections.insert(
                    id,
                    Collection::decode(
                        root,
                        RelationId(r),
                        &source.names[&ScopeName::Field(r)],
                        &input_shapes[name],
                        v,
                        &labels.public(),
                    )?,
                );
                continue;
            }
            let inner = match root.types[slot.ty.0 as usize] {
                TypeDef::Optional { value } => &root.types[value.0 as usize],
                ref other => other,
            };
            if let TypeDef::Reference {
                kind: commonfabric_core_ir::plan::RefKind::Instance { interface },
            } = inner
            {
                let bytes: [u8; 32] = serde_json::from_value(v.clone()).map_err(debug)?;
                let provider = instances
                    .iter()
                    .find(|i: &&Instance| i.id == bytes)
                    .ok_or("missing instance binding")?;
                bindings.insert(
                    id,
                    Binding {
                        source: Source::Instance(
                            commonfabric_core_store::instances::InstanceSource {
                                instance: bytes,
                                provider: provider.plan.verified().hash().0,
                                consumer: executable_hash(root).map_err(debug)?.0,
                                input: id.0,
                                interface: interface.0,
                                label: public,
                            },
                        ),
                        fields: Map::new(),
                        allow_skip: false,
                    },
                );
                continue;
            }
            let datum =
                value::input_datum(root, slot.ty, v, &labels.public(), input_shapes.get(name))?;
            let value = client::encode_field(root, slot.ty, &datum).map_err(debug)?;
            bindings.insert(
                id,
                Binding {
                    source: Source::Value(Labeled {
                        value,
                        label: public,
                    }),
                    fields: Map::new(),
                    allow_skip: false,
                },
            );
        }
        let installer = founder.key.did().to_string();
        let state = format!("{root_name}/PerSpace");
        if let Some(&state) = source.names[&ScopeName::Relation].get(&state) {
            for (name, &field) in &source.names[&ScopeName::Field(state)] {
                let place = (RelationId(state), Some(FieldId(field)));
                let input = &format!("input:{root_name}.{name}");
                let input = InputId(source.names[&ScopeName::Export][input]);
                if !bindings.contains_key(&input) {
                    continue;
                }
                let label = installed_label(root, place, &installer, &bindings)?;
                if !label.confidentiality.is_empty() {
                    let class = space.class(label)?;
                    match &mut bindings.get_mut(&input).unwrap().source {
                        Source::Value(value) => value.label = class,
                        Source::Instance(edge) => edge.label = class,
                        _ => return Err("expected a value or instance".into()),
                    }
                }
            }
        }
        for list in collections.values_mut() {
            let mut class = |field| {
                let place = (list.relation, field);
                let label = installed_label(root, place, &installer, &bindings)?;
                match label.confidentiality.as_slice() {
                    [] => Ok(public),
                    _ => space.class(label),
                }
            };
            list.existence = class(None)?;
            for (&field, label) in &mut list.fields {
                *label = class(Some(FieldId(field)))?;
            }
        }
        // A stored collection needs its rows in the creation transaction.
        // An absent optional has no storage tag for the scalar binding API.
        let sparse = root.inputs.iter().any(|(id, slot)| {
            matches!(root.types[slot.ty.0 as usize], TypeDef::Optional { .. })
                && !bindings.contains_key(id)
        });
        if (sparse || !collections.is_empty())
            && let Setup::Standalone(admin) = space
        {
            space = Setup::Sequenced(Box::new(admin.into_store().map_err(debug)?));
        }
        let position = index as u64 + 1;
        let instance_id = match &mut space {
            Setup::Sequenced(store) => memory::instantiate(
                store,
                founder.session.principal,
                root,
                Initial {
                    bindings,
                    collections,
                    public,
                },
                &event,
                position,
            )
            .map_err(debug)?,
            Setup::Standalone(space) => {
                // A caller cannot supply an input that reads another
                // instance's member, or the row that a handler captures.
                let derived = source.names[&ScopeName::Export]
                    .iter()
                    .filter(|&(path, id)| {
                        path.starts_with("member:")
                            || path.starts_with("capture:")
                                && root.inputs.get(&InputId(*id)).is_some_and(|input| {
                                    matches!(
                                        root.types[input.ty.0 as usize],
                                        TypeDef::Reference {
                                            kind: RefKind::RowRef { .. }
                                        }
                                    )
                                })
                    })
                    .map(|(_, &id)| InputId(id))
                    .collect();
                let view = space
                    .instantiate_resolved(
                        space::Creation {
                            session: founder.session,
                            lineage,
                            bindings: &bindings,
                            is_root: false,
                            now_ms: START,
                            operation: Some((&event, position)),
                        },
                        &derived,
                        None,
                        |_, _| Ok(None),
                    )
                    .map_err(|e| format!("instantiate: {e:?}"))?;
                for (&id, binding) in &bindings {
                    if matches!(binding.source, Source::Instance(_)) {
                        continue;
                    }
                    space
                        .bind(founder.session, view.instance_id, id, binding, START)
                        .map_err(|e| format!("bind: {e:?}"))?;
                }
                view.instance_id
            }
        };
        let mut installed = vec![];
        for (plan, a) in programs.iter().zip(&source.plans) {
            let imports = installed.iter().collect::<Vec<_>>();
            installed.push(
                InstalledPlan::install_with_imports(
                    &a.bytes,
                    executable_hash(plan).map_err(debug)?,
                    &imports,
                )
                .map_err(debug)?,
            );
        }
        instances.push(Instance {
            source,
            plan: std::rc::Rc::new(installed.pop().unwrap()),
            children: children::Children::new(source, installed)?,
            id: *instance_id.as_bytes(),
            creator: founder.key.did().as_str().into(),
            sessions: Map::new(),
            columns: Map::new(),
            rooms: Map::new(),
        });
    }
    let store = match space {
        Setup::Standalone(space) => space.into_store().map_err(debug)?,
        Setup::Sequenced(store) => *store,
    };
    let (store, effects) = effects::open(store, &instances, founder.session.principal)?;
    Ok(Runner {
        space_id,
        effects,
        rules: Default::default(),
        actors,
        members,
        session_principals: sessions,
        presence_leases: Map::new(),
        instances,
        store,
        labels,
        public,
        seed,
        time: START,
        staged: Map::new(),
        toggled: Map::new(),
        created: Map::new(),
    })
}

struct Initial {
    bindings: Map<InputId, Binding>,
    collections: Map<InputId, Collection>,
    public: u32,
}

// A top-level list of records is a relation. Its permanent field IDs come
// from the lock, independently of the spelling order of a supplied record.
struct Collection {
    relation: RelationId,
    rows: Vec<Map<u32, Stored>>,
    /// The label classes of the existence and of each field of a row.
    existence: u32,
    fields: Map<u32, u32>,
}

impl Collection {
    fn decode(
        plan: &ExecutablePlan,
        relation: RelationId,
        names: &Map<String, u32>,
        shape: &Shape,
        values: &Json,
        label: &TimedLabel,
    ) -> Result<Self> {
        let shape = match shape {
            Shape::Optional(t) => t.as_ref(),
            t => t,
        };
        let Shape::Array(item) = shape else {
            return Err("expected collection input".into());
        };
        let Shape::Record(fields) = &**item else {
            return Err("expected record elements".into());
        };
        let def = &plan.relations[&relation];
        if def.scope != Scope::PerSpace || def.owner_column.is_some() {
            return Err("expected an ordinary space collection".into());
        }
        let mut rows = vec![];
        for item in values.as_array().ok_or("expected an array")? {
            let mut data = Map::new();
            for (name, shape) in fields {
                let col = *names.get(name).ok_or("unknown collection field")?;
                let field = &def.fields[&FieldId(col)].ty;
                let value = item.get(name).unwrap_or(&Json::Null);
                if value.is_null() && field.optional {
                    continue;
                }
                let datum = value::input_datum(plan, field.ty, value, label, Some(shape))?;
                data.insert(
                    col,
                    client::encode_field(plan, field.ty, &datum).map_err(debug)?,
                );
            }
            rows.push(data);
        }
        Ok(Self {
            relation,
            rows,
            existence: 0,
            fields: def.fields.keys().map(|field| (field.0, 0)).collect(),
        })
    }
}

fn seeded_store(path: Option<&Path>, seed: &[u8; 32]) -> Result<Store> {
    // Set the test mint before genesis or any journal binds to the database.
    let store = match path {
        Some(path) => Store::open(path),
        None => Store::open_in_memory(),
    }
    .map_err(debug)?;
    connect(&store)?
        .execute("UPDATE meta SET v=?1 WHERE k='store_instance_id'", [seed])
        .map_err(debug)?;
    Ok(store)
}

/// Opens a second connection to a store.
fn connect(store: &Store) -> Result<rusqlite::Connection> {
    // Shared memory connections must use the same URI and VFS as the writer.
    rusqlite::Connection::open_with_flags_and_vfs(
        store.path(),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE | rusqlite::OpenFlags::SQLITE_OPEN_URI,
        "cf_store_observed",
    )
    .map_err(debug)
}

/// Returns what names a store in the identifiers of the rows that it makes.
pub(super) fn store_id(store: &Store) -> Result<[u8; 32]> {
    let query = "SELECT v FROM meta WHERE k='store_instance_id'";
    connect(store)?
        .query_row(query, [], |row| row.get(0))
        .map_err(debug)
}

fn save(
    space: &mut Setup,
    session: space::Session,
    p: &Pattern,
    programs: &[ExecutablePlan],
) -> Result<()> {
    let lineage = programs.last().unwrap().header.lineage;
    let mut entries = vec![];
    for (&kind, names) in &p.names {
        use ScopeName::*;
        let scope = match kind {
            Site => LockScope::Site,
            Field(id) => LockScope::Fields(RelationId(id)),
            Relation => LockScope::Relation,
            Handler => LockScope::Handler,
            View => LockScope::View,
            Template => LockScope::Template,
            Export => LockScope::Export,
            Policy => LockScope::Policy,
        };
        entries.extend(names.iter().map(|(k, &id)| (id, scope, Some(k.as_str()))));
    }
    let lock = LockSnapshot::new(lineage, entries, p.sites.clone()).map_err(debug)?;
    let files = SourceFiles {
        entry: p.entry.clone(),
        modules: p.modules.clone(),
        lock: p.lock.clone(),
    };
    let plans = p
        .plans
        .iter()
        .zip(programs)
        .map(|(a, plan)| {
            let (module, export) = a.root.split_once('#').ok_or("missing declaration")?;
            Ok(SourcePlan {
                plan,
                entry: if module == "entry" { &p.entry } else { module },
                export,
                debug: Some(&a.debug),
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let space = match space {
        Setup::Sequenced(store) => {
            return memory::save(store, session.principal, &plans, &files).map_err(debug);
        }
        Setup::Standalone(space) => space,
    };
    let request = SaveRequest {
        client_event_id: &lineage.0,
        expected_plan_hash: None,
        condition: SaveCondition::Absent,
        check: false,
        branch: None,
        now_ms: START,
    };
    let result = space
        .save(session, request, || {
            Ok(CompiledSave {
                plans: &plans,
                files: &files,
                compiler_version: "commonfabric-core-compiler",
                lock: &lock,
                previous_lock: None,
                recompiled: None,
                created: Default::default(),
                consumers: &[],
                diagnostics: vec![],
            })
        })
        .map_err(|e| format!("save: {e:?}"))?;
    if !matches!(result, SaveResult::Saved { .. }) {
        return Err(format!("save: {result:?}"));
    }
    Ok(())
}

#[test]
fn creation_slots_bind_opaque_principals_in_nested_records() {
    let actors = [
        Actor::new(&[1; 32], "Ada", Role::Owner),
        Actor::new(&[1; 32], "Ben", Role::Writer),
    ];
    let mut identities = session_identities(&actors, &[0, 0, 1]);
    let input = Expr::Record(Map::from([
        ("owner".into(), Expr::Slot(1)),
        (
            "access".into(),
            Expr::Record(Map::from([("editor".into(), Expr::Slot(2))])),
        ),
    ]));
    let values = value::evaluate(
        &input,
        &[0; 32],
        &[],
        &mut |_, _| unreachable!(),
        &mut identities,
    )
    .unwrap();
    let mut builder = crate::PlanBuilder::new(LineageId([1; 32]));
    let principal = builder.ty(TypeDef::Principal);
    let plan = builder.finish();
    for (v, actor) in [
        (&values["owner"], &actors[0]),
        (&values["access"]["editor"], &actors[1]),
    ] {
        let datum = value::datum(&plan, principal, v, &LabelDictionary::new().public()).unwrap();
        assert_eq!(
            *datum.value,
            Value::Principal(actor.key.did().as_str().into())
        );
    }
}
