//! Monotone write-ahead records for SPACE-20 and SPACE-25. One synced
//! frame commits a retry receipt, nonce claim and member delta together.
//! The directory retains this sidecar alongside `.members` across restores.

use std::{
    fs::{File, OpenOptions},
    io::{Read, Seek, Write},
    path::PathBuf,
};

use commonfabric_core_ir::{
    bundle::content_hash,
    identity::{Cause, SiteId, mint},
    plan::LineageId,
};
use commonfabric_core_store::{
    binding::{Error, Result, Store},
    log::EventOutcome,
    schema::outcome::{Disposition, Outcome},
};

use super::{
    ChangeCause, Genesis, Issued, MembershipChange, PrincipalId, ReviewSurface, Role, SpaceVerbId,
    Subject, VerifiedReview,
    invitations::{Pending, Resolution},
};

const INVALID: Error = Error::Format("Invalid space journal");
const LIMIT: usize = 2 * crate::client::MAX_IDENTIFIER_BYTES;

/// The previous frame's digest binds the prefix to the database mint.
pub(super) struct Journal {
    file: File,
    head: [u8; 32],
}

pub(super) enum Record {
    Admin(super::admin::Entry),
    Issue([u8; 32], Issued),
    Consume([u8; 32]),
    Prepare(Pending),
    Resolve(Resolution),
    Settlement {
        actor: PrincipalId,
        verb: SpaceVerbId,
        receipt: Box<Outcome>,
        proof: Option<VerifiedReview>,
        change: Option<MembershipChange>,
    },
}

/// Returns the monotone journal path for directory move and cleanup.
pub fn journal_path(store: &Store) -> PathBuf {
    let mut name = store.path().as_os_str().to_owned();
    name.push(".space");
    name.into()
}

impl Journal {
    fn new(store: &Store, file: File) -> Result<Self> {
        let head = *mint(
            &store.space_identity()?,
            &Cause::Created {
                ingress: 0,
                site: SiteId(content_hash(b"cf-space-journal/v1")),
                ordinal: 0,
            },
        )
        .as_bytes();
        Ok(Self { file, head })
    }

    pub(super) fn create(store: &Store, genesis: Genesis) -> Result<Self> {
        let file = OpenOptions::new()
            .create_new(true)
            .read(true)
            .write(true)
            .open(journal_path(store))?;
        let mut journal = Self::new(store, file)?;
        let mut data = genesis.space_id.to_vec();
        data.extend(genesis.first_owner.0);
        data.extend(genesis.created_at_ms.to_le_bytes());
        if let Some(root) = genesis.root_lineage {
            data.extend(root.0);
        }
        journal.write_frame(data)?;
        #[cfg(unix)]
        File::open(store.path().parent().ok_or(INVALID)?)?.sync_all()?;
        Ok(journal)
    }

    pub(super) fn open(store: &Store) -> Result<(Self, Genesis)> {
        let path = journal_path(store);
        if !path.symlink_metadata()?.is_file() {
            return Err(INVALID);
        }
        let file = OpenOptions::new().read(true).write(true).open(path)?;
        let mut journal = Self::new(store, file)?;
        let frame = journal.frame()?.ok_or(INVALID)?;
        let mut data = frame.as_slice();
        let genesis = Genesis {
            space_id: take(&mut data)?,
            first_owner: PrincipalId(take(&mut data)?),
            created_at_ms: i64::from_le_bytes(take(&mut data)?),
            root_lineage: match data.len() {
                0 => None,
                32 => Some(LineageId(take(&mut data)?)),
                _ => return Err(INVALID),
            },
        };
        Ok((journal, genesis))
    }

    pub(super) fn position(&mut self) -> Result<u64> {
        Ok(self.file.stream_position()?)
    }

    fn write_frame(&mut self, mut data: Vec<u8>) -> Result<()> {
        if data.len() > LIMIT {
            return Err(INVALID);
        }
        let len = data.len() as u32;
        data.extend(self.head);
        self.head = content_hash(&data);
        data.truncate(len as usize);
        data.extend(self.head);
        self.file.write_all(&len.to_le_bytes())?;
        self.file.write_all(&(!len).to_le_bytes())?;
        self.file.write_all(&data)?;
        self.file.sync_all()?;
        Ok(())
    }

    fn frame(&mut self) -> Result<Option<Vec<u8>>> {
        let start = self.position()?;
        let left = self.file.metadata()?.len() - start;
        if left == 0 {
            // A prior process can stop after writing a complete frame but
            // before syncing it. Make that prefix durable before projection.
            self.file.sync_all()?;
            return Ok(None);
        }
        if left >= 8 {
            let mut header = [0; 8];
            self.file.read_exact(&mut header)?;
            let mut bytes = header.as_slice();
            let len = u32::from_le_bytes(take(&mut bytes)?);
            if !len != u32::from_le_bytes(take(&mut bytes)?) || len as usize > LIMIT {
                return Err(INVALID);
            }
            if left >= 8 + u64::from(len) + 32 {
                let mut data = vec![0; len as usize];
                self.file.read_exact(&mut data)?;
                data.extend(self.head);
                self.file.read_exact(&mut self.head)?;
                if content_hash(&data) != self.head {
                    return Err(INVALID);
                }
                data.truncate(len as usize);
                return Ok(Some(data));
            }
        }
        // A partial final append precedes publication of its result.
        self.file.set_len(start)?;
        self.file.seek(std::io::SeekFrom::End(0))?;
        self.file.sync_all()?;
        Ok(None)
    }

    pub(super) fn append(&mut self, record: &Record) -> Result<()> {
        let mut data = Vec::new();
        match record {
            Record::Admin(entry) => {
                data.push(6);
                entry.encode(&mut data);
            }
            Record::Prepare(call) => {
                data.push(4);
                data.extend(call.actor.0);
                data.push(call.verb as u8);
                data.extend(call.id);
                data.extend(call.event);
                data.extend(call.generation.to_le_bytes());
                write_proof(&mut data, call.proof);
            }
            Record::Resolve(resolution) => {
                data.push(5);
                match resolution {
                    Resolution::Cancel => data.push(0),
                    Resolution::Refused => data.push(1),
                    Resolution::Repeat => data.push(2),
                    Resolution::Applied => data.push(3),
                    Resolution::Redemption(before, after) => {
                        data.push(4);
                        data.push(before.map_or(255, |r| r as u8));
                        data.push(*after as u8);
                    }
                }
            }
            Record::Issue(nonce, issued) => {
                data.push(1);
                data.extend(nonce);
                data.extend(issued.principal.0);
                data.push(issued.verb as u8);
                data.extend(issued.issued_at_ms.to_le_bytes());
                data.extend(issued.expires_at_ms.to_le_bytes());
            }
            Record::Consume(nonce) => {
                data.push(2);
                data.extend(nonce);
            }
            Record::Settlement {
                actor,
                verb,
                receipt,
                proof,
                change,
            } => {
                data.push(3);
                data.extend(actor.0);
                data.push(*verb as u8);
                write_proof(&mut data, *proof);
                data.push(u8::from(change.is_some()));
                if let Some(change) = change {
                    data.extend(change.at.to_le_bytes());
                    match change.subject {
                        Subject::Everyone => data.push(0),
                        Subject::Principal(id) => {
                            data.push(1);
                            data.extend(id.0);
                        }
                    }
                    for role in [change.before, change.after] {
                        data.push(role.map_or(255, |r| r as u8));
                    }
                }
                data.extend(
                    EventOutcome::Invocation {
                        receipt: receipt.clone(),
                        applied: matches!(receipt.disposition, Disposition::Committed { .. }),
                    }
                    .encode()?,
                );
            }
        }
        self.write_frame(data)
    }

    pub(super) fn read(&mut self) -> Result<Option<Record>> {
        let Some(frame) = self.frame()? else {
            return Ok(None);
        };
        let data = &mut frame.as_slice();
        let record = match byte(data)? {
            6 => Record::Admin(super::admin::Entry::decode(data)?),
            1 => Record::Issue(
                take(data)?,
                Issued {
                    principal: PrincipalId(take(data)?),
                    verb: verb(data)?,
                    issued_at_ms: i64::from_le_bytes(take(data)?),
                    expires_at_ms: i64::from_le_bytes(take(data)?),
                },
            ),
            2 => Record::Consume(take(data)?),
            3 => return settlement(data).map(Some),
            4 => Record::Prepare(Pending {
                actor: PrincipalId(take(data)?),
                verb: verb(data)?,
                id: take(data)?,
                event: take(data)?,
                generation: u64::from_le_bytes(take(data)?),
                proof: read_proof(data)?,
            }),
            5 => Record::Resolve(match byte(data)? {
                0 => Resolution::Cancel,
                1 => Resolution::Refused,
                2 => Resolution::Repeat,
                3 => Resolution::Applied,
                4 => Resolution::Redemption(
                    optional_role(data)?,
                    optional_role(data)?.ok_or(INVALID)?,
                ),
                _ => return Err(INVALID),
            }),
            _ => return Err(INVALID),
        };
        if !data.is_empty() {
            return Err(INVALID);
        }
        Ok(Some(record))
    }
}

pub(super) fn write_proof(data: &mut Vec<u8>, proof: Option<VerifiedReview>) {
    data.push(u8::from(proof.is_some()));
    if let Some(proof) = proof {
        data.extend(proof.nonce);
        data.extend(proof.digest);
        data.push(proof.surface as u8);
    }
}

pub(super) fn read_proof(data: &mut &[u8]) -> Result<Option<VerifiedReview>> {
    let proof = match byte(data)? {
        0 => None,
        1 => Some(VerifiedReview {
            nonce: take(data)?,
            digest: take(data)?,
            surface: match byte(data)? {
                1 => ReviewSurface::Shell,
                2 => ReviewSurface::Terminal,
                _ => return Err(INVALID),
            },
        }),
        _ => return Err(INVALID),
    };
    Ok(proof)
}

fn settlement(data: &mut &[u8]) -> Result<Record> {
    let actor = PrincipalId(take(data)?);
    let verb = verb(data)?;
    let proof = read_proof(data)?;
    let change = match byte(data)? {
        0 => None,
        1 => Some(MembershipChange {
            at: u64::from_le_bytes(take(data)?),
            by: actor,
            subject: match byte(data)? {
                0 => Subject::Everyone,
                1 => Subject::Principal(PrincipalId(take(data)?)),
                _ => return Err(INVALID),
            },
            before: optional_role(data)?,
            after: optional_role(data)?,
            cause: match verb {
                SpaceVerbId::Grant => ChangeCause::Grant,
                SpaceVerbId::Revoke => ChangeCause::Revoke,
                SpaceVerbId::Leave => ChangeCause::Leave,
                _ => return Err(INVALID),
            },
            evidence_digest: proof.map(|p| p.digest),
            surface: proof.map(|p| p.surface),
        }),
        _ => return Err(INVALID),
    };
    let EventOutcome::Invocation { receipt, .. } = EventOutcome::decode(data)? else {
        return Err(INVALID);
    };
    Ok(Record::Settlement {
        actor,
        verb,
        receipt,
        proof,
        change,
    })
}

pub(super) fn take<const N: usize>(data: &mut &[u8]) -> Result<[u8; N]> {
    let mut bytes = [0; N];
    data.read_exact(&mut bytes)?;
    Ok(bytes)
}

pub(super) fn byte(data: &mut &[u8]) -> Result<u8> {
    Ok(take::<1>(data)?[0])
}

fn verb(data: &mut &[u8]) -> Result<SpaceVerbId> {
    match byte(data)? {
        1 => Ok(SpaceVerbId::Grant),
        2 => Ok(SpaceVerbId::Revoke),
        3 => Ok(SpaceVerbId::Leave),
        4 => Ok(SpaceVerbId::Delete),
        5 => Ok(SpaceVerbId::Invite),
        6 => Ok(SpaceVerbId::Recover),
        7 => Ok(SpaceVerbId::Withdraw),
        8 => Ok(SpaceVerbId::Redeem),
        9 => Ok(SpaceVerbId::Instantiate),
        10 => Ok(SpaceVerbId::Bind),
        11 => Ok(SpaceVerbId::Remove),
        12 => Ok(SpaceVerbId::Forget),
        13 => Ok(SpaceVerbId::Branch),
        14 => Ok(SpaceVerbId::Merge),
        15 => Ok(SpaceVerbId::Discard),
        16 => Ok(SpaceVerbId::Undo),
        _ => Err(INVALID),
    }
}

fn optional_role(data: &mut &[u8]) -> Result<Option<Role>> {
    match byte(data)? {
        0 => Ok(Some(Role::Sender)),
        1 => Ok(Some(Role::Reader)),
        2 => Ok(Some(Role::Writer)),
        3 => Ok(Some(Role::Owner)),
        255 => Ok(None),
        _ => Err(INVALID),
    }
}
