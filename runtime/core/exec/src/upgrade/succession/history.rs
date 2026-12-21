//! LIFE-62. The sequenced generation head is the sole commit point. Each
//! generation holds its immutable batch and compiler metadata beside rows.
//! The installation chain records space activity and confers no trust.

use std::{fs, io::Write, path::PathBuf};

use super::*;
use commonfabric_core_store::space::writer_audit::WriterChanges;

/// Owner identities are absent on unsequenced and legacy installations.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdmittedBy {
    Owner(Option<PrincipalId>),
    Follow {
        follow_id: [u8; 32],
        number: u64,
        release_digest: [u8; 32],
        record_digest: [u8; 32],
    },
}

fn take<const N: usize>(input: &mut &[u8]) -> Result<[u8; N]> {
    let (head, tail) = input.split_first_chunk().ok_or(Error::InvalidGeneration)?;
    *input = tail;
    Ok(*head)
}

impl AdmittedBy {
    fn write(self, file: &mut fs::File) -> std::io::Result<()> {
        match self {
            Self::Owner(Some(owner)) => {
                file.write_all(&[0])?;
                file.write_all(&owner.0)
            }
            Self::Follow {
                follow_id,
                number,
                release_digest,
                record_digest,
            } => {
                file.write_all(&[1])?;
                file.write_all(&follow_id)?;
                file.write_all(&number.to_be_bytes())?;
                file.write_all(&release_digest)?;
                file.write_all(&record_digest)
            }
            Self::Owner(None) => Err(std::io::ErrorKind::InvalidData.into()),
        }
    }

    fn read(bytes: &mut &[u8]) -> Result<Self> {
        match take(bytes)? {
            [0] => Ok(Self::Owner(Some(PrincipalId(take(bytes)?)))),
            [1] => Ok(Self::Follow {
                follow_id: take(bytes)?,
                number: u64::from_be_bytes(take(bytes)?),
                release_digest: take(bytes)?,
                record_digest: take(bytes)?,
            }),
            _ => Err(Error::InvalidGeneration),
        }
    }
}

/// The successor and its predecessor in one lineage's installation order.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Installation {
    pub lineage: LineageId,
    pub replaced: PlanHash,
    pub plan: PlanHash,
    pub same_bundle: bool,
    pub bundle_hash: Option<[u8; 32]>,
    pub compiler_version: Option<String>,
    pub batch_position: u64,
    pub admitted_by: AdmittedBy,
    pub writer_changes: Option<WriterChanges>,
}

fn metadata(home: &Store, ingress: u64) -> PathBuf {
    let mut name = home.path().as_os_str().to_owned();
    name.push(format!(".upgrade-{ingress:016x}"));
    PathBuf::from(name).join("succession")
}

// Private migration batches run on the staged store. After the last live
// submission the exclusive home writer's next batch is the cutover itself.
// Publication syncs this directory before committing the head pointer.
pub(super) fn prepare(
    space: &UpgradeSpace<'_>,
    ingress: u64,
    source: Option<&SourceBundleRecord>,
    admitted_by: AdmittedBy,
    changes: &[SchemaChange],
) -> Result<()> {
    let writers = crate::upgrade::record_writer_changes(changes).encode()?;
    let head = space.home().reader()?.read(|s| s.image_positions())?;
    let batch = head.batch.checked_add(1).ok_or(Error::InvalidGeneration)?;
    let write = || -> std::io::Result<()> {
        let mut file = fs::File::create_new(metadata(space.home(), ingress))?;
        file.write_all(&space.generation().to_be_bytes())?;
        // A committed generation always has a nonzero batch. Zero in
        // the batch slot introduces the versioned provenance fields.
        file.write_all(&0u64.to_be_bytes())?;
        file.write_all(&batch.to_be_bytes())?;
        // Tags 0 and 1 begin an admission without a writer record.
        file.write_all(&[2])?;
        file.write_all(&(writers.len() as u64).to_be_bytes())?;
        file.write_all(&writers)?;
        admitted_by.write(&mut file)?;
        if let Some(record) = source {
            file.write_all(&record.bundle_hash)?;
            file.write_all(record.compiler_version.as_bytes())?;
        }
        file.sync_all()
    };
    write().map_err(binding::Error::from)?;
    Ok(())
}

impl UpgradeSpace<'_> {
    /// Reads committed links only, including source saves before the first
    /// private generation. Batch zero denotes an unsequenced base install.
    pub fn succession_chain(&self) -> Result<Vec<Installation>> {
        Self::read_chain(
            self.home(),
            self.plan().header.lineage,
            self.generation(),
            self.history(),
        )
    }

    pub(in crate::upgrade) fn read_chain(
        home: &Store,
        lineage: LineageId,
        mut cursor: u64,
        history: &[Succession],
    ) -> Result<Vec<Installation>> {
        let mut chain = Vec::with_capacity(history.len());
        for link in history.iter().rev() {
            let mut admitted_by = AdmittedBy::Owner(None);
            let mut writer_changes = None;
            let (batch_position, bundle_hash, compiler_version) = if cursor == 0 {
                let source = home.source_bundle(link.successor)?;
                (
                    0,
                    source.as_ref().map(|s| s.bundle_hash),
                    source.map(|s| s.compiler_version),
                )
            } else {
                let bytes = fs::read(metadata(home, cursor)).map_err(binding::Error::from)?;
                let mut source = bytes.as_slice();
                cursor = u64::from_be_bytes(take(&mut source)?);
                let mut batch = u64::from_be_bytes(take(&mut source)?);
                if batch == 0 {
                    batch = u64::from_be_bytes(take(&mut source)?);
                    if batch == 0 {
                        return Err(Error::InvalidGeneration);
                    }
                    if let Some(rest) = source.strip_prefix(&[2]) {
                        source = rest;
                        let len = usize::try_from(u64::from_be_bytes(take(&mut source)?))
                            .map_err(|_| Error::InvalidGeneration)?;
                        let (record, rest) = source
                            .split_at_checked(len)
                            .ok_or(Error::InvalidGeneration)?;
                        writer_changes = Some(WriterChanges::decode(record)?);
                        source = rest;
                    }
                    admitted_by = AdmittedBy::read(&mut source)?;
                }
                if source.is_empty() {
                    (batch, None, None)
                } else {
                    let (hash, version) =
                        source.split_first_chunk().ok_or(Error::InvalidGeneration)?;
                    let version = str::from_utf8(version).map_err(|_| Error::InvalidGeneration)?;
                    if version.is_empty() {
                        return Err(Error::InvalidGeneration);
                    }
                    (batch, Some(*hash), Some(version.to_owned()))
                }
            };
            chain.push(Installation {
                lineage,
                replaced: link.predecessor,
                plan: link.successor,
                same_bundle: link.same_bundle,
                bundle_hash,
                compiler_version,
                batch_position,
                admitted_by,
                writer_changes,
            });
        }
        if cursor != 0 {
            return Err(Error::InvalidGeneration);
        }
        chain.reverse();
        Ok(chain)
    }
}
