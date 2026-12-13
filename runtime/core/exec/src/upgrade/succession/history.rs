//! LIFE-62. The sequenced generation head is the sole commit point. Each
//! generation holds its immutable batch and compiler metadata beside rows.
//! The installation chain records space activity and confers no trust.

use std::{fs, io::Write, path::PathBuf};

use super::*;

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
}

fn metadata(space: &UpgradeSpace<'_>, ingress: u64) -> PathBuf {
    let mut name = space.home().path().as_os_str().to_owned();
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
) -> Result<()> {
    let head = space.home().reader()?.read(|s| s.image_positions())?;
    let batch = head.batch.checked_add(1).ok_or(Error::InvalidGeneration)?;
    let write = || -> std::io::Result<()> {
        let mut file = fs::File::create_new(metadata(space, ingress))?;
        file.write_all(&space.generation.to_be_bytes())?;
        file.write_all(&batch.to_be_bytes())?;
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
        let lineage = self.plan().header.lineage;
        let mut cursor = self.generation;
        let mut chain = Vec::with_capacity(self.history().len());
        for link in self.history().iter().rev() {
            let (batch_position, bundle_hash, compiler_version) = if cursor == 0 {
                let source = self.home().source_bundle(link.successor)?;
                (
                    0,
                    source.as_ref().map(|s| s.bundle_hash),
                    source.map(|s| s.compiler_version),
                )
            } else {
                let bytes = fs::read(metadata(self, cursor)).map_err(binding::Error::from)?;
                let (previous, tail) = bytes.split_first_chunk().ok_or(Error::InvalidGeneration)?;
                let (batch, source) = tail.split_first_chunk().ok_or(Error::InvalidGeneration)?;
                cursor = u64::from_be_bytes(*previous);
                let batch = u64::from_be_bytes(*batch);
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
            });
        }
        if cursor != 0 {
            return Err(Error::InvalidGeneration);
        }
        chain.reverse();
        Ok(chain)
    }
}
