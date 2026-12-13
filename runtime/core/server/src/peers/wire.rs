//! A length-prefixed frame contains a version, operation, direction,
//! correlation number and ordered length-delimited fields. The principal
//! signature covers all of them and both connection challenges.

use std::{
    io::{Read, Write},
    net::TcpStream,
};

use super::{disconnected, invalid};
use commonfabric_core_exec::remote::{
    Failure::{Refusal, Unavailable},
    Key, Missing, Outcome,
};
use commonfabric_core_identity::{
    MlDsa65Did, PRINCIPAL_SIGNATURE_LEN, SigningKey, verify_principal_signature,
};
use commonfabric_core_ir::plan::{LineageId, RelationId};
use commonfabric_core_store::{
    events::PrincipalId,
    fence::{FenceConfirmation, FenceDependency, SpendReceipt, SpendRequest},
    labels::ConsumedClaim,
    members::Role,
    schema::RelationKey,
};

pub const MAX: usize = 2 * commonfabric_core_abi::MAX_FRAME_BYTES;
const MAGIC: &[u8; 5] = b"CRPW\x01";
const HEADER: usize = 15;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum Kind {
    Hello = 1,
    Proof,
    Stage,
    Subscribe,
    Push,
    Repair,
    Heartbeat,
    Release,
    Revoke,
    Role,
    Home,
    Fence,
    Spend,
    Record,
}

impl Kind {
    fn parse(tag: u8) -> Outcome<Self> {
        use Kind::*;
        [
            Hello, Proof, Stage, Subscribe, Push, Repair, Heartbeat, Release, Revoke, Role, Home,
            Fence, Spend, Record,
        ]
        .into_iter()
        .find(|k| *k as u8 == tag)
        .ok_or(Refusal)
    }
}

/// Tags start at one. Reject duplicates, omissions, alternate orders and tails.
pub fn fields<const N: usize>(mut data: &[u8]) -> Outcome<[&[u8]; N]> {
    let mut result = [&[][..]; N];
    for (i, value) in result.iter_mut().enumerate() {
        let (header, rest) = data.split_first_chunk::<5>().ok_or(Refusal)?;
        if header[0] as usize != i + 1 {
            return Err(Refusal);
        }
        let n = u32::from_le_bytes(fixed(&header[1..])?) as usize;
        (*value, data) = rest.split_at_checked(n).ok_or(Refusal)?;
    }
    if !data.is_empty() {
        return Err(Refusal);
    }
    Ok(result)
}

pub fn pack(values: &[&[u8]]) -> Outcome<Vec<u8>> {
    let mut bytes = Vec::new();
    for (i, v) in values.iter().enumerate() {
        if v.len() > MAX || bytes.len() + 5 + v.len() > MAX {
            return Err(Refusal);
        }
        bytes.push((i + 1).try_into().map_err(invalid)?);
        bytes.extend((v.len() as u32).to_le_bytes());
        bytes.extend(*v);
    }
    Ok(bytes)
}

pub fn fixed<const N: usize>(v: &[u8]) -> Outcome<[u8; N]> {
    v.try_into().map_err(invalid)
}
pub fn number(v: &[u8]) -> Outcome<u64> {
    Ok(u64::from_le_bytes(fixed(v)?))
}

pub struct Frame {
    pub kind: Kind,
    pub reply: bool,
    pub id: u64,
    pub body: Vec<u8>,
}

impl Frame {
    pub fn sign(&self, key: &SigningKey, session: &Key) -> Outcome<Vec<u8>> {
        let n = HEADER + self.body.len() + PRINCIPAL_SIGNATURE_LEN;
        if n > MAX {
            return Err(Refusal);
        }
        let mut bytes = Vec::with_capacity(n + 4);
        bytes.extend((n as u32).to_le_bytes());
        bytes.extend(MAGIC);
        bytes.extend([self.kind as u8, self.reply as u8]);
        bytes.extend(self.id.to_le_bytes());
        bytes.extend(&self.body);
        let proof = key.try_sign(&statement(session, &bytes)).map_err(invalid)?;
        bytes.extend(proof);
        Ok(bytes)
    }

    pub fn receive(
        stream: &mut TcpStream,
        peer: &MlDsa65Did,
        session: &Key,
        limit: usize,
    ) -> Outcome<Self> {
        let mut prefix = [0; 4];
        stream.read_exact(&mut prefix).map_err(disconnected)?;
        let n = u32::from_le_bytes(prefix) as usize;
        if !(HEADER + PRINCIPAL_SIGNATURE_LEN..=limit).contains(&n) {
            return Err(Refusal);
        }
        let mut data = vec![0; n + 4];
        data[..4].copy_from_slice(&prefix);
        stream.read_exact(&mut data[4..]).map_err(disconnected)?;
        let (bytes, proof) = data.split_at(data.len() - PRINCIPAL_SIGNATURE_LEN);
        let msg = bytes[4..].strip_prefix(MAGIC).ok_or(Refusal)?;
        verify_principal_signature(peer.as_str(), &statement(session, bytes), proof)
            .map_err(invalid)?;
        let reply = match msg[1] {
            0 => false,
            1 => true,
            _ => return Err(Refusal),
        };
        Ok(Self {
            kind: Kind::parse(msg[0])?,
            reply,
            id: number(&msg[2..10])?,
            body: msg[10..].to_vec(),
        })
    }
}

fn statement(session: &Key, bytes: &[u8]) -> Vec<u8> {
    [b"cf-row-peer/frame/v1\0".as_slice(), session, bytes].concat()
}

/// Both ends prove possession over the same transcript in canonical DID order.
pub fn authenticate(stream: &mut TcpStream, key: &SigningKey, peer: &MlDsa65Did) -> Outcome<Key> {
    let local = key.did().digest();
    let remote = peer.digest();
    if local == remote {
        return Err(Refusal);
    }
    let mut nonce = [0; 32];
    getrandom::fill(&mut nonce).map_err(invalid)?;
    let mut exchange = |kind, body, session: &Key| {
        let frame = Frame {
            kind,
            reply: false,
            id: 0,
            body,
        };
        stream
            .write_all(&frame.sign(key, session)?)
            .map_err(disconnected)?;
        let received = Frame::receive(stream, peer, session, 8192)?;
        if received.reply || received.kind != kind || received.id != 0 {
            return Err(Refusal);
        }
        Ok(received.body)
    };
    let hello = exchange(Kind::Hello, pack(&[&remote, &nonce])?, &[0; 32])?;
    let [target, other] = fields(&hello)?;
    if target != local || other.len() != 32 {
        return Err(Refusal);
    }
    let transcript = if local < remote {
        pack(&[&local, &nonce, &remote, other])?
    } else {
        pack(&[&remote, other, &local, &nonce])?
    };
    let session = commonfabric_core_ir::bundle::content_hash(&transcript);
    let proof = exchange(Kind::Proof, pack(&[&remote])?, &session)?;
    if fields::<1>(&proof)? != [local.as_slice()] {
        return Err(Refusal);
    }
    Ok(session)
}

pub fn response(result: Outcome<Vec<u8>>) -> Outcome<Vec<u8>> {
    use Missing::*;
    let code = match result {
        Ok(bytes) => return pack(&[&[0], &bytes]),
        Err(Refusal) => 1,
        Err(Unavailable(reason)) => match reason {
            Binding => 2,
            Space => 3,
            Lease => 4,
            Unreachable => 5,
            Generation => 6,
            Gap => 7,
            Obsolete => 8,
        },
    };
    pack(&[&[code], &[]])
}

pub fn unpack_response(body: &[u8]) -> Outcome<Vec<u8>> {
    use Missing::*;
    let [status, data] = fields(body)?;
    if status == [0] {
        return Ok(data.to_vec());
    }
    if !data.is_empty() {
        return Err(Refusal);
    }
    Err(Unavailable(match status {
        [2] => Binding,
        [3] => Space,
        [4] => Lease,
        [5] => Unreachable,
        [6] => Generation,
        [7] => Gap,
        [8] => Obsolete,
        _ => return Err(Refusal),
    }))
}

pub fn dependency(d: &FenceDependency) -> Outcome<Vec<u8>> {
    let grants = d.required_grants.concat();
    let mut members = vec![];
    for (id, role) in &d.required_members {
        members.extend(id.0);
        members.push(*role as u8);
    }
    let mut rows = vec![];
    for (key, id, version) in &d.relied_rows {
        rows.extend(key.lineage.0);
        rows.extend(key.relation.0.to_le_bytes());
        rows.extend(id);
        rows.extend(version.to_le_bytes());
    }
    pack(&[
        &d.space_id,
        &d.expected_generation.to_le_bytes(),
        &d.relied_position.to_le_bytes(),
        &grants,
        &members,
        &rows,
    ])
}

pub fn parse_dependency(data: &[u8]) -> Outcome<FenceDependency> {
    let [space, generation, position, grants, members, rows] = fields(data)?;
    fn records(bytes: &[u8], width: usize) -> Outcome<std::slice::ChunksExact<'_, u8>> {
        let chunks = bytes.chunks_exact(width);
        if !chunks.remainder().is_empty() || chunks.len() > 65536 {
            return Err(Refusal);
        }
        Ok(chunks)
    }
    Ok(FenceDependency {
        space_id: fixed(space)?,
        expected_generation: number(generation)?,
        relied_position: number(position)?,
        required_grants: records(grants, 32)?.map(fixed).collect::<Outcome<_>>()?,
        required_members: records(members, 33)?
            .map(|m| {
                Ok((
                    PrincipalId(fixed(&m[..32])?),
                    match m[32] {
                        0 => Role::Sender,
                        1 => Role::Reader,
                        2 => Role::Writer,
                        3 => Role::Owner,
                        _ => return Err(Refusal),
                    },
                ))
            })
            .collect::<Outcome<_>>()?,
        relied_rows: records(rows, 76)?
            .map(|r| {
                Ok((
                    RelationKey {
                        lineage: LineageId(fixed(&r[..32])?),
                        relation: RelationId(u32::from_le_bytes(fixed(&r[32..36])?)),
                    },
                    fixed(&r[36..68])?,
                    number(&r[68..])?,
                ))
            })
            .collect::<Outcome<_>>()?,
    })
}

pub fn confirmation(c: &FenceConfirmation) -> Outcome<Vec<u8>> {
    pack(&[
        &c.space_id,
        &c.generation.to_le_bytes(),
        &c.confirmed_position.to_le_bytes(),
        &c.space_position.to_le_bytes(),
        &c.request_digest,
        &c.valid_until_ms.to_le_bytes(),
        &c.signature,
    ])
}
pub fn parse_confirmation(data: &[u8]) -> Outcome<FenceConfirmation> {
    let [space, generation, pos, head, digest, until, signature] = fields(data)?;
    Ok(FenceConfirmation {
        space_id: fixed(space)?,
        generation: number(generation)?,
        confirmed_position: number(pos)?,
        space_position: number(head)?,
        request_digest: fixed(digest)?,
        valid_until_ms: number(until)?,
        signature: signature.into(),
    })
}

pub fn spend(s: &SpendRequest) -> Outcome<Vec<u8>> {
    pack(&[
        &s.space_id,
        &s.generation.to_le_bytes(),
        &s.claim.class.to_le_bytes(),
        &s.claim.id,
        &s.request_id,
    ])
}
pub fn parse_spend(data: &[u8]) -> Outcome<SpendRequest> {
    let [space, generation, class, id, request] = fields(data)?;
    Ok(SpendRequest {
        space_id: fixed(space)?,
        generation: number(generation)?,
        claim: ConsumedClaim {
            class: u32::from_le_bytes(fixed(class)?),
            id: fixed(id)?,
        },
        request_id: fixed(request)?,
    })
}
pub fn receipt(s: &SpendReceipt) -> Outcome<Vec<u8>> {
    let req = SpendRequest {
        space_id: s.space_id,
        generation: s.generation,
        claim: s.claim,
        request_id: s.request_id,
    };
    pack(&[&spend(&req)?, &s.position.to_le_bytes(), &s.signature])
}
pub fn parse_receipt(data: &[u8]) -> Outcome<SpendReceipt> {
    let [request, pos, sig] = fields(data)?;
    let s = parse_spend(request)?;
    Ok(SpendReceipt {
        space_id: s.space_id,
        generation: s.generation,
        position: number(pos)?,
        claim: s.claim,
        request_id: s.request_id,
        signature: sig.into(),
    })
}
