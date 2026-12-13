//! Genesis, signed grants, and installation in a fresh test-owned store.

use super::*;

use commonfabric_core_identity::{SigningKey, derive_child_seed, verify_principal_signature};
use commonfabric_core_kernel::trusted::{Evidence, SessionCrypto, Values};
use commonfabric_core_store::{
    binding::{SourceFiles, SourcePlan},
    instances::{Binding, Labeled, Source},
    schema::outcome::Disposition,
};
use commonfabric_core_verify::upgrade::{LockScope, LockSnapshot};
use space::{
    CompiledSave, Genesis, Review, ReviewEvidence, ReviewSurface, SaveCondition, SaveRequest,
    SaveResult, SpaceInstance, SpaceVerb, Subject,
};

#[path = "memory.rs"]
mod memory;

enum Setup {
    Disk(Box<SpaceInstance>),
    Memory(Box<Store>),
}

pub(super) struct Actor {
    pub key: SigningKey,
    pub session: space::Session,
}

impl Actor {
    fn new(seed: &[u8; 32], name: &str) -> Self {
        let key = SigningKey::from_seed(&derive_child_seed(seed, name));
        let digest = key.did().digest();
        Self {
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
        space: &mut Setup,
        target: space::PrincipalId,
        role: space::Role,
    ) -> Result<()> {
        let verb = SpaceVerb::Grant(Subject::Principal(target), role);
        let (space_id, nonce) = match space {
            Setup::Disk(space) => {
                let id = space.space_id();
                let nonce = space
                    .reviews()
                    .issue_nonce(id, verb.id(), self.session.principal, false, START, 60000)
                    .map_err(debug)?
                    .nonce;
                (id, nonce)
            }
            Setup::Memory(store) => {
                let genesis = store
                    .space_genesis()
                    .map_err(debug)?
                    .ok_or("missing genesis")?;
                if self.session.principal != genesis.first_owner
                    || space::role(store.members(), self.session.principal, true)
                        != Some(space::Role::Owner)
                {
                    return Err("only the founder can grant test roles".into());
                }
                (
                    genesis.space_id,
                    content_hash(&[genesis.space_id, target.0].concat()),
                )
            }
        };
        let review = Review {
            space_id,
            verb_id: verb.id(),
            args_digest: verb.args_digest(),
            nonce,
            gesture_time_ms: START,
            surface: ReviewSurface::Terminal,
        };
        let bytes = space::space_review_signing_bytes(&review);
        let signature = self
            .key
            .try_sign_deterministic(&bytes)
            .map_err(debug)?
            .to_vec();
        let space = match space {
            Setup::Disk(space) => space,
            Setup::Memory(store) => {
                if !self.verify_principal(&self.session.session_signing_key, &bytes, &signature) {
                    return Err("invalid grant signature".into());
                }
                store
                    .set_member(Subject::Principal(target), Some(role))
                    .map_err(debug)?;
                if space::role(store.members(), target, true) != Some(role) {
                    return Err("grant failed".into());
                }
                return Ok(());
            }
        };
        let receipt = space
            .invoke(
                self,
                self.session,
                &nonce,
                verb,
                Some(&ReviewEvidence { review, signature }),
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
    fn verify_principal(&self, key: &[u8; 32], bytes: &[u8], signature: &[u8]) -> bool {
        *key == self.key.did().digest()
            && verify_principal_signature(self.key.did().as_str(), bytes, signature).is_ok()
    }
    fn decode(&self, _: &str) -> Option<Evidence> {
        None
    }
    fn disclosure_digest(&self, _: &Values) -> String {
        String::new()
    }
}

pub(super) fn open<'a>(
    plan: &'a TestPlan,
    test: &Test,
    seed: [u8; 32],
    path: Option<&Path>,
) -> Result<Runner<'a>> {
    let actors: Vec<_> = test
        .principals
        .iter()
        .map(|(name, _)| Actor::new(&seed, name))
        .collect();
    let owner = test
        .principals
        .iter()
        .position(|(_, role)| *role == Role::Owner)
        .ok_or("missing owner")?;
    let founder = &actors[owner];
    let genesis = Genesis {
        space_id: derive_child_seed(&seed, "space"),
        first_owner: founder.session.principal,
        root_lineage: None,
        created_at_ms: START,
    };
    let mut store = seeded_store(path, &derive_child_seed(&seed, "store"))?;
    let public = commonfabric_core_store::labels::LabelStore::open(&store)
        .map_err(debug)?
        .write(&mut store, |tx| tx.intern_class(Default::default()))
        .map_err(debug)?;
    let mut space = if path.is_some() {
        Setup::Disk(Box::new(
            SpaceInstance::create(store, genesis, true).map_err(debug)?,
        ))
    } else {
        store
            .initialize_space(commonfabric_core_store::space::Genesis {
                space_id: genesis.space_id,
                first_owner: genesis.first_owner,
                root_lineage: None,
                created_at_ms: START,
            })
            .map_err(debug)?;
        store.prepare_instances().map_err(debug)?;
        Setup::Memory(Box::new(store))
    };
    for (i, (_, role)) in test.principals.iter().enumerate() {
        let role = match role {
            Role::Owner if i == owner => continue,
            Role::Owner => space::Role::Owner,
            Role::Writer => space::Role::Writer,
            Role::Reader => space::Role::Reader,
            Role::Sender => space::Role::Sender,
            Role::Stranger => continue,
        };
        founder.grant(&mut space, actors[i].session.principal, role)?;
    }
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
        let values = value::evaluate(
            inputs,
            &mut |_, _| Err("inputs must be constants".into()),
            &mut vec![],
        )?;
        let root_name = &source.plans.last().unwrap().root;
        let mut bindings = Map::new();
        for (name, v) in values.as_object().ok_or("expected input record")? {
            let id =
                InputId(source.names[&ScopeName::Export][&format!("input:{root_name}.{name}")]);
            let slot = &root.inputs[&id];
            let datum = value::datum(root, slot.ty, v, &labels.public())?;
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
        let event = derive_child_seed(&seed, &format!("instance/{index}"));
        let position = index as u64 + 1;
        let instance_id = match &mut space {
            Setup::Memory(store) => memory::instantiate(
                store,
                founder.session.principal,
                root,
                &bindings,
                &event,
                position,
            )
            .map_err(debug)?,
            Setup::Disk(space) => {
                let view = space
                    .instantiate_event(
                        founder.session,
                        lineage,
                        &bindings,
                        false,
                        START,
                        Some((&event, position)),
                    )
                    .map_err(|e| format!("instantiate: {e:?}"))?;
                for (&id, binding) in &bindings {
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
            plan: installed.pop().unwrap(),
            id: *instance_id.as_bytes(),
            sessions: Map::new(),
        });
    }
    let store = match space {
        Setup::Disk(space) => space.into_store().map_err(debug)?,
        Setup::Memory(store) => *store,
    };
    Ok(Runner {
        actors,
        instances,
        store,
        labels,
        public,
        seed,
        time: START,
        staged: Map::new(),
    })
}

fn seeded_store(path: Option<&Path>, seed: &[u8; 32]) -> Result<Store> {
    // Set the test mint before genesis or any journal binds to the database.
    let store = match path {
        Some(path) => Store::open(path),
        None => Store::open_in_memory(),
    }
    .map_err(debug)?;
    // Shared memory connections must use the same URI and VFS as the writer.
    let db = rusqlite::Connection::open_with_flags_and_vfs(
        store.path(),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE | rusqlite::OpenFlags::SQLITE_OPEN_URI,
        "cf_store_observed",
    )
    .map_err(debug)?;
    db.execute("UPDATE meta SET v=?1 WHERE k='store_instance_id'", [seed])
        .map_err(debug)?;
    drop(db);
    Ok(store)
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
        Setup::Memory(store) => {
            return memory::save(store, session.principal, &plans, &files).map_err(debug);
        }
        Setup::Disk(space) => space,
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
                consumers: &[],
                diagnostics: vec![],
            })
        })
        .map_err(|e| format!("save: {e:?}"))?;
    if !matches!(result, SaveResult::Saved(_)) {
        return Err(format!("save: {result:?}"));
    }
    Ok(())
}
