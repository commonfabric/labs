//! A length-prefixed frame contains a version, operation, direction,
//! correlation number and ordered length-delimited fields. Both principals
//! sign the handshake. Each direction encrypts the body, authenticates the
//! length and header, and uses its own implicit sequence number as the nonce.

use std::{
    io::{Read, Write},
    net::TcpStream,
    time::{Duration, Instant},
};

use aws_lc_rs::aead::{Aad, CHACHA20_POLY1305, LessSafeKey, Nonce, UnboundKey};
use sha2::{Digest, Sha256};

use super::{Failure, Failure::Refusal, Key, Missing, Outcome, disconnected, invalid};
use commonfabric_core_identity::{
    MlDsa65Did, PUBLIC_KEY_LEN, PublicKey, SIGNATURE_LEN, SigningKey, verify_signature,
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
    Proof = 2,
    Releases = 15,
    Material = 16,
}

impl Kind {
    fn parse(tag: u8) -> Outcome<Self> {
        use Kind::*;
        [Hello, Proof, Releases, Material]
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
        let data = read(stream, TAG, MAX, timeout)?;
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

/// The prefix and body share one deadline. A partial read must not extend
/// the time a peer can hold a worker.
fn read(stream: &mut TcpStream, proof: usize, limit: usize, timeout: Duration) -> Outcome<Vec<u8>> {
    let deadline = Instant::now() + timeout;
    let mut fill = |mut bytes: &mut [u8]| -> Outcome<()> {
        while !bytes.is_empty() {
            let left = deadline
                .checked_duration_since(Instant::now())
                .ok_or_else(|| disconnected(()))?;
            stream.set_read_timeout(Some(left)).map_err(disconnected)?;
            match stream.read(bytes) {
                Ok(0) => return Err(disconnected(())),
                Ok(count) => bytes = &mut bytes[count..],
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(disconnected(e)),
            }
        }
        Ok(())
    };
    let mut prefix = [0; 4];
    fill(&mut prefix)?;
    let n = u32::from_le_bytes(prefix) as usize;
    if !(HEADER + proof..=limit).contains(&n) {
        return Err(Refusal);
    }
    let mut data = vec![0; n + 4];
    data[..4].copy_from_slice(&prefix);
    fill(&mut data[4..])?;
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
///
/// A signature follows each frame, alone. The hello frame carries the
/// sender's public key after its signature, and the proof frame's signature
/// is verified with that key.
pub fn authenticate(
    stream: &mut TcpStream,
    key: &SigningKey,
    peer: &MlDsa65Did,
    shared_secret: &Key,
    timeout: Duration,
) -> Outcome<(Traffic, Traffic)> {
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
        let data = read(stream, trailing, 8192, timeout)?;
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
    ))
}

pub fn response(result: Outcome<Vec<u8>>) -> Outcome<Vec<u8>> {
    match result {
        Ok(bytes) => pack(&[&[0], &bytes]),
        Err(Refusal) => pack(&[&[1], &[]]),
        Err(Failure::Unavailable(Missing::Unreachable)) => pack(&[&[5], &[]]),
    }
}

pub fn unpack_response(body: &[u8]) -> Outcome<Vec<u8>> {
    match fields(body)? {
        [[0], data] => Ok(data.to_vec()),
        [[5], []] => Err(Failure::Unavailable(Missing::Unreachable)),
        _ => Err(Refusal),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn different_pair_secrets_fail_the_handshake() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let a = SigningKey::from_seed(&[1; 32]);
        let b = SigningKey::from_seed(&[2; 32]);
        let remote = b.did().clone();
        let local = a.did().clone();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            assert!(
                authenticate(&mut stream, &a, &remote, &[3; 32], Duration::from_secs(5)).is_err()
            );
        });
        let mut stream = TcpStream::connect(address).unwrap();
        assert!(authenticate(&mut stream, &b, &local, &[4; 32], Duration::from_secs(5)).is_err());
        server.join().unwrap();
    }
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
        let sealed = "3a00000043525057050f012a000000000000000262fa6cb9f83bea7e3ef9e9af\
                      4a69e00d35ed67fcf921bd67bd3e9ab46b63836236398f4bee3e960324f7";
        let frame = Frame {
            kind: Kind::Releases,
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
            kind: Kind::Releases,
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
        let large = Frame {
            body: oversized,
            ..reply
        };
        assert!(tx.seal(&large, &mut vec![]).is_err());
        tx.sequence = u64::MAX;
        assert!(tx.seal(&reply, &mut vec![]).is_err());
    }
}
