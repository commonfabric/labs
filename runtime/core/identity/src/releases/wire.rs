//! Little-endian FOLLOW envelopes share the delegation codec's bounded
//! fields, ASCII DIDs and fixed-width signature and key suffix.

use super::*;
use crate::{
    Form, MAX_DELEGATION_CHAIN_LEN,
    delegation::wire::{
        EARLIER_FOLLOW, MAX_BYTES, MAX_ITEMS, Reader, earlier_record, fits_in, key, open,
        open_earlier, signed,
    },
};

const DOMAIN: &[u8] = b"cf-row/follow-v2\0";

fn count(out: &mut Vec<u8>, n: usize) -> Result<()> {
    if n > MAX_ITEMS {
        return Err(Invalid);
    }
    out.extend((n as u32).to_le_bytes());
    Ok(())
}

fn blob(out: &mut Vec<u8>, value: &[u8]) -> Result<()> {
    if value.len() > MAX_BYTES || out.len() + value.len() + 4 > MAX_BYTES {
        return Err(Invalid);
    }
    out.extend((value.len() as u32).to_le_bytes());
    out.extend(value);
    Ok(())
}

fn optional(out: &mut Vec<u8>, hash: Option<Hash>) {
    out.push(hash.is_some() as u8);
    if let Some(hash) = hash {
        out.extend(hash);
    }
}

fn pairs(out: &mut Vec<u8>, items: &[(u32, u32)]) -> Result<()> {
    count(out, items.len())?;
    if items.windows(2).any(|p| p[0].0 >= p[1].0) {
        return Err(Invalid);
    }
    for (from, to) in items {
        out.extend(from.to_le_bytes());
        out.extend(to.to_le_bytes());
    }
    Ok(())
}

impl Statement {
    /// Returns what the signature covers: the `Sig_structure` of the
    /// `COSE_Sign1` whose payload is [`Self::signing_bytes`].
    pub fn to_be_signed(&self) -> Result<Vec<u8>> {
        Ok(crate::cose::to_be_signed(&self.signing_bytes()?))
    }

    /// Returns the domain and the fields, which are the payload of the
    /// statement's `COSE_Sign1`.
    pub fn signing_bytes(&self) -> Result<Vec<u8>> {
        self.statement_in(Form::Current)
    }

    /// Returns the statement of a record in `form`: its purpose and the
    /// fields.
    pub(crate) fn statement_in(&self, form: Form) -> Result<Vec<u8>> {
        let (tag, authority, space, lineage, number) = match self {
            Self::Publication(p) => (
                match p.action {
                    Action::Release { .. } => 0,
                    Action::Retract { .. } => 1,
                    Action::Deprecate { .. } => 2,
                    Action::HandOver { .. } => 3,
                },
                &p.publisher,
                &p.source_space,
                p.lineage,
                p.number,
            ),
            Self::Upgrade(u) => (4, &u.server, &u.space, u.lineage, u.number),
        };
        let mut out = match form {
            Form::Current => DOMAIN,
            Form::Earlier => EARLIER_FOLLOW,
        }
        .to_vec();
        out.push(tag);
        out.extend(authority.as_str().as_bytes());
        out.extend(space.as_str().as_bytes());
        out.extend(lineage);
        out.extend(number.to_le_bytes());
        match self {
            Self::Publication(p) => {
                optional(&mut out, p.previous);
                if p.chain.len() > MAX_DELEGATION_CHAIN_LEN {
                    return Err(Invalid);
                }
                count(&mut out, p.chain.len())?;
                for link in &p.chain {
                    blob(&mut out, &link.encode()?)?;
                }
                match &p.action {
                    Action::Release {
                        plan,
                        subplans,
                        lock,
                        bundle,
                        revision,
                        base,
                        issued_at_ms,
                    } => {
                        out.extend(plan);
                        count(&mut out, subplans.len())?;
                        for hash in subplans {
                            out.extend(hash);
                        }
                        out.extend(lock);
                        optional(&mut out, *bundle);
                        out.extend(revision.to_le_bytes());
                        out.extend(base.to_le_bytes());
                        out.extend(issued_at_ms.to_le_bytes());
                    }
                    Action::Retract {
                        target,
                        reason,
                        issued_at_ms,
                    } => {
                        out.extend(target.to_le_bytes());
                        blob(&mut out, reason.as_bytes())?;
                        out.extend(issued_at_ms.to_le_bytes());
                    }
                    Action::Deprecate { note, replacement } => {
                        blob(&mut out, note.as_bytes())?;
                        if let Some(r) = replacement {
                            out.push(if r.map.is_some() { 2 } else { 1 });
                            out.extend(r.source_space.as_str().as_bytes());
                            out.extend(r.lineage);
                            if let Some(m) = &r.map {
                                out.extend(m.publisher.as_str().as_bytes());
                                out.extend(m.number.to_le_bytes());
                                pairs(&mut out, &m.sinks)?;
                                pairs(&mut out, &m.verbs)?;
                            }
                        } else {
                            out.push(0);
                        }
                    }
                    Action::HandOver { successor } => out.extend(successor.as_str().as_bytes()),
                }
            }
            Self::Upgrade(u) => {
                out.extend(u.follow_id);
                out.extend(u.owner.as_str().as_bytes());
                out.extend(u.publisher.as_str().as_bytes());
                out.extend(u.release_digest);
                out.extend(u.prior_plan);
                out.extend(u.new_plan);
                blob(&mut out, &u.reach)?;
                blob(&mut out, &u.difference)?;
                out.extend(u.position.to_le_bytes());
            }
        }
        if !fits_in(form, out.len()) {
            return Err(Invalid);
        }
        Ok(out)
    }
}

fn number(r: &mut Reader<'_>) -> Result<u64> {
    Ok(u64::from_le_bytes(r.fixed()?))
}
fn read_blob<'a>(r: &mut Reader<'a>) -> Result<&'a [u8]> {
    let n = u32::from_le_bytes(r.fixed()?) as usize;
    r.take(n)
}
fn text(r: &mut Reader<'_>) -> Result<String> {
    Ok(str::from_utf8(read_blob(r)?)
        .map_err(|_| Invalid)?
        .to_owned())
}
fn read_pairs(r: &mut Reader<'_>) -> Result<Vec<(u32, u32)>> {
    (0..r.count()?)
        .map(|_| {
            Ok((
                u32::from_le_bytes(r.fixed()?),
                u32::from_le_bytes(r.fixed()?),
            ))
        })
        .collect()
}

fn read_action(r: &mut Reader<'_>, tag: u8) -> Result<Action> {
    Ok(match tag {
        0 => Action::Release {
            plan: r.fixed()?,
            subplans: (0..r.count()?).map(|_| r.fixed()).collect::<Result<_>>()?,
            lock: r.fixed()?,
            bundle: r.flag()?.then(|| r.fixed()).transpose()?,
            revision: number(r)?,
            base: number(r)?,
            issued_at_ms: number(r)?,
        },
        1 => Action::Retract {
            target: number(r)?,
            reason: text(r)?,
            issued_at_ms: number(r)?,
        },
        2 => {
            let note = text(r)?;
            let mode = r.byte()?;
            let replacement = match mode {
                0 => None,
                1 | 2 => Some(Replacement {
                    source_space: r.did()?,
                    lineage: r.fixed()?,
                    map: if mode == 2 {
                        Some(ReplacementMap {
                            publisher: r.did()?,
                            number: number(r)?,
                            sinks: read_pairs(r)?,
                            verbs: read_pairs(r)?,
                        })
                    } else {
                        None
                    },
                }),
                _ => return Err(Invalid),
            };
            Action::Deprecate { note, replacement }
        }
        3 => Action::HandOver {
            successor: r.did()?,
        },
        _ => return Err(Invalid),
    })
}

impl SignedStatement {
    /// Writes the `COSE_Sign1` and then the signer's key. A record of the
    /// earlier version is written as it was read.
    pub fn encode(&self) -> Result<Vec<u8>> {
        let statement = self.statement.statement_in(self.form)?;
        match self.form {
            Form::Current => signed(&statement, &self.signature, &self.key),
            Form::Earlier => earlier_record(statement, &self.key, &self.signature),
        }
        .map_err(|_| Invalid)
    }

    /// Returns what the signature covers: the `Sig_structure` of the
    /// `COSE_Sign1` whose payload is the statement. For a record of the
    /// earlier version it is the statement itself.
    pub fn to_be_signed(&self) -> Result<Vec<u8>> {
        let statement = self.statement.statement_in(self.form)?;
        Ok(match self.form {
            Form::Current => crate::cose::to_be_signed(&statement),
            Form::Earlier => statement,
        })
    }

    /// Whether the record is one of the earlier version.
    pub fn is_earlier(&self) -> bool {
        self.form == Form::Earlier
    }

    /// Reads a record in the current form, which is the only form a client
    /// may present. Rejects noncanonical fields and trailing bytes before
    /// verification.
    pub fn decode(bytes: &[u8]) -> Result<Self> {
        Self::read(bytes, false).map_err(|_| Invalid)
    }

    /// Reads a record that a store holds, or that a server serves from its
    /// store, in the current form or in that of the earlier version
    /// ([`Form::Earlier`]).
    pub fn decode_stored(bytes: &[u8]) -> Result<Self> {
        Self::read(bytes, true).map_err(|_| Invalid)
    }

    fn read(bytes: &[u8], stored: bool) -> Result<Self> {
        let earlier = if stored {
            open_earlier(bytes, EARLIER_FOLLOW)?
        } else {
            None
        };
        let (form, payload, signature, held) = match earlier {
            Some((statement, signature, held)) => (Form::Earlier, statement, signature, held),
            None => {
                let (payload, signature, rest) = open(bytes)?;
                (Form::Current, payload, signature, key(rest)?)
            }
        };
        let purpose = match form {
            Form::Current => DOMAIN,
            Form::Earlier => EARLIER_FOLLOW,
        };
        let mut r = Reader::new(payload, purpose)?;
        let tag = r.byte()?;
        let authority = r.did()?;
        let space = r.did()?;
        let lineage = r.fixed()?;
        let n = number(&mut r)?;
        let statement = if tag == 4 {
            Statement::Upgrade(UpgradeRecord {
                server: authority,
                space,
                lineage,
                number: n,
                follow_id: r.fixed()?,
                owner: r.did()?,
                publisher: r.did()?,
                release_digest: r.fixed()?,
                prior_plan: r.fixed()?,
                new_plan: r.fixed()?,
                reach: read_blob(&mut r)?.to_vec(),
                difference: read_blob(&mut r)?.to_vec(),
                position: number(&mut r)?,
            })
        } else {
            let previous = r.flag()?.then(|| r.fixed()).transpose()?;
            let len = r.count()?;
            if len > MAX_DELEGATION_CHAIN_LEN {
                return Err(Invalid);
            }
            let chain = (0..len)
                .map(|_| {
                    let link = read_blob(&mut r)?;
                    if stored {
                        Delegation::decode_stored(link)
                    } else {
                        Delegation::decode(link)
                    }
                })
                .collect::<Result<_>>()?;
            Statement::Publication(PublicationStatement {
                publisher: authority,
                source_space: space,
                lineage,
                number: n,
                previous,
                chain,
                action: read_action(&mut r, tag)?,
            })
        };
        r.end()?;
        let result = Self {
            statement,
            key: held,
            signature,
            form,
        };
        if result.encode()? != bytes {
            return Err(Invalid);
        }
        Ok(result)
    }
}
