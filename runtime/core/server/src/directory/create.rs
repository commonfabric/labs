//! A directory record is the publication point for a signed space. Each
//! space owns a private subtree so crash cleanup includes every sidecar.

use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
};

use commonfabric_core_abi::space::{CreateResult, Genesis, PROOF_BYTES};
use commonfabric_core_exec::space_instance::{self, PrincipalId, SpaceInstance};
use commonfabric_core_identity::{PRINCIPAL_SIGNATURE_LEN, verify_principal_signature};
use commonfabric_core_ir::bundle::content_hash;
use commonfabric_core_store::{binding::Store, instances::Instance};
use serde::{Deserialize, Serialize};

use super::{SpaceId, routing::Subscriber};
use crate::{
    HostResult,
    auth::{decode_hex, did, hex},
    http::PlanAssets,
    resolve::space_instance,
};

const _: () = assert!(PROOF_BYTES == PRINCIPAL_SIGNATURE_LEN);

/// Per-creator limits keyed by canonical principal DID. Absence denies creation.
#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreationPolicy {
    pub creators: BTreeMap<String, usize>,
    #[serde(default)]
    pub sender_role: bool,
    #[serde(default)]
    pub plans: Vec<PathBuf>,
    #[serde(default)]
    pub invitation_by_secret: bool,
    #[serde(default)]
    pub invitation_lifetime_ms: i64,
}

#[derive(Serialize, Deserialize)]
enum Registration {
    Active {
        owner: SpaceId,
        genesis: [u8; 32],
        instance: SpaceId,
        generation: u64,
        rooted: bool,
    },
    Deleted,
}

pub(super) struct Live {
    pub core: SpaceInstance,
    pub application: super::application::Worker,
    pub journal: PathBuf,
    pub reader: std::cell::RefCell<commonfabric_core_store::binding::Reader>,
    pub instance: SpaceId,
    pub generation: u64,
    pub position: u64,
    pub subscribers: BTreeMap<SpaceId, Subscriber>,
}

impl CreationPolicy {
    pub(super) fn configure(&self, core: &mut SpaceInstance) {
        core.set_invitation_settings(space_instance::InvitationSettings {
            invitation_by_secret: self.invitation_by_secret,
            max_lifetime_ms: self.invitation_lifetime_ms,
        });
    }
}

impl Live {
    fn new(
        core: SpaceInstance,
        application: super::application::Worker,
        journal: PathBuf,
        reader: commonfabric_core_store::binding::Reader,
        instance: SpaceId,
        generation: u64,
    ) -> Self {
        Self {
            core,
            application,
            journal,
            reader: std::cell::RefCell::new(reader),
            instance,
            generation,
            position: 1,
            subscribers: BTreeMap::new(),
        }
    }
}

/// Held exclusively from startup reconciliation through the last session.
/// The durable records contain no absolute path or server identity.
pub struct Directory {
    root: PathBuf,
    pub(super) policy: CreationPolicy,
    plans: PlanAssets,
    records: BTreeMap<SpaceId, Registration>,
    pub(super) live: BTreeMap<SpaceId, Live>,
    pub(super) fenced: bool,
    _lock: File,
}

pub(super) fn replace(path: &Path, bytes: &[u8]) -> HostResult<()> {
    let parent = path.parent().ok_or("Missing directory parent")?;
    let mut file = tempfile::NamedTempFile::new_in(parent)?;
    file.write_all(bytes)?;
    file.as_file().sync_all()?;
    file.persist(path).map_err(|e| e.error)?;
    File::open(parent)?.sync_all()?;
    Ok(())
}

impl Directory {
    /// Finishes interrupted deletions before admitting any session. A missing
    /// published database is a storage error and must never be initialized.
    pub fn open(path: &Path, policy: CreationPolicy) -> HostResult<Self> {
        let plans = PlanAssets::load(&policy.plans)?;
        fs::create_dir_all(path)?;
        let root = path.canonicalize()?;
        let lock = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(root.join("writer.lock"))?;
        lock.try_lock()?;
        if root.join("data").try_exists()? && !root.join("records").try_exists()? {
            return Err("Missing directory records".into());
        }
        for name in ["records", "data"] {
            let dir = root.join(name);
            fs::create_dir_all(&dir)?;
            if !dir.symlink_metadata()?.is_dir() {
                return Err("Invalid directory layout".into());
            }
        }
        File::open(&root)?.sync_all()?;
        let mut directory = Self {
            root,
            policy,
            plans,
            records: BTreeMap::new(),
            live: BTreeMap::new(),
            fenced: false,
            _lock: lock,
        };
        let records =
            fs::read_dir(directory.root.join("records"))?.collect::<std::io::Result<Vec<_>>>()?;
        for entry in records {
            let name = entry.file_name();
            let name = name.to_str().ok_or("Invalid directory record")?;
            if name.starts_with(".tmp") {
                continue;
            }
            let id = decode_hex(name).ok_or("Invalid directory key")?;
            if !entry.file_type()?.is_file() {
                return Err("Invalid directory entry".into());
            }
            let registration = serde_json::from_slice(&fs::read(entry.path())?)?;
            if let Registration::Active {
                instance,
                generation,
                ..
            } = registration
            {
                let path = directory.data(id);
                let file = path.join("space.sqlite");
                if !path.symlink_metadata()?.is_dir() || !file.symlink_metadata()?.is_file() {
                    return Err("Missing published space".into());
                }
                let mut store = Store::open(file)?;
                if space_instance(&store)?.as_bytes() != &instance
                    || store
                        .reader()?
                        .read(|s| Ok(s.image_positions()?.generation))?
                        != generation
                {
                    return Err("Space identity or generation mismatch".into());
                }
                let journal = space_instance::journal_path(&store);
                let reader = store.reader()?;
                let application = super::application::Worker::new(&mut store)?;
                let mut core = SpaceInstance::open(store, directory.policy.sender_role)?;
                directory.policy.configure(&mut core);
                if core.space_id() != id {
                    return Err("Space journal mismatch".into());
                }
                if core.deleted() {
                    drop(core);
                    directory.delete(id)?;
                    continue;
                }
                let mut live = Live::new(core, application, journal, reader, instance, generation);
                live.recover(&path)?;
                directory.live.insert(id, live);
            }
            directory.records.insert(id, registration);
        }
        for entry in fs::read_dir(directory.root.join("data"))? {
            let entry = entry?;
            if let Some(id) = entry.file_name().to_str().and_then(decode_hex)
                && !directory.live.contains_key(&id)
                && entry.file_type()?.is_dir()
            {
                directory.remove_data(id)?;
            }
        }
        Ok(directory)
    }

    pub(super) fn data(&self, id: SpaceId) -> PathBuf {
        self.root.join("data").join(hex(&id))
    }

    fn remove_data(&self, id: SpaceId) -> HostResult<()> {
        fs::remove_dir_all(self.data(id))?;
        File::open(self.root.join("data"))?.sync_all()?;
        Ok(())
    }

    fn publish(&mut self, id: SpaceId, record: Registration) -> HostResult<()> {
        // An error after rename can leave the publication durable. Recovery
        // under the directory lock decides before any further request runs.
        self.fenced = true;
        replace(
            &self.root.join("records").join(hex(&id)),
            &serde_json::to_vec(&record)?,
        )?;
        self.records.insert(id, record);
        self.fenced = false;
        Ok(())
    }

    pub(super) fn delete(&mut self, id: SpaceId) -> HostResult<()> {
        self.live.remove(&id);
        self.publish(id, Registration::Deleted)?;
        self.remove_data(id)
    }

    /// Verifies even a retry before comparing the signed statement. ML-DSA
    /// can produce several valid proofs for the same immutable statement.
    pub fn create(&mut self, actor: PrincipalId, g: &Genesis) -> HostResult<CreateResult> {
        use CreateResult::*;
        if self.fenced {
            return Err("Directory needs recovery".into());
        }
        let id = g.space_id;
        let bytes = g.signing_bytes();
        if g.first_owner != actor.0
            || verify_principal_signature(&did(&id), &bytes, &g.signature).is_err()
        {
            return Ok(Refused);
        }
        let digest = content_hash(&bytes);
        if let Some(record) = self.records.get(&id) {
            return Ok(match *record {
                Registration::Active {
                    genesis,
                    instance,
                    generation,
                    ..
                } if genesis == digest => Created {
                    space_id: id,
                    generation,
                    space_instance: instance,
                },
                _ => Refused,
            });
        }
        let Some(&limit) = self.policy.creators.get(&did(&actor.0)) else {
            return Ok(Refused);
        };
        if self
            .records
            .values()
            .filter(|r| matches!(r, Registration::Active { owner, .. } if owner == &actor.0))
            .count()
            >= limit
        {
            return Ok(Refused);
        }
        let Ok(created_at_ms) = i64::try_from(g.created_at_ms) else {
            return Ok(Refused);
        };
        let root = if let Some(lineage) = g.root {
            let mut plans = self
                .plans
                .roots()
                .filter(|(_, asset)| asset.installed.verified().header.lineage == lineage);
            let Some((&plan, _)) = plans.next() else {
                return Ok(Refused);
            };
            if plans.next().is_some() {
                return Ok(Refused);
            }
            Some((lineage, plan))
        } else {
            None
        };
        let path = self.data(id);
        if path.try_exists()? {
            self.remove_data(id)?;
        }
        fs::create_dir(&path)?;
        let mut store = Store::open(path.join("space.sqlite"))?;
        let instance = *space_instance(&store)?.as_bytes();
        let root = if let Some((lineage, plan)) = root {
            store.prepare_instances()?;
            self.plans.install(&mut store)?;
            let row = Instance {
                id: store.configured_instance(lineage)?,
                owner: None,
                plan,
                lineage,
            };
            store.write(|w| {
                w.initialize_root(Some(actor))?;
                w.install_root_candidate(row)?;
                w.set_root(Some(row.id))
            })?;
            Some(row)
        } else {
            None
        };
        let journal = space_instance::journal_path(&store);
        let reader = store.reader()?;
        let application = super::application::Worker::new(&mut store)?;
        let mut core = SpaceInstance::create(
            store,
            space_instance::Genesis {
                space_id: id,
                first_owner: actor,
                root_lineage: g.root,
                created_at_ms,
            },
            self.policy.sender_role,
        )?;
        self.policy.configure(&mut core);
        let generation = core
            .space(actor)
            .map_err(|_| "Genesis owner unavailable")?
            .generation;
        File::open(&path)?.sync_all()?;
        File::open(self.root.join("data"))?.sync_all()?;
        self.publish(
            id,
            Registration::Active {
                owner: actor.0,
                genesis: digest,
                instance,
                generation,
                rooted: root.is_some(),
            },
        )?;
        self.live.insert(
            id,
            Live::new(core, application, journal, reader, instance, generation),
        );
        Ok(Created {
            space_id: id,
            generation,
            space_instance: instance,
        })
    }
}
