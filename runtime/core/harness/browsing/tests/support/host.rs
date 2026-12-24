//! A stand-in browser host: a row client of the person's own key that hosts
//! browsing and answers the browser protocol from a fixed web of pages, so
//! that the provider's rules run end to end without the Weaver. It applies
//! the rules of a session's kind as the Weaver does, in miniature.

use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};

use harness_browsing::{
    channel::{Link, Unusable},
    message::*,
};
use harness_loop::BoxFuture;
use tokio::sync::{Notify, mpsc};

/// One element of a stand-in page.
#[derive(Clone, Debug, Default)]
pub struct Elem {
    pub node: Vec<u8>,
    pub element: Element,
    /// Where a click on it goes.
    pub goes: Option<String>,
}

/// One stand-in page.
#[derive(Clone, Debug, Default)]
pub struct Fixture {
    pub title: String,
    pub text: String,
    pub elements: Vec<Elem>,
    /// Whether its certificate is one the host did not verify.
    pub insecure: bool,
    /// The sites of its frames.
    pub frames: Vec<String>,
}

/// What the host was sent, for a test to read.
#[derive(Default)]
pub struct Log {
    pub requests: Vec<([u8; 16], Request)>,
    pub receipts: Vec<Vec<u8>>,
    pub passages: Vec<Vec<u8>>,
    pub ended: Vec<[u8; 16]>,
    /// How the person answers a hand-off or a sign-in from `owner`.
    pub declines: bool,
    /// What a locked-down session's account record says.
    pub account: Account,
    /// Whether a locked-down session's results carry no account record.
    pub unrecorded: bool,
    /// Whether the host reports a session's page as away exactly where it
    /// is not, as no host should.
    pub misplaces: bool,
    /// The features the host does not list.
    pub lacks: Vec<&'static str>,
    /// Whether the host refuses to keep a label with a session.
    pub refuses_keep: bool,
    /// Whether every link to the host is broken, as a dropped connection
    /// breaks it.
    pub broken: bool,
    /// How many channels were opened to the host.
    pub connects: usize,
    /// Whether a session's results, and its entry in a list of sessions,
    /// carry a record of labels that does not decode.
    pub garbles: bool,
    /// Whether the person never answers a hand-off or a sign-in from
    /// `owner`, which then waits until it is withdrawn.
    pub waits: bool,
    /// The requests withdrawn while they waited for the person.
    pub withdrawn: Vec<u64>,
    /// Whether the host lists `audience` and delivers a request with field 6
    /// to a page that did not load over verified TLS, as no host should.
    pub ignores_audience: bool,
    /// The action whose answers the host sends only once a test lets them
    /// go, as a host answers late, while it answers every other request.
    pub defers: Option<&'static str>,
}

struct Session {
    kind: Kind,
    bound: Option<String>,
    url: String,
    kept: Vec<Vec<u8>>,
    entered: Vec<(Vec<u8>, Value)>,
}

#[derive(Default)]
struct Scope {
    reading: bool,
    sessions: BTreeMap<String, Session>,
    kept: Vec<Vec<u8>>,
}

#[derive(Default)]
struct State {
    scopes: BTreeMap<[u8; 16], Scope>,
    channels: BTreeMap<u64, Option<[u8; 16]>>,
    next: u64,
    /// The requests waiting for the person, by channel and number.
    waiting: Vec<(u64, u64)>,
}

/// An answer the host holds back, and the channel it goes to.
type Deferred = (mpsc::UnboundedSender<Vec<u8>>, Vec<u8>);

/// The stand-in host. Each [`StandIn::connect`] is a channel to it.
#[derive(Clone)]
pub struct StandIn {
    pub log: Arc<Mutex<Log>>,
    state: Arc<Mutex<State>>,
    web: Arc<BTreeMap<String, Fixture>>,
    /// Told when a request starts to wait for the person.
    pub asked: Arc<Notify>,
    /// Told when a request that waited for the person is withdrawn.
    pub withdrawn: Arc<Notify>,
    /// The answers the host holds back, with where each goes.
    deferred: Arc<Mutex<Vec<Deferred>>>,
}

/// One channel's end at the stand-in host.
struct End {
    host: StandIn,
    channel: u64,
    replies: mpsc::UnboundedSender<Vec<u8>>,
}

impl Link for End {
    fn send(&self, bytes: Vec<u8>) -> BoxFuture<'_, Result<(), Unusable>> {
        Box::pin(async move {
            if self.host.log.lock().unwrap().broken {
                return Err(Unusable::Unreachable("the host".into()));
            }
            let defers = self.host.log.lock().unwrap().defers;
            let deferred = matches!(ToHost::decode(&bytes),
                Received::Known(ToHost::Request(r)) if Some(r.operation.action()) == defers);
            let replies = {
                let mut state = self.host.state.lock().unwrap();
                state.handle(self.channel, &bytes, &self.host)
            };
            for reply in replies {
                if deferred {
                    let held = (self.replies.clone(), reply.encode());
                    self.host.deferred.lock().unwrap().push(held);
                    self.host.asked.notify_one();
                } else {
                    let _ = self.replies.send(reply.encode());
                }
            }
            Ok(())
        })
    }
}

impl StandIn {
    /// A host with the pages of `web`.
    pub fn new(web: BTreeMap<String, Fixture>) -> Self {
        Self {
            log: Arc::default(),
            state: Arc::default(),
            web: Arc::new(web),
            asked: Arc::default(),
            withdrawn: Arc::default(),
            deferred: Arc::default(),
        }
    }

    /// Sends the answers the host held back.
    pub fn answer_deferred(&self) {
        for (to, answer) in self.deferred.lock().unwrap().drain(..) {
            let _ = to.send(answer);
        }
    }

    /// Opens a channel to the host.
    pub fn connect(&self) -> (Arc<dyn Link>, mpsc::UnboundedReceiver<Vec<u8>>) {
        self.log.lock().unwrap().connects += 1;
        let (replies, incoming) = mpsc::unbounded_channel();
        let channel = {
            let mut state = self.state.lock().unwrap();
            state.next += 1;
            let channel = state.next;
            state.channels.insert(channel, None);
            channel
        };
        (
            Arc::new(End {
                host: self.clone(),
                channel,
                replies,
            }),
            incoming,
        )
    }

    /// Ends every session of every scope, as the person's End control does.
    pub fn end_everything(&self) {
        self.state.lock().unwrap().scopes.clear();
    }
}

/// The site of `host`: its last two labels, where it has two and the last
/// is not a number. It stands in for the Public Suffix List.
pub fn site_of(host: &str) -> Option<String> {
    let labels: Vec<&str> = host.split('.').collect();
    let [.., name, top] = labels.as_slice() else {
        return None;
    };
    if top.parse::<u32>().is_ok() || name.is_empty() || top.is_empty() {
        return None;
    }
    Some(format!("https://{name}.{top}"))
}

fn site_of_url(url: &str) -> Option<String> {
    let rest = url.split_once("://")?.1;
    let host = rest.split(['/', '?', '#']).next()?;
    site_of(host)
}

/// The address an `open` names: its own, or the one behind a URL reference
/// the host minted, which a `get url` gives as `ref:` and the address.
fn address_of(address: &Address) -> Option<String> {
    match address {
        Address::Url(url) => Some(url.clone()),
        Address::UrlRef(bytes) => Some(
            std::str::from_utf8(bytes)
                .ok()?
                .strip_prefix("ref:")?
                .into(),
        ),
        Address::Held(_) => None,
    }
}

fn page_of(web: &BTreeMap<String, Fixture>, url: &str) -> Fixture {
    web.get(url).cloned().unwrap_or(Fixture {
        title: "Not found".into(),
        ..Default::default()
    })
}

impl State {
    fn handle(&mut self, channel: u64, bytes: &[u8], host: &StandIn) -> Vec<ToHarness> {
        let (web, log) = (&*host.web, &*host.log);
        let Some(viewed) = self.channels.get(&channel).copied() else {
            return Vec::new();
        };
        let message = match ToHost::decode(bytes) {
            Received::Known(message) => message,
            Received::Unknown => return Vec::new(),
            Received::Unreadable(Some(id)) => {
                return vec![ToHarness::Result(Box::new(Answer::of(id, Status::Invalid)))];
            }
            Received::Unreadable(None) => return Vec::new(),
        };
        match (viewed, message) {
            (None, ToHost::Hello { scope, reading, .. }) => {
                self.channels.insert(channel, Some(scope));
                self.scopes.entry(scope).or_default().reading |= reading;
                let lacks = log.lock().unwrap().lacks.clone();
                vec![ToHarness::Hello {
                    features: ["sessions", "scopes", "display", "keep", "audience"]
                        .iter()
                        .filter(|f| !lacks.contains(f))
                        .map(|f| f.to_string())
                        .collect(),
                }]
            }
            (Some(scope), ToHost::Request(request)) => {
                let mut log = log.lock().unwrap();
                log.requests.push((scope, request.clone()));
                let asks = matches!(
                    request.operation,
                    Operation::Handoff(_) | Operation::SignIn(From::Owner)
                );
                if log.waits && asks {
                    self.waiting.push((channel, request.id));
                    host.asked.notify_one();
                    return Vec::new();
                }
                let answer = self
                    .scopes
                    .entry(scope)
                    .or_default()
                    .perform(request, web, &log);
                vec![ToHarness::Result(Box::new(answer))]
            }
            // A withdrawal ends a request that waits for the person as
            // `failed`.
            (Some(_), ToHost::Withdraw(id)) => {
                let Some(at) = self.waiting.iter().position(|w| *w == (channel, id)) else {
                    return Vec::new();
                };
                self.waiting.remove(at);
                log.lock().unwrap().withdrawn.push(id);
                host.withdrawn.notify_one();
                vec![ToHarness::Result(Box::new(Answer::of(id, Status::Failed)))]
            }
            (Some(scope), ToHost::EndScope) => {
                self.scopes.remove(&scope);
                log.lock().unwrap().ended.push(scope);
                Vec::new()
            }
            (Some(_), ToHost::Receipt(r)) => {
                log.lock().unwrap().receipts.push(r);
                Vec::new()
            }
            (Some(_), ToHost::Passage(p)) => {
                log.lock().unwrap().passages.push(p);
                Vec::new()
            }
            _ => Vec::new(),
        }
    }
}

impl Session {
    fn page(&self, web: &BTreeMap<String, Fixture>, log: &Log) -> Page {
        let site = site_of_url(&self.url);
        let locked = self.bound.is_some();
        let away = (locked && site != self.bound) != log.misplaces;
        let fixture = page_of(web, &self.url);
        let mut sites: Vec<Option<String>> = fixture.frames.iter().cloned().map(Some).collect();
        sites.push(site.clone());
        sites.sort();
        sites.dedup();
        Page {
            url: if away {
                String::new()
            } else {
                self.url.clone()
            },
            title: if away { String::new() } else { fixture.title },
            site,
            sites,
            away,
            tls: self.kind == Kind::LockedDown
                && !away
                && !fixture.insecure
                && self.url.starts_with("https://"),
        }
    }

    fn account(&self, log: &Log) -> Option<Account> {
        (self.kind == Kind::LockedDown && !log.unrecorded).then(|| log.account.clone())
    }
}

impl Scope {
    fn perform(&mut self, request: Request, web: &BTreeMap<String, Fixture>, log: &Log) -> Answer {
        let id = request.id;
        let refuse = |status| Answer::of(id, status);
        let Some(name) = request.session.clone() else {
            return match request.operation {
                Operation::SessionList => {
                    let mut answer = refuse(Status::Ok);
                    answer.labels = self.kept.clone();
                    answer.sessions = self
                        .sessions
                        .iter()
                        .map(|(name, s)| Listed {
                            name: name.clone(),
                            kind: s.kind,
                            site: s.bound.clone().or_else(|| site_of_url(&s.url)),
                            away: s.bound.is_some() && site_of_url(&s.url) != s.bound,
                            labels: if log.garbles {
                                vec![vec![9, 9]]
                            } else {
                                s.kept.clone()
                            },
                        })
                        .collect();
                    answer
                }
                Operation::SiteOf(hosts) => {
                    let mut answer = refuse(Status::Ok);
                    answer.sites = hosts.iter().map(|h| site_of(h)).collect();
                    answer
                }
                Operation::Keep(label) => {
                    self.kept.push(label);
                    refuse(Status::Ok)
                }
                _ => refuse(Status::Invalid),
            };
        };
        if let Operation::SessionOpen { kind, address } = &request.operation {
            if self.sessions.contains_key(&name) || (self.reading && *kind == Kind::ReadOnly) {
                return refuse(Status::Invalid);
            }
            let Some(url) = &address_of(address) else {
                return refuse(Status::Invalid);
            };
            let bound = match kind {
                Kind::LockedDown if url.starts_with("https://") => site_of_url(url),
                Kind::LockedDown => return refuse(Status::Invalid),
                Kind::ReadOnly => None,
            };
            if *kind == Kind::LockedDown && bound.is_none() {
                return refuse(Status::Invalid);
            }
            if request.audience && page_of(web, url).insecure && !log.ignores_audience {
                return refuse(Status::OffSite);
            }
            self.sessions.insert(
                name.clone(),
                Session {
                    kind: *kind,
                    bound: bound.clone(),
                    url: url.clone(),
                    kept: request.keep.into_iter().collect(),
                    entered: Vec::new(),
                },
            );
            let session = &self.sessions[&name];
            let mut answer = refuse(Status::Ok);
            answer.page = Some(session.page(web, log));
            answer.opened = Some((*kind, bound.or_else(|| site_of_url(url))));
            answer.account = session.account(log);
            answer.labels = session.kept.clone();
            return answer;
        }
        let Some(session) = self.sessions.get_mut(&name) else {
            return refuse(Status::SessionEnded);
        };
        session.kept.extend(request.keep);
        let locked = session.kind == Kind::LockedDown;
        let away = locked && session.page(web, log).away;
        let mut answer = refuse(Status::Ok);
        let fixture = page_of(web, &session.url);
        let element = |node: &[u8]| fixture.elements.iter().find(|e| e.node == node).cloned();
        // What goes only to a verified audience goes to a page that loaded
        // over verified TLS, or, for an `open`, the one it loads.
        let verified = match &request.operation {
            Operation::Open(address) => address_of(address)
                .is_some_and(|url| url.starts_with("https://") && !page_of(web, &url).insecure),
            _ => session.page(web, log).tls,
        };
        // A `keep` performs nothing on the page, and its result carries none.
        let keeps = matches!(request.operation, Operation::Keep(_));
        match request.operation {
            Operation::SessionClose => {
                self.sessions.remove(&name);
                let mut closed = refuse(Status::Ok);
                if log.garbles {
                    closed.labels = vec![vec![9, 9]];
                }
                return closed;
            }
            Operation::Keep(_) if log.refuses_keep => answer.status = Status::Failed,
            Operation::Keep(label) => session.kept.push(label),
            _ if request.audience && !verified && !log.ignores_audience => {
                answer.status = Status::OffSite
            }
            Operation::Get { get: Get::Url, .. } => {
                answer.url_ref = Some(format!("ref:{}", session.url).into_bytes());
                if !away {
                    answer.text = Some(session.url.clone());
                }
            }
            Operation::Wait(Wait::LoadState(_)) => {}
            Operation::Open(address) => {
                let Some(url) = address_of(&address) else {
                    return refuse(Status::Invalid);
                };
                if locked && site_of_url(&url) != session.bound {
                    answer.status = Status::OffSite;
                } else {
                    session.url = url;
                }
            }
            _ if away => answer.status = Status::OffSite,
            Operation::Back
            | Operation::Forward
            | Operation::Reload
            | Operation::Console
            | Operation::Errors
            | Operation::Click(Target::Point { .. })
                if locked =>
            {
                answer.status = Status::WrongKind
            }
            Operation::Evaluate(_) | Operation::Handoff(_) | Operation::SignIn(_)
                if (matches!(request.operation, Operation::Evaluate(_))) == locked =>
            {
                answer.status = Status::WrongKind
            }
            Operation::Snapshot { .. } => {
                let mut text = fixture.text.clone();
                for e in &fixture.elements {
                    text.push_str(&format!(
                        "\n[{}] {} {}",
                        String::from_utf8_lossy(&e.node),
                        e.element.role,
                        e.element.name
                    ));
                }
                answer.text = Some(text);
            }
            Operation::Get {
                get: Get::Title, ..
            } => answer.text = Some(fixture.title.clone()),
            Operation::Get { get: Get::Text, .. } => answer.text = Some(fixture.text.clone()),
            Operation::Screenshot => answer.png = Some(PNG.to_vec()),
            Operation::Describe(node) => match element(&node) {
                Some(e) => answer.element = Some(e.element),
                None => answer.status = Status::StaleRef,
            },
            Operation::Click(Target::Ref(node)) | Operation::Check(node) => match element(&node) {
                Some(Elem {
                    goes: Some(url), ..
                }) => session.url = url,
                Some(_) => {}
                None => answer.status = Status::StaleRef,
            },
            Operation::Press {
                node: Some(node), ..
            } if element(&node).is_none() => answer.status = Status::StaleRef,
            Operation::Fill { node, value }
            | Operation::Type { node, value }
            | Operation::Select { node, value } => match element(&node) {
                None => answer.status = Status::StaleRef,
                Some(e) => {
                    let password = e.element.input_type.as_deref() == Some("password");
                    let card_field = e.element.autocomplete.as_deref() == Some("cc-number");
                    match &value {
                        _ if password => answer.status = Status::OwnerOnlyField,
                        Value::Card(_) if !locked || !card_field => {
                            answer.status = Status::OwnerOnlyField
                        }
                        _ => session.entered.push((node, value)),
                    }
                }
            },
            Operation::SignIn(from) => {
                answer.copied = Some(2);
                if from == From::Owner {
                    answer.handoff = Some(if log.declines {
                        Handoff::Declined
                    } else {
                        Handoff::Done
                    });
                }
            }
            Operation::Handoff(_) => {
                answer.handoff = Some(if log.declines {
                    Handoff::Declined
                } else {
                    Handoff::Done
                });
            }
            Operation::Evaluate(script) => answer.text = Some(format!("{}", script.len())),
            _ => {}
        }
        if !keeps
            && matches!(
                answer.status,
                Status::Ok | Status::OffSite | Status::StaleRef | Status::OwnerOnlyField
            )
        {
            answer.page = Some(session.page(web, log));
        }
        answer.account = session.account(log);
        answer.labels = if log.garbles {
            vec![vec![9, 9]]
        } else {
            session.kept.clone()
        };
        answer
    }
}

/// A one-pixel grayscale PNG for screenshot requests.
pub const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x01\0\0\0\x01\x08\x04\0\0\0\xb5\x1c\x0c\x02\0\0\0\x0bIDATx\xdac\xfc\xff\x1f\0\x03\x03\x02\0\xef\xa2\xa7\x5b\0\0\0\0IEND\xaeB`\x82";
