//! Test-only TCP relay. A held frame leaves the forwarding path so that
//! another frame on the same socket can overtake it in either direction.

use commonfabric_core_server::peers::Kind;
use std::{
    io::{self, Read, Write},
    net::{Shutdown, SocketAddr, TcpListener, TcpStream},
    sync::{Arc, Mutex, mpsc},
    thread,
    time::Duration,
};

#[derive(Default, Debug, Clone, Copy)]
pub struct Stats {
    pub bytes: usize,
    pub requests: usize,
    pub replies: usize,
    pub peak: usize,
    pub waves: usize,
    pub handshake_bytes: usize,
}

pub enum Action {
    Hold,
    Drop,
    Tamper,
    Replay,
}
struct Rule {
    kind: Kind,
    reply: bool,
    action: Action,
    hit: mpsc::Sender<()>,
    release: mpsc::Receiver<()>,
}

pub struct Gate {
    hit: mpsc::Receiver<()>,
    release: mpsc::Sender<()>,
}
impl Gate {
    pub fn reached(&self) {
        self.hit
            .recv_timeout(Duration::from_secs(30))
            .expect("frame did not reach proxy");
    }
    pub fn release(self) {
        self.release.send(()).unwrap();
    }
}

#[derive(Default)]
struct State {
    stats: Stats,
    rtt: Duration,
    next: Option<Rule>,
}

pub struct Proxy {
    pub address: SocketAddr,
    state: Arc<Mutex<State>>,
}

impl Proxy {
    pub fn new(target: SocketAddr) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let state = Arc::new(Mutex::new(State::default()));
        let shared = state.clone();
        thread::spawn(move || {
            let (a, _) = listener.accept().unwrap();
            let b = TcpStream::connect(target).unwrap();
            a.set_nodelay(true).unwrap();
            b.set_nodelay(true).unwrap();
            for (mut rx, tx) in [(a.try_clone().unwrap(), b.try_clone().unwrap()), (b, a)] {
                let state = shared.clone();
                let writer = Arc::new(Mutex::new(tx));
                thread::spawn(move || {
                    while let Ok(bytes) = read(&mut rx) {
                        forward(bytes, &state, writer.clone());
                    }
                    let _ = writer.lock().unwrap().shutdown(Shutdown::Both);
                });
            }
        });
        Self { address, state }
    }
    pub fn reset(&self, ms: u64) {
        let mut s = self.state.lock().unwrap();
        s.stats = Stats::default();
        s.rtt = Duration::from_millis(ms);
    }
    pub fn stats(&self) -> Stats {
        self.state.lock().unwrap().stats
    }
    pub fn next(&self, kind: Kind, reply: bool, action: Action) -> Gate {
        let (hit, received) = mpsc::channel();
        let (resume, release) = mpsc::channel();
        let rule = Rule {
            kind,
            reply,
            action,
            hit,
            release,
        };
        assert!(self.state.lock().unwrap().next.replace(rule).is_none());
        Gate {
            hit: received,
            release: resume,
        }
    }
}

fn read(rx: &mut TcpStream) -> io::Result<Vec<u8>> {
    let mut prefix = [0; 4];
    rx.read_exact(&mut prefix)?;
    let n = u32::from_le_bytes(prefix) as usize;
    assert!((15..=2 * commonfabric_core_abi::MAX_FRAME_BYTES).contains(&n));
    let mut frame = vec![0; 4 + n];
    frame[..4].copy_from_slice(&prefix);
    rx.read_exact(&mut frame[4..])?;
    assert_eq!(&frame[4..9], b"CRPW\x01");
    Ok(frame)
}

fn forward(mut bytes: Vec<u8>, state: &Mutex<State>, writer: Arc<Mutex<TcpStream>>) {
    let kind = bytes[9];
    let reply = bytes[10] == 1;
    let mut state = state.lock().unwrap();
    let stats = &mut state.stats;
    if kind <= Kind::Proof as u8 {
        stats.handshake_bytes += bytes.len();
    } else {
        stats.bytes += bytes.len();
        if reply {
            stats.replies += 1;
        } else {
            if stats.requests == stats.replies {
                stats.waves += 1;
            }
            stats.requests += 1;
            stats.peak = stats.peak.max(stats.requests.saturating_sub(stats.replies));
        }
    }
    let delay = state.rtt / 2;
    let rule = state
        .next
        .take_if(|r| r.kind as u8 == kind && r.reply == reply);
    drop(state);
    // Independent timers inject propagation delay without serializing a burst.
    thread::spawn(move || {
        let mut replay = false;
        if let Some(rule) = rule {
            let _ = rule.hit.send(());
            match rule.action {
                Action::Hold => {
                    if rule.release.recv().is_err() {
                        return;
                    }
                }
                Action::Drop => return,
                Action::Tamper => *bytes.last_mut().unwrap() ^= 1,
                Action::Replay => replay = true,
            }
        }
        if !delay.is_zero() {
            thread::sleep(delay);
        }
        let mut tx = writer.lock().unwrap();
        let _ = tx.write_all(&bytes);
        if replay {
            let _ = tx.write_all(&bytes);
        }
    });
}
