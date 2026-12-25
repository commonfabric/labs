//! A length-prefixed frame contains a version, operation, direction,
//! correlation number and ordered length-delimited fields. Both principals
//! sign the handshake. Each direction encrypts the body, authenticates the
//! length and header, and uses its own implicit sequence number as the nonce.

use std::{
    io::{Read, Write},
    net::TcpStream,
    time::Duration,
};

use aws_lc_rs::aead::{Aad, CHACHA20_POLY1305, LessSafeKey, Nonce, UnboundKey};
use sha2::{Digest, Sha256};

use super::{PeerError, PeerResult, disconnected, invalid};
use commonfabric_core_exec::remote::{Failure::Refusal, Key, Missing, Outcome};
use commonfabric_core_identity::{
    MlDsa65Did, PUBLIC_KEY_LEN, PublicKey, SIGNATURE_LEN, SigningKey, verify_signature,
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
/// Opens every frame between peers. Its last byte is the version of the
/// frame layout, which changes whenever a frame or its trailer does, so
/// peers of different layouts refuse each other at the frame header.
const MAGIC: &[u8; 5] = b"CRPW\x05";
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
    Releases,
    Material,
    PathUpdate,
    PathRelease,
    TopologyUpdate,
    RuleWatch,
    RuleWake,
    RoleCheck,
    RuleEndAck,
}

impl Kind {
    fn parse(tag: u8) -> Outcome<Self> {
        use Kind::*;
        [
            Hello,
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
            Releases,
            Material,
            PathUpdate,
            PathRelease,
            TopologyUpdate,
            RuleWatch,
            RuleWake,
            RoleCheck,
            RuleEndAck,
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

const TAG: usize = 16;

// RFC 2104 with fixed 32-byte keys and SHA-256's 64-byte block.
fn hmac(key: &Key, parts: &[&[u8]]) -> Key {
    let pad = |byte| {
        let mut block = [byte; 64];
        for (v, k) in block.iter_mut().zip(key) {
            *v ^= k;
        }
        Sha256::new().chain_update(block)
    };
    let mut inner = pad(0x36);
    for part in parts {
        inner.update(part);
    }
    pad(0x5c).chain_update(inner.finalize()).finalize().into()
}

fn check_tag(expected: &Key, supplied: &[u8]) -> Outcome<()> {
    let supplied: &Key = supplied.try_into().map_err(invalid)?;
    let mut difference = 0;
    for (a, b) in expected.iter().zip(supplied) {
        difference |= std::hint::black_box(a ^ b);
    }
    if difference != 0 {
        return Err(Refusal);
    }
    Ok(())
}

/// One half of a connection. Only the socket writer or reader owns its counter.
pub struct Traffic {
    key: LessSafeKey,
    sequence: u64,
}

impl Traffic {
    fn new(secret: &Key, sender: &Key) -> Self {
        let key = hmac(secret, &[b"cf-row-peer/traffic/v4\0", sender, &[1]]);
        Self {
            key: LessSafeKey::new(
                UnboundKey::new(&CHACHA20_POLY1305, &key)
                    .expect("SHA-256 produces a 32-byte ChaCha20 key"),
            ),
            sequence: 0,
        }
    }

    // Reject the entire batch before consuming its first sequence number.
    pub fn check_batch(&self, bodies: &[Vec<u8>]) -> Outcome<()> {
        self.sequence
            .checked_add(bodies.len() as u64)
            .ok_or(Refusal)?;
        if bodies.iter().any(|b| b.len() > MAX - HEADER - TAG) {
            return Err(Refusal);
        }
        Ok(())
    }

    pub fn next(&self) -> Outcome<u64> {
        self.sequence.checked_add(1).ok_or(Refusal)
    }

    fn nonce(&mut self) -> Outcome<Nonce> {
        self.sequence = self.next()?;
        let mut bytes = [0; 12];
        bytes[4..].copy_from_slice(&self.sequence.to_be_bytes());
        Ok(Nonce::assume_unique_for_key(bytes))
    }

    pub fn seal(&mut self, frame: &Frame, output: &mut Vec<u8>) -> Outcome<()> {
        if frame.body.len() > MAX - HEADER - TAG {
            return Err(Refusal);
        }
        let nonce = self.nonce()?;
        let start = output.len();
        frame.encode(output, TAG)?;
        let (header, body) = output[start..].split_at_mut(4 + HEADER);
        let tag = self
            .key
            .seal_in_place_separate_tag(nonce, Aad::from(header), body)
            .map_err(invalid)?;
        output.extend_from_slice(tag.as_ref());
        Ok(())
    }

    pub fn receive(&mut self, stream: &mut TcpStream, timeout: Duration) -> Outcome<Frame> {
        // A quiet session can stay open indefinitely. A partial frame has
        // the same read timeout as the handshake.
        let mut prefix = [0; 4];
        stream.read_exact(&mut prefix[..1]).map_err(disconnected)?;
        stream
            .set_read_timeout(Some(timeout))
            .map_err(disconnected)?;
        stream.read_exact(&mut prefix[1..]).map_err(disconnected)?;
        let data = read(stream, prefix, TAG, MAX)?;
        stream.set_read_timeout(None).map_err(disconnected)?;
        self.verify(data)
    }

    fn verify(&mut self, mut data: Vec<u8>) -> Outcome<Frame> {
        let nonce = self.nonce()?;
        let (header, body) = data.split_at_mut_checked(4 + HEADER).ok_or(Refusal)?;
        self.key
            .open_in_place(nonce, Aad::from(header), body)
            .map_err(invalid)?;
        let frame = Frame::decode(&data[..data.len() - TAG])?;
        if matches!(frame.kind, Kind::Hello | Kind::Proof)
            || frame.id == 0
            || (!frame.reply && frame.id != self.sequence)
        {
            return Err(Refusal);
        }
        Ok(frame)
    }
}

fn read(stream: &mut TcpStream, prefix: [u8; 4], proof: usize, limit: usize) -> Outcome<Vec<u8>> {
    let n = u32::from_le_bytes(prefix) as usize;
    if !(HEADER + proof..=limit).contains(&n) {
        return Err(Refusal);
    }
    let mut data = vec![0; n + 4];
    data[..4].copy_from_slice(&prefix);
    stream.read_exact(&mut data[4..]).map_err(disconnected)?;
    Ok(data)
}

impl Frame {
    fn encode(&self, bytes: &mut Vec<u8>, proof: usize) -> Outcome<()> {
        let n = HEADER + self.body.len() + proof;
        if n > MAX {
            return Err(Refusal);
        }
        bytes.reserve(n + 4);
        bytes.extend((n as u32).to_le_bytes());
        bytes.extend(MAGIC);
        bytes.extend([self.kind as u8, self.reply as u8]);
        bytes.extend(self.id.to_le_bytes());
        bytes.extend(&self.body);
        Ok(())
    }

    fn decode(bytes: &[u8]) -> Outcome<Self> {
        let msg = bytes[4..].strip_prefix(MAGIC).ok_or(Refusal)?;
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
    [b"cf-row-peer/handshake/v5\0".as_slice(), session, bytes].concat()
}

/// Both ends prove possession over the same transcript in canonical DID order.
/// Returns the peer's public key beside the traffic keys.
///
/// A signature follows each frame, alone. The hello frame carries the
/// sender's public key after its signature, and the proof frame's signature
/// is verified with that key.
pub fn authenticate(
    stream: &mut TcpStream,
    key: &SigningKey,
    peer: &MlDsa65Did,
    shared_secret: &Key,
) -> Outcome<(Traffic, Traffic, PublicKey)> {
    let local = key.did().digest();
    let remote = peer.digest();
    if local == remote {
        return Err(Refusal);
    }
    let mut nonce = [0; 32];
    getrandom::fill(&mut nonce).map_err(invalid)?;
    let mut held: Option<PublicKey> = None;
    let mut exchange = |kind, body, session: &Key| {
        let presents = kind == Kind::Hello;
        let trailing = SIGNATURE_LEN + if presents { PUBLIC_KEY_LEN } else { 0 };
        let frame = Frame {
            kind,
            reply: false,
            id: 0,
            body,
        };
        let mut bytes = Vec::new();
        frame.encode(&mut bytes, trailing)?;
        bytes.extend(key.try_sign(&statement(session, &bytes)).map_err(invalid)?);
        if presents {
            bytes.extend(key.public_key());
        }
        stream.write_all(&bytes).map_err(disconnected)?;
        let mut prefix = [0; 4];
        stream.read_exact(&mut prefix).map_err(disconnected)?;
        let data = read(stream, prefix, trailing, 8192)?;
        let (bytes, tail) = data.split_at(data.len() - trailing);
        let (signature, presented) = tail.split_at(SIGNATURE_LEN);
        let remote_key: PublicKey = match held {
            Some(key) => key,
            None => presented.try_into().map_err(invalid)?,
        };
        if verify_signature(&remote_key, &statement(session, bytes), signature).map_err(invalid)?
            != *peer
        {
            return Err(Refusal);
        }
        held = Some(remote_key);
        let received = Frame::decode(bytes)?;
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
    // HKDF extract with the public transcript as salt. Bind key confirmation
    // to the sender and keep it separate from both traffic keys.
    let secret = hmac(&session, &[shared_secret]);
    let confirm = |sender: &Key| hmac(&secret, &[b"cf-row-peer/confirm/v4\0", sender, &[1]]);
    let proof = exchange(Kind::Proof, pack(&[&remote, &confirm(&local)])?, &session)?;
    let [target, tag] = fields(&proof)?;
    if target != local {
        return Err(Refusal);
    }
    check_tag(&confirm(&remote), tag)?;
    Ok((
        Traffic::new(&secret, &local),
        Traffic::new(&secret, &remote),
        held.ok_or(Refusal)?,
    ))
}

pub fn response(result: PeerResult<Vec<u8>>) -> Outcome<Vec<u8>> {
    use Missing::*;
    let code = match result {
        Ok(bytes) => return pack(&[&[0], &bytes]),
        Err(PeerError::Refusal) => 1,
        Err(PeerError::Limit(limit)) => {
            eprintln!("Refused a request of another server: {limit}");
            1
        }
        Err(PeerError::TopologyError) => 3,
        Err(PeerError::Unavailable(reason)) => match reason {
            Binding => 2,
            Lease => 4,
            Unreachable => 5,
            Generation => 6,
            Gap => 7,
            Obsolete => 8,
        },
    };
    pack(&[&[code], &[]])
}

pub fn unpack_response(body: &[u8]) -> PeerResult<Vec<u8>> {
    use Missing::*;
    let [status, data] = fields(body)?;
    if status == [0] {
        return Ok(data.to_vec());
    }
    if !data.is_empty() {
        return Err(PeerError::Refusal);
    }
    Err(PeerError::Unavailable(match status {
        [3] => return Err(PeerError::TopologyError),
        [2] => Binding,
        [4] => Lease,
        [5] => Unreachable,
        [6] => Generation,
        [7] => Gap,
        [8] => Obsolete,
        _ => return Err(PeerError::Refusal),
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
        &c.key,
    ])
}
pub fn parse_confirmation(data: &[u8]) -> Outcome<FenceConfirmation> {
    let [space, generation, pos, head, digest, until, signature, key] = fields(data)?;
    Ok(FenceConfirmation {
        space_id: fixed(space)?,
        generation: number(generation)?,
        confirmed_position: number(pos)?,
        space_position: number(head)?,
        request_digest: fixed(digest)?,
        valid_until_ms: number(until)?,
        key: key.into(),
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
    pack(&[
        &spend(&req)?,
        &s.position.to_le_bytes(),
        &s.signature,
        &s.key,
    ])
}
pub fn parse_receipt(data: &[u8]) -> Outcome<SpendReceipt> {
    let [request, pos, sig, key] = fields(data)?;
    let s = parse_spend(request)?;
    Ok(SpendReceipt {
        space_id: s.space_id,
        generation: s.generation,
        position: number(pos)?,
        claim: s.claim,
        request_id: s.request_id,
        key: key.into(),
        signature: sig.into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hmac_matches_rfc_4231_case_one() {
        let mut key = [0; 32];
        key[..20].fill(0x0b);
        assert_eq!(
            hex::encode(hmac(&key, &[b"Hi ", b"There"])),
            "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7"
        );
    }

    // Computed independently with Node's ChaCha20-Poly1305 (RFC 8439) from
    // the same traffic key, nonce, header and body.
    #[test]
    fn a_sealed_frame_is_standard_chacha20_poly1305_over_its_header() {
        let sealed = "3a000000435250570503012a000000000000000262fa6cb9f83bea7e3ef9e9af\
                      4a69e00d35ed67fcf921bd67bd3ec3b56a12572eb6590cb8d5433ba78817";
        let frame = Frame {
            kind: Kind::Stage,
            reply: true,
            id: 42,
            body: b"private replication payload".to_vec(),
        };
        let mut output = vec![];
        Traffic::new(&[1; 32], &[2; 32])
            .seal(&frame, &mut output)
            .unwrap();
        assert_eq!(hex::encode(&output), sealed);
        let opened = Traffic::new(&[1; 32], &[2; 32])
            .verify(hex::decode(sealed).unwrap())
            .unwrap();
        assert_eq!(opened.body, frame.body);
    }

    #[test]
    fn a_reply_authenticates_every_byte_its_direction_and_its_place_in_the_stream() {
        let traffic = || Traffic::new(&[1; 32], &[2; 32]);
        let mut tx = traffic();
        let reply = Frame {
            kind: Kind::Stage,
            reply: true,
            id: 42,
            body: b"private replication payload".to_vec(),
        };
        let mut first = vec![];
        let mut second = vec![];
        tx.seal(&reply, &mut first).unwrap();
        tx.seal(&reply, &mut second).unwrap();
        assert!(!first.windows(reply.body.len()).any(|w| w == reply.body));
        assert_ne!(
            first[4 + HEADER..first.len() - TAG],
            second[4 + HEADER..second.len() - TAG]
        );
        for i in 0..first.len() {
            let mut changed = first.clone();
            changed[i] ^= 1;
            assert!(traffic().verify(changed).is_err());
        }
        assert!(
            Traffic::new(&[1; 32], &[3; 32])
                .verify(first.clone())
                .is_err()
        );
        assert!(
            Traffic::new(&[3; 32], &[2; 32])
                .verify(first.clone())
                .is_err()
        );
        assert!(traffic().verify(second.clone()).is_err());
        let mut rx = traffic();
        assert_eq!(rx.verify(first.clone()).unwrap().id, 42);
        assert_eq!(rx.verify(second).unwrap().body, reply.body);
        assert!(rx.verify(first).is_err());
        let oversized = vec![0; MAX - HEADER - TAG + 1];
        assert!(tx.check_batch(&[oversized]).is_err());
        tx.sequence = u64::MAX - 1;
        assert!(tx.check_batch(&[vec![], vec![]]).is_err());
        assert!(tx.check_batch(&[vec![]]).is_ok());
        tx.sequence = u64::MAX;
        assert!(tx.seal(&reply, &mut vec![]).is_err());
    }
}
