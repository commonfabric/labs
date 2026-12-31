//! A pinned link for following a publication. The follower reads the list of
//! releases, then asks for the material it needs on the same connection.

mod wire;

use std::{io::Write, net::TcpStream, sync::Mutex, time::Duration};

use commonfabric_core_abi::material::{MaterialRequest, MaterialResponse};
use commonfabric_core_identity::{MlDsa65Did, SigningKey};

use self::{
    Failure::Refusal,
    wire::{Frame, Kind, Traffic, fields, fixed, pack},
};

type Key = [u8; 32];
type Outcome<T> = Result<T, Failure>;

#[derive(Debug)]
pub(crate) enum Failure {
    Refusal,
    Unavailable(Missing),
}

#[derive(Debug)]
pub(crate) enum Missing {
    Unreachable,
}

fn disconnected<T>(_: T) -> Failure {
    Failure::Unavailable(Missing::Unreachable)
}

fn invalid<T>(_: T) -> Failure {
    Refusal
}

pub(crate) enum Request {
    Releases {
        source: Key,
        lineage: Key,
        proof: Vec<u8>,
    },
    Material(MaterialRequest),
}

pub(crate) enum Reply {
    Releases(Vec<u8>),
    Material(MaterialResponse),
}

struct Connection {
    stream: TcpStream,
    send: Traffic,
    receive: Traffic,
    timeout: Duration,
}

impl Connection {
    fn write(&mut self, frame: Frame) -> Outcome<()> {
        let mut bytes = Vec::new();
        self.send.seal(&frame, &mut bytes)?;
        self.stream.write_all(&bytes).map_err(disconnected)
    }

    fn read(&mut self) -> Outcome<Frame> {
        self.receive.receive(&mut self.stream, self.timeout)
    }
}

pub(crate) struct Peer {
    remote: MlDsa65Did,
    connection: Mutex<Connection>,
    // The directory can interrupt a blocked read until this link closes.
    _done: tokio::sync::oneshot::Sender<()>,
}

impl Peer {
    pub(crate) fn open(
        mut stream: TcpStream,
        key: &SigningKey,
        remote: MlDsa65Did,
        secret: &Key,
        timeout: Duration,
        done: tokio::sync::oneshot::Sender<()>,
    ) -> Outcome<Self> {
        stream.set_nodelay(true).map_err(disconnected)?;
        stream
            .set_write_timeout(Some(timeout))
            .map_err(disconnected)?;
        let (send, receive) = wire::authenticate(&mut stream, key, &remote, secret, timeout)?;
        Ok(Self {
            remote,
            connection: Mutex::new(Connection {
                stream,
                send,
                receive,
                timeout,
            }),
            _done: done,
        })
    }

    pub(crate) fn remote(&self) -> &MlDsa65Did {
        &self.remote
    }

    /// Only the follower initiates a request, with one outstanding at a time.
    fn request(&self, kind: Kind, body: Vec<u8>) -> Outcome<Vec<u8>> {
        let mut link = self.connection.lock().unwrap();
        let id = link.send.next()?;
        link.write(Frame {
            kind,
            reply: false,
            id,
            body,
        })?;
        let answer = link.read()?;
        if !answer.reply || answer.kind != kind || answer.id != id {
            return Err(Refusal);
        }
        wire::unpack_response(&answer.body)
    }

    pub(crate) fn releases(&self, source: Key, lineage: Key, proof: &[u8]) -> Outcome<Vec<u8>> {
        self.request(Kind::Releases, pack(&[&source, &lineage, proof])?)
    }

    pub(crate) fn material(&self, req: &MaterialRequest) -> Outcome<Vec<u8>> {
        let bytes = self.request(Kind::Material, req.encode().ok_or(Refusal)?)?;
        req.decode_response(&bytes)
            .and_then(|r| r.material)
            .ok_or(Refusal)
    }

    /// The source authorizes each request separately, including each read
    /// after the release list.
    pub(crate) fn serve(&self, handle: impl FnOnce(Request) -> Option<Reply>) -> Outcome<()> {
        let mut link = self.connection.lock().unwrap();
        let Frame {
            kind,
            reply,
            id,
            body,
        } = link.read()?;
        if reply {
            return Err(Refusal);
        }
        let request = match kind {
            Kind::Releases => {
                let [source, lineage, proof] = fields(&body)?;
                Request::Releases {
                    source: fixed(source)?,
                    lineage: fixed(lineage)?,
                    proof: proof.to_vec(),
                }
            }
            Kind::Material => Request::Material(MaterialRequest::decode(&body).ok_or(Refusal)?),
            Kind::Hello | Kind::Proof => return Err(Refusal),
        };
        let answer = match (kind, handle(request)) {
            (Kind::Releases, Some(Reply::Releases(bytes))) => Ok(bytes),
            (Kind::Material, Some(Reply::Material(response))) => response.encode().ok_or(Refusal),
            _ => Err(Refusal),
        };
        link.write(Frame {
            kind,
            reply: true,
            id,
            body: wire::response(answer)?,
        })
    }
}
