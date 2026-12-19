//! Tier 1 browser host. One connection is one isolated page. The script
//! sees only site-bound operations and never contacts a website.

use std::{
    collections::BTreeMap,
    io::{self, Read, Write},
    net::{Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream},
    sync::{Arc, Condvar, Mutex},
    thread::{self, JoinHandle},
    time::Duration,
};

use serde_json::{Value, json};

/// A one-pixel grayscale PNG for screenshot requests.
pub const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x01\0\0\0\x01\x08\x04\0\0\0\xb5\x1c\x0c\x02\0\0\0\x0bIDATx\xdac\xfc\xff\x1f\0\x03\x03\x02\0\xef\xa2\xa7\x5b\0\0\0\0IEND\xaeB`\x82";

/// One request as the host received it. The connection number is local to
/// the kit and lets a test distinguish the pages of two roles.
#[derive(Clone, Debug)]
pub struct Request {
    pub connection: usize,
    pub body: Value,
}

/// A scripted result, optionally followed by the raw bytes of a screenshot.
pub struct Reply {
    pub body: Value,
    pub image: Vec<u8>,
}

impl Reply {
    /// Returns the committed address and the result of the operation.
    pub fn page(url: &str, result: Value) -> Self {
        Self {
            body: json!({"url":url,"result":result}),
            image: vec![],
        }
    }
}

#[derive(Default)]
struct State {
    requests: Vec<Request>,
    connections: BTreeMap<usize, TcpStream>,
    stopping: bool,
}

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    changed: Condvar,
}

/// A loopback browser peer with a separate connection for each role.
pub struct BrowserHost {
    address: SocketAddr,
    shared: Arc<Shared>,
    listener: Option<JoinHandle<()>>,
}

impl BrowserHost {
    /// Starts a host for one reserved origin. A script returning None
    /// leaves the operation pending until the browser disconnects.
    pub fn start(
        site: &str,
        respond: impl Fn(&Request) -> Option<Reply> + Send + Sync + 'static,
    ) -> io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let address = listener.local_addr()?;
        let site = site.to_owned();
        let shared = Arc::new(Shared::default());
        let host = shared.clone();
        let respond = Arc::new(respond);
        let listener = thread::spawn(move || {
            let mut workers = Vec::new();
            for (id, stream) in listener.incoming().enumerate() {
                let Ok(stream) = stream else { break };
                let mut state = host.state.lock().unwrap();
                if state.stopping {
                    break;
                }
                let Ok(control) = stream.try_clone() else {
                    continue;
                };
                state.connections.insert(id, control);
                drop(state);
                let shared = host.clone();
                let respond = respond.clone();
                let site = site.clone();
                workers.push(thread::spawn(move || {
                    let _ = serve(stream, id, &site, &shared, &*respond);
                    shared.state.lock().unwrap().connections.remove(&id);
                    shared.changed.notify_all();
                }));
            }
            for worker in workers {
                worker.join().unwrap();
            }
        });
        Ok(Self {
            address,
            shared,
            listener: Some(listener),
        })
    }

    pub fn address(&self) -> SocketAddr {
        self.address
    }

    /// Returns all requests, including those with an invalid binding.
    pub fn recorded(&self) -> Vec<Request> {
        self.shared.state.lock().unwrap().requests.clone()
    }

    /// Waits for the last session to disconnect.
    pub fn disconnected(&self, limit: Duration) -> bool {
        self.shared
            .changed
            .wait_timeout_while(self.shared.state.lock().unwrap(), limit, |state| {
                !state.connections.is_empty()
            })
            .unwrap()
            .0
            .connections
            .is_empty()
    }
}

impl Drop for BrowserHost {
    fn drop(&mut self) {
        let mut state = self.shared.state.lock().unwrap();
        state.stopping = true;
        for stream in state.connections.values() {
            let _ = stream.shutdown(Shutdown::Both);
        }
        drop(state);
        let _ = TcpStream::connect(self.address);
        if let Some(listener) = self.listener.take() {
            listener.join().unwrap();
        }
    }
}

fn serve(
    mut stream: TcpStream,
    connection: usize,
    site: &str,
    shared: &Shared,
    respond: &dyn Fn(&Request) -> Option<Reply>,
) -> io::Result<()> {
    stream.write_all(b"browser-host\n")?;
    loop {
        let mut length = [0; 4];
        stream.read_exact(&mut length)?;
        let length = u32::from_be_bytes(length) as usize;
        if length > 65536 {
            return Ok(());
        }
        let mut buffer = vec![0; length];
        stream.read_exact(&mut buffer)?;
        let body: Value = serde_json::from_slice(&buffer)?;
        let request = Request { connection, body };
        shared.state.lock().unwrap().requests.push(request.clone());
        let body = &request.body;
        if body["site"] != site
            || body.get("pin") != Some(&Value::Null)
            || !site.ends_with(".test")
            || !body["operation"].is_object()
            || body.as_object().is_none_or(|obj| obj.len() != 3)
        {
            return Ok(());
        }
        let Some(reply) = respond(&request) else {
            let _ = stream.read(&mut [0]);
            return Ok(());
        };
        let bytes = serde_json::to_vec(&reply.body)?;
        stream.write_all(&(bytes.len() as u32).to_be_bytes())?;
        stream.write_all(&bytes)?;
        stream.write_all(&reply.image)?;
    }
}
