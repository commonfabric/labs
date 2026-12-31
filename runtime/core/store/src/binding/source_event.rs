//! Commits a LIFE-55 installation as a single sequencer batch. The log owns
//! the file manifest and its payloads so a later source-only edit can release
//! the previous blobs without changing what an earlier batch replays.

use commonfabric_core_ir::{
    bundle::{SourceBundle, content_hash},
    plan::{
        ExecutablePlan, decode_executable, decode_hashed_executable, encode_executable,
        executable_hash,
    },
};
use serde::{Deserialize, Serialize};

use super::{
    CreatedInstall, Error, PlanHash, ReleaseMigration, Result, Snapshot, SourceBundleRecord,
    SourceFiles, SourcePlan, Writer, from_bytes, release::MigrationImage, source, to_bytes,
};
use crate::{
    events::AdmittedEvent,
    image::MemoryImage,
    log::{BatchRecord, EventOutcome, meta, read_batch},
    sequencer::{BatchOptions, BatchReport, EventOverlay, OverlayView, QueuedEvent, Sequencer},
    space::Provenance,
};

// A versioned system target has a different length from either invocation site.
const TARGET: &[u8] = b"CFPS\x01";

#[derive(Serialize, Deserialize)]
struct Installation {
    compiler_version: String,
    #[serde(with = "serde_bytes")]
    bundle: Vec<u8>,
    plans: Vec<Declaration>,
    #[serde(default)]
    receipt: Option<crate::kept::SaveReceipt>,
    #[serde(default, with = "serde_bytes", skip_serializing_if = "Option::is_none")]
    ingress_bound: Option<[u8; 8]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    provenance: Option<Provenance>,
    /// The tables that earlier commits filled for this save. See `encode`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    migration: Option<Vec<MigrationImage>>,
    /// The created patterns that this save upgrades. A record without this
    /// field left each created instance on the plan that it ran.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    created: Option<Vec<CreatedImage>>,
}

/// One created pattern in the record of a save.
#[derive(Serialize, Deserialize)]
struct CreatedImage {
    /// Its position among the plans of the save.
    plan: u32,
    /// The plans that its instances leave.
    from: Vec<[u8; 32]>,
    migration: Option<Vec<MigrationImage>>,
}

/// A created pattern that a save upgrades (LIFE-15). It has instances of an
/// earlier version, or the space holds its tables in another layout.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CreatedUpgrade {
    /// The position of the new version among the plans of the save.
    pub plan: usize,
    /// The plans that its instances leave.
    pub from: Vec<PlanHash>,
}

impl Installation {
    /// The fields are positional. An absent field before a present one keeps
    /// its place.
    fn encode(&self) -> Result<Vec<u8>> {
        if self.migration.is_none() && self.created.is_none() {
            return to_bytes(self);
        }
        let bound = self
            .ingress_bound
            .as_ref()
            .map(|bound| serde_bytes::Bytes::new(bound));
        let bundle = serde_bytes::Bytes::new(&self.bundle);
        let Some(created) = &self.created else {
            return to_bytes(&(
                &self.compiler_version,
                bundle,
                &self.plans,
                &self.receipt,
                bound,
                &self.provenance,
                &self.migration,
            ));
        };
        to_bytes(&(
            &self.compiler_version,
            bundle,
            &self.plans,
            &self.receipt,
            bound,
            &self.provenance,
            &self.migration,
            created,
        ))
    }

    fn canonical(&self, evidence: &[u8]) -> Result<bool> {
        if self.encode()? == evidence {
            return Ok(true);
        }
        // A three-element CFPS record omits both trailing fields.
        Ok(self.ingress_bound.is_none()
            && self.receipt.is_none()
            && to_bytes(&(
                &self.compiler_version,
                serde_bytes::Bytes::new(&self.bundle),
                &self.plans,
            ))? == evidence)
    }
}

#[derive(Serialize, Deserialize)]
struct Declaration {
    entry: String,
    export: String,
    #[serde(with = "serde_bytes")]
    executable: Vec<u8>,
    #[serde(with = "serde_bytes")]
    debug: Option<Vec<u8>>,
}

pub(crate) struct DecodedInstallation {
    saved: Installation,
    decoded: Vec<ExecutablePlan>,
    bound: u64,
}

impl DecodedInstallation {
    pub(crate) fn check_profiles(&self) -> Result<()> {
        self.decoded
            .iter()
            .try_for_each(super::retention::check_profile)
    }
}

impl BatchRecord {
    /// Identifies a LIFE-55 batch for dispatch to `replay_source_batch`.
    pub fn is_source_install(&self) -> bool {
        matches!(self.events.as_slice(), [event] if event.target == TARGET)
    }

    /// Upgrades and replay must accept the same embedded plans (STORE-71).
    pub(crate) fn decode_source_install(&self) -> Result<DecodedInstallation> {
        let invalid = || Error::Format("Invalid source installation batch");
        if !self.is_source_install() {
            return Err(invalid());
        }
        let event = &self.events[0];
        let evidence = event.evidence.as_deref().ok_or_else(invalid)?;
        if !event.arguments.is_empty()
            || event.admitted_at_ms != self.header.coarse_time_ms
            || !self.prior_rows.is_empty()
            || !self.plane_records.is_empty()
            || !self.remote_basis.is_empty()
            || event.outcome != EventOutcome::Accepted(content_hash(evidence).to_vec())
        {
            return Err(invalid());
        }
        let saved: Installation = from_bytes(evidence)?;
        let bound = saved
            .ingress_bound
            .map_or(event.ingress, u64::from_le_bytes);
        if bound < event.ingress || !saved.canonical(evidence)? {
            return Err(invalid());
        }
        let (root, imports) = saved.plans.split_last().ok_or_else(invalid)?;
        let mut decoded = Vec::with_capacity(saved.plans.len());
        for import in imports {
            decoded.push(decode_executable(&import.executable)?);
        }
        let (plan, hash) =
            decode_hashed_executable(&root.executable).map_err(|error| Error::Plan(error.rule))?;
        if hash.0 != event.plan_hash {
            return Err(invalid());
        }
        decoded.push(plan);
        Ok(DecodedInstallation {
            saved,
            decoded,
            bound,
        })
    }
}

/// A checked save whose exact log input can be bounded before submission.
pub struct SourceInstall<'a> {
    receipt: Option<crate::kept::SaveReceipt>,
    signer: Option<Box<commonfabric_core_identity::PublicKey>>,
    signature: Option<crate::log::LoggedSignature>,
    event: QueuedEvent,
    plans: &'a [SourcePlan<'a>],
    checked: source::CheckedBundle<'a>,
    created: Vec<CreatedUpgrade>,
}

impl<'a> SourceInstall<'a> {
    /// Takes verified declarations in dependency order, with the root last.
    pub fn new(
        admission: AdmittedEvent,
        time: i64,
        plans: &'a [SourcePlan<'a>],
        record: &'a SourceBundleRecord,
        files: &'a SourceFiles,
    ) -> Result<Self> {
        Self::with_receipt(admission, time, plans, record, files, None)
    }

    /// Includes the caller's private retry entry in the installation batch.
    pub fn with_receipt(
        admission: AdmittedEvent,
        time: i64,
        plans: &'a [SourcePlan<'a>],
        record: &'a SourceBundleRecord,
        files: &'a SourceFiles,
        receipt: Option<crate::kept::SaveReceipt>,
    ) -> Result<Self> {
        let root = plans.last().ok_or(Error::Format("Missing save root"))?;
        let bundle = SourceBundle {
            entry: files.entry.clone(),
            modules: files
                .modules
                .iter()
                .map(|(path, bytes)| {
                    Ok((
                        path.clone(),
                        commonfabric_core_ir::bundle::source_text(path, bytes)
                            .map_err(|_| Error::Format("Invalid source text"))?,
                    ))
                })
                .collect::<Result<_>>()?,
            lock: Some(files.lock.clone()),
            debug_hash: None,
        };
        let evidence = to_bytes(&Installation {
            receipt: receipt.clone(),
            ingress_bound: Some([0; 8]),
            provenance: None,
            migration: None,
            created: None,
            compiler_version: record.compiler_version.clone(),
            bundle: bundle.encode()?,
            plans: plans
                .iter()
                .map(|item| {
                    Ok(Declaration {
                        entry: item.entry.into(),
                        export: item.export.into(),
                        executable: encode_executable(item.plan)?,
                        debug: item.debug.map(<[u8]>::to_vec),
                    })
                })
                .collect::<Result<_>>()?,
        })?;
        let mut event = admission.queue(
            executable_hash(root.plan)?.0,
            vec![],
            Some(evidence),
            time,
            [0; 32],
        );
        event.target = TARGET.to_vec();
        Ok(Self {
            receipt,
            signer: None,
            signature: None,
            event,
            plans,
            checked: record.validate(plans, Some(files))?,
            created: Vec::new(),
        })
    }

    /// Upgrades created patterns in the same commit. The caller has compared
    /// each one with the plans that its instances leave.
    pub fn with_created(mut self, created: Vec<CreatedUpgrade>) -> Self {
        self.created = created;
        self
    }

    pub fn with_signer(mut self, signer: Option<Box<crate::signers::SignedBy>>) -> Self {
        if let Some(proof) = signer {
            self.signer = Some(Box::new(proof.key));
            self.signature = Some(proof.signature);
        }
        self
    }

    pub fn byte_len(&self) -> usize {
        self.event.byte_len().saturating_add(
            self.signature
                .as_ref()
                .map_or(0, |_| crate::log::LoggedSignature::CARRIED_BYTES),
        )
    }
}

/// The filled tables that an installation publishes.
enum Stage<'a> {
    Live(&'a ReleaseMigration),
    Replayed(Vec<MigrationImage>),
}

impl<'a> Stage<'a> {
    /// Rebuilds the migration of a replayed save from its record.
    fn take(self, writer: &Writer<'_>, plan: &ExecutablePlan) -> Result<Published<'a>> {
        Ok(match self {
            Self::Live(migration) => Published::Live(migration),
            Self::Replayed(image) => {
                Published::Replayed(ReleaseMigration::from_image(writer, plan, image)?)
            }
        })
    }
}

enum Published<'a> {
    Live(&'a ReleaseMigration),
    Replayed(ReleaseMigration),
}

impl Published<'_> {
    fn get(&self) -> &ReleaseMigration {
        match self {
            Self::Live(migration) => migration,
            Self::Replayed(migration) => migration,
        }
    }
}

/// The filled tables of the installed pattern, then of each created one.
type Stages<'a> = Vec<Option<Stage<'a>>>;

impl Sequencer<'_> {
    /// Replays a save at the preceding durable position using only its log
    /// record. Ordinary invocation batches use `replay_batch`.
    pub fn replay_source_batch(
        &mut self,
        source: &Snapshot<'_>,
        generation: u64,
        batch: u64,
    ) -> Result<BatchReport> {
        let invalid = || Error::Format("Invalid source installation batch");
        let record = read_batch(source, generation, batch)?.ok_or_else(invalid)?;
        let head = self.durable();
        let mut positions = head.partition_positions.clone();
        positions.insert(0, head.space_position);
        if head.batch.checked_add(1) != Some(batch)
            || record.header.generation != head.generation
            || record.header.space_position != head.space_position
            || record.header.partition_positions != positions
        {
            return Err(invalid());
        }
        let DecodedInstallation {
            saved,
            decoded,
            bound,
        } = record.decode_source_install()?;
        let event = &record.events[0];
        let bundle = SourceBundle::decode(&saved.bundle)?;
        let files = SourceFiles {
            entry: bundle.entry,
            modules: bundle
                .modules
                .into_iter()
                .map(commonfabric_core_ir::bundle::file_bytes)
                .collect::<std::result::Result<_, _>>()?,
            lock: bundle.lock.ok_or_else(invalid)?,
        };
        let signer = match event.signer_id {
            Some(id) => Some(Box::new(
                crate::signers::by_id(source, id)?.ok_or_else(invalid)?,
            )),
            None => None,
        };
        let source = files.record(saved.compiler_version)?;
        let plans = decoded
            .iter()
            .zip(&saved.plans)
            .map(|(plan, d)| SourcePlan {
                plan,
                entry: &d.entry,
                export: &d.export,
                debug: d.debug.as_deref(),
            })
            .collect::<Vec<_>>();
        let mut stages = vec![saved.migration.map(Stage::Replayed)];
        let mut created = Vec::new();
        for next in saved.created.unwrap_or_default() {
            stages.push(next.migration.map(Stage::Replayed));
            created.push(CreatedUpgrade {
                plan: next.plan as usize,
                from: next.from.into_iter().map(PlanHash).collect(),
            });
        }
        self.commit_source(
            SourceInstall {
                created,
                receipt: saved.receipt,
                signer,
                signature: event.signature.clone(),
                event: QueuedEvent {
                    ingress: event.ingress,
                    principal: event.principal,
                    target: event.target.clone(),
                    retry_key: None,
                    plan_hash: event.plan_hash,
                    arguments: vec![],
                    evidence: event.evidence.clone(),
                    admitted_at_ms: event.admitted_at_ms,
                    random_seed: event.random_seed,
                    provenance: None,
                },
                plans: &plans,
                checked: source.validate(&plans, Some(&files))?,
            },
            None,
            bound,
            saved.provenance,
            stages,
        )
    }

    /// Commits the installation and its event in the same transaction.
    pub fn save_source(
        &mut self,
        install: SourceInstall<'_>,
        image: Option<&mut MemoryImage>,
    ) -> Result<BatchReport> {
        self.save_source_with_provenance(install, image, None)
    }

    /// Includes the authenticated delegation in the save and its recovery input.
    /// Rows that need another layout are first copied in earlier commits, so
    /// the installation fits in one commit whatever the space holds.
    pub fn save_source_with_provenance(
        &mut self,
        install: SourceInstall<'_>,
        image: Option<&mut MemoryImage>,
        provenance: Option<Provenance>,
    ) -> Result<BatchReport> {
        // The host installs the followed release's own source (LIFE-90).
        if install.event.principal != crate::history::HOST.0
            && let Some(root) = install.plans.last()
            && self
                .store()
                .is_lineage_followed(root.plan.header.lineage.0)?
        {
            return Err(Error::Format("Cannot save a followed lineage"));
        }
        let mut install = install;
        let root = install
            .plans
            .last()
            .ok_or(Error::Format("Missing save root"))?
            .plan;
        let lineage = root.header.lineage;
        let mut changing = vec![root];
        for next in &install.created {
            let item = install.plans.get(next.plan);
            changing.push(item.ok_or(Error::Format("Unknown created pattern"))?.plan);
        }
        let stages = self.store_mut().stage_source(&changing)?;
        let bound = crate::events::reserved_bound(self.store())?.max(install.event.ingress);
        let evidence = install.event.evidence.as_mut().expect("save payload");
        let mut saved: Installation = from_bytes(evidence)?;
        saved.ingress_bound = Some(bound.to_le_bytes());
        saved.provenance = provenance;
        let mut images = stages
            .iter()
            .map(|stage| {
                stage
                    .as_ref()
                    .map(|stage| self.store().read(|snapshot| stage.image(snapshot.db())))
                    .transpose()
            })
            .collect::<Result<Vec<_>>>()?
            .into_iter();
        saved.migration = images.next().flatten();
        saved.created = (!install.created.is_empty()).then(|| {
            install
                .created
                .iter()
                .zip(images)
                .map(|(next, migration)| CreatedImage {
                    plan: next.plan as u32,
                    from: next.from.iter().map(|hash| hash.0).collect(),
                    migration,
                })
                .collect()
        });
        *evidence = saved.encode()?;
        let staged = stages.iter().any(Option::is_some);
        let report = self.commit_source(
            install,
            image,
            bound,
            saved.provenance,
            stages
                .iter()
                .map(|stage| stage.as_ref().map(Stage::Live))
                .collect(),
        )?;
        drop(stages);
        if staged {
            // The installation is durable, so a failure here must not report
            // it as failed. The next save of the lineage deletes the rest.
            let _ = self.store_mut().reclaim_source(lineage);
        }
        Ok(report)
    }

    // Replay uses the original admission decision even when the restored
    // monotone plane already contains a later follow.
    fn commit_source(
        &mut self,
        install: SourceInstall<'_>,
        image: Option<&mut MemoryImage>,
        bound: u64,
        provenance: Option<Provenance>,
        stages: Stages<'_>,
    ) -> Result<BatchReport> {
        let SourceInstall {
            receipt,
            signer,
            signature,
            event,
            plans,
            checked,
            created,
        } = install;
        let (root, imports) = plans
            .split_last()
            .ok_or(Error::Format("Missing save root"))?;
        if created.iter().any(|next| next.plan >= imports.len()) {
            return Err(Error::Format("Unknown created pattern"));
        }
        let ingress = event.ingress;
        let mut options = BatchOptions {
            signatures: signature.into_iter().map(|s| (ingress, s)).collect(),
            signer_keys: signer.into_iter().map(|key| (ingress, key)).collect(),
            coarse_time_ms: event.admitted_at_ms,
            write_plane: Some(Box::new(|writer, _| {
                // A replay destination can begin without any reservations.
                // Its next admission must start beyond the copied event.
                writer.write_op(|db| {
                    if meta(db, "ingress_bound")? < bound {
                        db.execute(
                            "INSERT OR REPLACE INTO meta VALUES ('ingress_bound', ?)",
                            [bound.to_le_bytes()],
                        )?;
                    }
                    Ok(())
                })?;
                if let Some(row) = receipt {
                    row.append(writer)?;
                }
                let plans = std::iter::once(root.plan)
                    .chain(created.iter().map(|next| imports[next.plan].plan));
                let published = stages
                    .into_iter()
                    .zip(plans)
                    .map(|(stage, plan)| stage.map(|s| s.take(writer, plan)).transpose())
                    .collect::<Result<Vec<_>>>()?;
                let migration = |index: usize| {
                    let stage = published.get(index)?.as_ref()?;
                    Some(stage.get())
                };
                let created = created
                    .iter()
                    .enumerate()
                    .map(|(index, next)| CreatedInstall {
                        plan: imports[next.plan].plan,
                        from: &next.from,
                        migration: migration(index + 1),
                    })
                    .collect::<Vec<_>>();
                writer.install(
                    imports,
                    std::slice::from_ref(root),
                    Some(&checked),
                    migration(0),
                    &created,
                    true,
                    None,
                )
            })),
            ..Default::default()
        };
        crate::space::attach_provenance(&mut options, ingress, provenance);
        let mut accept = |event: &QueuedEvent, _: &mut OverlayView<'_>| {
            let digest = content_hash(event.evidence.as_deref().expect("save payload"));
            Ok(EventOverlay::new(EventOutcome::Accepted(digest.to_vec())))
        };
        match image {
            Some(image) => self.submit_with_image(vec![event], &mut accept, options, image),
            None => self.submit(vec![event], &mut accept, options),
        }
    }
}

#[test]
fn source_evidence_accepts_both_legacy_record_lengths() -> Result<()> {
    let bundle = serde_bytes::Bytes::new(b"bundle");
    let plans: Vec<Declaration> = vec![];
    for evidence in [
        to_bytes(&("compiler", bundle, &plans))?,
        to_bytes(&("compiler", bundle, &plans, None::<crate::kept::SaveReceipt>))?,
    ] {
        let saved: Installation = from_bytes(&evidence)?;
        assert!(saved.canonical(&evidence)?);
        assert!(saved.ingress_bound.is_none());
        assert!(saved.receipt.is_none());
    }
    Ok(())
}

/// An earlier server knows seven fields. It must refuse a record that also
/// lists created patterns, because without them it would replay another state.
#[test]
fn a_decoder_without_created_patterns_refuses_their_record() -> Result<()> {
    type Earlier = (
        String,
        serde_bytes::ByteBuf,
        Vec<Declaration>,
        Option<crate::kept::SaveReceipt>,
        Option<serde_bytes::ByteBuf>,
        Option<Provenance>,
        Option<Vec<MigrationImage>>,
    );
    let mut saved = Installation {
        compiler_version: "compiler".into(),
        bundle: b"bundle".to_vec(),
        plans: vec![],
        receipt: None,
        ingress_bound: Some([1; 8]),
        provenance: None,
        migration: Some(vec![]),
        created: None,
    };
    from_bytes::<Earlier>(&saved.encode()?)?;
    saved.created = Some(vec![CreatedImage {
        plan: 0,
        from: vec![[2; 32]],
        migration: None,
    }]);
    let evidence = saved.encode()?;
    assert!(from_bytes::<Earlier>(&evidence).is_err());
    let read: Installation = from_bytes(&evidence)?;
    assert!(read.canonical(&evidence)?);
    assert_eq!(read.created.unwrap()[0].from, [[2; 32]]);
    Ok(())
}
