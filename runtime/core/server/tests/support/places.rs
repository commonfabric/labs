//! Runs the same steps with a pattern in five places, as
//! `docs/development/runtime-layers.md` asks for a change to what a person can
//! read or do. A place says where the pattern is and where the page is that
//! uses it. Every place has to answer every step alike.

use std::{
    cell::Cell,
    collections::{BTreeMap, BTreeSet},
    fmt,
    sync::Arc,
    time::Duration,
};

use commonfabric_core_abi::describe::Described;
use commonfabric_core_abi::peer::ForwardedSession;
use commonfabric_core_client::{Condition, Save, SourceBundle};
use commonfabric_core_exec::space_instance::Role;
use commonfabric_core_identity::{Delegation, Kind, Scope};
use commonfabric_core_ir::{
    identity::Id,
    plan::{Number, UnavailableReason},
};
use commonfabric_core_protocol::{
    argument::Argument,
    describe::{ExportKind, Type},
    payload::{Edit, decode_projection},
    session::ClientKind,
};
use commonfabric_core_server::{
    directory::sharded_path,
    interconnect::SessionDelegation,
    peer_protocol::consumer::{Limits, RemoteExports},
    protocol::{Disposition, Outcome, ReasonClass, Refusal, ServerMessage},
};
use commonfabric_core_store::schema::Value;
use serde_json::Value as Json;
use tokio::time::{Instant, timeout};

use super::{
    cluster::{AUTHORITY, Cluster, Page, Peers, Session, browser},
    host::{DEPLOYMENT, Host, Installed, OWNER, grant, key, now},
    socket,
};

/// Bounds the wait for an answer. A value of a server that does not answer
/// disappears when its lease ends, after 15 seconds.
const ANSWER: Duration = Duration::from_secs(40);
/// How long a step waits for what is known not to happen yet: a rule that does
/// not run, or a value of another server that never comes.
const NOTHING: Duration = Duration::from_secs(5);
/// The verb of the generated pattern that changes only its own state, and the
/// field that counts its calls.
const NUDGE: &str = "nudge";
const NUDGES: &str = "nudges";

/// Who does a step.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Person {
    /// Created every space.
    Owner,
    Writer,
    Reader,
    /// Has a key of its own and acts for the writer.
    Agent,
}
pub use Person::*;

impl Person {
    /// The seed of the key that signs.
    fn signer(self) -> u8 {
        match self {
            Owner => OWNER,
            Writer => 2,
            Reader => 3,
            Agent => 4,
        }
    }
}

/// Where the pattern is, seen from the page that uses it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Place {
    /// A person uses the pattern itself.
    Alone,
    /// An instance beside it uses it.
    OneSpace,
    /// An instance in another space of the same server uses it.
    TwoSpaces,
    /// An instance on another node with the same deployment key uses it.
    TwoNodes,
    /// An instance on a server with its own key and authority uses it.
    TwoServers,
}
pub use Place::*;

const PLACES: [Place; 5] = [Alone, OneSpace, TwoSpaces, TwoNodes, TwoServers];

/// What a person gets back.
#[derive(Clone, Debug, PartialEq)]
pub enum Answer {
    /// The call committed.
    Done,
    Refused(ReasonClass),
    /// The page shows this. Each row of a list is an item.
    Shown(Json),
    /// The page shows no value, and says why.
    Missing(UnavailableReason),
}
pub use Answer::*;

/// What a person does.
#[derive(Clone, Debug, PartialEq)]
enum Act {
    /// Calls a verb with these fields.
    Call(Json),
    /// Saves a new version of the pattern that the page uses.
    Save(String),
    /// Reads an output.
    Read,
    /// Looks at the page of the instance, which shows the pattern's own page.
    Look,
    /// Calls a verb with these fields on the pattern's own page, so that a rule
    /// of the other instance runs, which reads `output`.
    Wake {
        event: Json,
        output: &'static str,
        /// Whether the reader has the page of the other instance open.
        open: bool,
    },
}

/// One thing that a person does, and the answer that every place owes them.
#[derive(Clone)]
pub struct Step {
    person: Person,
    export: &'static str,
    act: Act,
    answer: Answer,
    /// The places that do not answer so yet, with the change that repairs it.
    gaps: Vec<(Place, Answer, &'static str)>,
    /// While the other server does not answer: what the page shall show, what it
    /// does instead, and the change that repairs it.
    away: Option<(Answer, Answer, &'static str)>,
}

/// `person` calls the verb `verb`, and the call commits.
pub fn call(person: Person, verb: &'static str, event: Json) -> Step {
    Step {
        person,
        export: verb,
        act: Act::Call(event),
        answer: Done,
        gaps: vec![],
        away: None,
    }
}

/// The owner saves another version of the pattern after creating the page.
pub fn save(source: String) -> Step {
    Step {
        act: Act::Save(source),
        ..call(Owner, "save", Json::Null)
    }
}

/// `person` reads the output `output`, and the page shows `value`.
pub fn read(person: Person, output: &'static str, value: Json) -> Step {
    Step {
        act: Act::Read,
        answer: Shown(value),
        ..call(person, output, Json::Null)
    }
}

/// `person` opens the page, and it shows `text`.
pub fn look(person: Person, text: &str) -> Step {
    Step {
        act: Act::Look,
        answer: Shown(text.into()),
        ..call(person, "[UI]", Json::Null)
    }
}

/// `person` calls the verb `verb` on the pattern's own page, and `output` becomes
/// `value`. A rule of the instance that uses the pattern then stores the value,
/// although nobody has the page of that instance open. The answer is
/// `Shown(null)` if the rule runs only at an event in its own instance, or not
/// at all, and `Refused` if its handler was refused at such an event. [`Alone`]
/// has no such instance, so there the step reads the output.
pub fn wakes(
    person: Person,
    verb: &'static str,
    event: Json,
    output: &'static str,
    value: Json,
) -> Step {
    Step {
        act: Act::Wake {
            event,
            output,
            open: false,
        },
        answer: Shown(value),
        ..call(person, verb, Json::Null)
    }
}

impl Step {
    /// The reader has the page with the rule open.
    pub fn while_open(mut self) -> Self {
        let Act::Wake { open, .. } = &mut self.act else {
            panic!("{self} wakes no rule")
        };
        *open = true;
        self
    }

    /// Every place refuses the call.
    pub fn refused(self, reason: ReasonClass) -> Self {
        Self {
            answer: Refused(reason),
            ..self
        }
    }

    /// Every place shows no value.
    pub fn missing(self, reason: UnavailableReason) -> Self {
        assert_eq!(self.act, Act::Read, "{self}");
        Self {
            answer: Missing(reason),
            ..self
        }
    }

    /// `place` gives `answer` until `plan` lands: a change of
    /// `docs/plans/runtime-layers`, or a pull request. The test fails once the
    /// place answers as the others do.
    pub fn except(mut self, place: Place, answer: Answer, plan: &'static str) -> Self {
        assert_ne!(answer, self.answer, "This is no exception");
        // A value that is on its way passes through these.
        let passing = [UnavailableReason::Syncing, UnavailableReason::Pending];
        assert!(!passing.map(Missing).contains(&answer), "{answer:?}");
        self.gaps.push((place, answer, plan));
        self
    }

    /// Every place gives `answer` until `plan` lands.
    pub fn until(self, answer: Answer, plan: &'static str) -> Self {
        PLACES
            .into_iter()
            .fold(self, |step, place| step.except(place, answer.clone(), plan))
    }

    /// While the server that holds the pattern does not answer, the page of
    /// another server shows no value for this reason. Until `plan` lands it
    /// gives `answer`. Afterwards it shows the value again.
    pub fn while_away(self, reason: UnavailableReason, answer: Answer, plan: &'static str) -> Self {
        Self {
            away: Some((Missing(reason), answer, plan)),
            ..self
        }
    }
}

impl fmt::Display for Step {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self { person, export, .. } = self;
        match &self.act {
            Act::Save(_) => write!(f, "the owner saves a new version"),
            Act::Call(event) => write!(f, "{person:?} calls {export} with {event}"),
            Act::Read => write!(f, "{person:?} reads {export}"),
            Act::Look => write!(f, "{person:?} looks at the page"),
            Act::Wake { event, open, .. } => {
                let watched = if *open { "with" } else { "without" };
                write!(
                    f,
                    "{person:?} calls {export} with {event}, {watched} the rule's page open"
                )
            }
        }
    }
}

/// Runs `steps` with an instance of `pattern` in every place, one after the
/// other. `outputs` names the outputs that the steps read, with their types.
/// Panics with every answer that differs from the one of its step.
pub async fn places(pattern: &str, outputs: &[(&str, &str)], steps: &[Step]) {
    let mut wrong = vec![];
    let watched = steps.iter().filter_map(|step| match step.act {
        Act::Wake { output, .. } => Some(output),
        _ => None,
    });
    let watched = watched.collect();
    for place in PLACES {
        let mut stage = Stage::new(place, pattern, outputs, &watched).await;
        for (n, step) in steps.iter().enumerate() {
            if let Err(error) = stage.run(step).await {
                wrong.push(format!("{place:?}, step {}: {step}: {error}", n + 1));
            }
        }
        // The owner's page has asked for its values before.
        let reads = |step: &Step| {
            let far = step.gaps.iter().any(|(place, ..)| *place == TwoNodes);
            step.act == Act::Read && step.person != Owner && !far
        };
        if place == TwoNodes && steps.iter().any(reads) && !stage.late.get() {
            let late = "No page ended while its value was on its way from the other \
                server. If pages wait for it now, remove `Stage::late`. If an earlier step \
                had loaded every value, read one first.";
            wrong.push(late.into());
        }
        if stage.far.is_some()
            && steps.iter().any(|step| step.act == Act::Read)
            && !stage
                .cluster
                .opened()
                .iter()
                .any(|open| open.space == stage.pattern.space())
        {
            wrong.push(format!("{place:?}: no peer asked for the pattern's space"));
        }
        stage.stop().await;
    }
    assert!(wrong.is_empty(), "\n{}\n", wrong.join("\n"));
}

/// A pattern in one place, and the servers that hold it and its page.
struct Stage {
    place: Place,
    cluster: Arc<Cluster>,
    /// Holds the page.
    near: Host,
    /// Holds the pattern in [`TwoNodes`] and [`TwoServers`].
    far: Option<Host>,
    pattern: Installed,
    /// The instance that a person uses.
    page: Installed,
    /// How many events were sent.
    events: u8,
    /// How many of them called [`NUDGE`].
    nudges: u32,
    /// Whether a page ended as not found although the value was only on its way
    /// from the other server. The next page of that person showed it.
    late: Cell<bool>,
}

async fn page_host(dir: tempfile::TempDir, place: Place) -> (Arc<Cluster>, Host) {
    let cluster = Arc::new(Cluster::default());
    let peers = Arc::new(Peers(cluster.clone()));
    let view = Arc::new(RemoteExports::new(peers, Limits::default()));
    let (authority, deployment) = match place {
        TwoServers => ("other.test", 98),
        _ => (AUTHORITY, DEPLOYMENT),
    };
    let near = Host::on_deployment(dir, Some(authority), Some(view), deployment).await;
    cluster.join("near", &near);
    (cluster, near)
}

fn connect(cluster: &Cluster, near: &Host, far: &Host, pattern: &Installed) {
    cluster.join("far", far);
    cluster.serve(pattern.space(), "far", 1);
    // A gate never opens a space that lives elsewhere.
    near.gate
        .seen
        .lock()
        .unwrap()
        .insert(pattern.name().to_owned());
}

impl Stage {
    async fn new(
        place: Place,
        source: &str,
        outputs: &[(&str, &str)],
        watched: &BTreeSet<&str>,
    ) -> Self {
        let far = match place {
            TwoNodes | TwoServers => Some(Host::start_with(Some(AUTHORITY), None).await),
            Alone | OneSpace | TwoSpaces => None,
        };
        let (cluster, near) = page_host(tempfile::tempdir().unwrap(), place).await;
        let holder = far.as_ref().unwrap_or(&near);
        let mut owner = holder.client(OWNER).await;
        let pattern = holder.install(&mut owner, 100, source).await;
        admit(&mut owner, &pattern, 110).await;
        drop(owner);
        if let Some(host) = &far {
            connect(&cluster, &near, host, &pattern);
        }
        let mut stage = Self {
            place,
            cluster,
            page: pattern.clone(),
            pattern,
            near,
            far,
            events: 0,
            nudges: 0,
            late: Cell::new(false),
        };
        if place != Alone {
            let answer = stage.show(outputs, watched).await;
            if place == TwoServers {
                // Until 9.6 a session cannot name a pattern described by a
                // different deployment. Bind on two nodes first, then reopen
                // the page on its own server with an empty image cache.
                assert_eq!(
                    answer,
                    Refused(ReasonClass::NotFound),
                    "Remove the workaround for 9.6 once the binding succeeds"
                );
                stage = stage.move_page(TwoNodes).await;
                let pattern = stage.session(Owner, false, &ClientKind::Row).await;
                assert_eq!(stage.bind().await, Done);
                drop(pattern);
                stage = stage.move_page(TwoServers).await;
            } else {
                assert_eq!(answer, Done);
            }
        }
        stage
    }

    async fn move_page(mut self, place: Place) -> Self {
        let dir = self.near.stop().await;
        (self.cluster, self.near) = page_host(dir, place).await;
        self.near.gate.open(self.page.name(), 1);
        connect(
            &self.cluster,
            &self.near,
            self.far.as_ref().unwrap(),
            &self.pattern,
        );
        self.place = place;
        self
    }

    /// Installs an instance that shows the pattern and calls its verbs.
    async fn show(&mut self, outputs: &[(&str, &str)], watched: &BTreeSet<&str>) -> Answer {
        // An event can name only an instance that the server has described to
        // the session. The streams of a session share this, as those of a
        // browser tab do, so this one stays open until the call.
        let pattern = self.session(Owner, false, &ClientKind::Row).await;
        let source = outer(&pattern.shape, outputs, watched);
        let mut owner = self.near.client(OWNER).await;
        self.page = if self.place == OneSpace {
            let near = &self.near;
            near.instance(&mut owner, &self.pattern.base, 120, &source)
                .await
        } else {
            let page = self.near.install(&mut owner, 120, &source).await;
            admit(&mut owner, &page, 130).await;
            page
        };
        let answer = self.bind().await;
        drop(pattern);
        answer
    }

    async fn bind(&mut self) -> Answer {
        self.events += 1;
        let instance = match self.place {
            OneSpace => Argument::Handle(self.pattern.row()),
            _ => Argument::ExternalInstance {
                space: self.pattern.space(),
                instance: self.pattern.row(),
            },
        };
        let mut session = self.session(Owner, true, &ClientKind::Row).await;
        session
            .call("useInner", vec![("inner", instance)], self.events)
            .await;
        answer(&session.outcome().await)
    }

    /// Where the page is, or the pattern itself.
    fn at(&self, page: bool) -> (&Host, &Installed) {
        match (&self.far, page) {
            (Some(far), false) => (far, &self.pattern),
            (None, false) => (&self.near, &self.pattern),
            (_, true) => (&self.near, &self.page),
        }
    }

    /// A session of `person` at the page, or at the pattern itself.
    async fn session(&self, person: Person, at_page: bool, kind: &ClientKind) -> Session {
        let evidence = self.evidence(person, at_page);
        let (host, installed) = self.at(at_page);
        host.session(&evidence, person.signer(), kind, installed)
            .await
    }

    /// What proves that a session is of `person`. New for each step, as an
    /// agent's delegation is short.
    fn evidence(&self, person: Person, at_page: bool) -> ForwardedSession {
        let signer = person.signer();
        let (host, _) = self.at(at_page);
        let mut evidence = host.evidence(signer);
        if person == Agent {
            let start = now() / 1000 * 1000;
            let link = Delegation::issue(
                &key(Writer.signer()),
                key(signer).did().clone(),
                Some(key(host.deployment).did().clone()),
                Kind::ActsFor,
                Scope::ALL,
                start,
                Some(start + 120_000),
            );
            let delegation = SessionDelegation {
                chain: vec![link.unwrap().encode().unwrap()],
                ..Default::default()
            };
            evidence.delegation = Some(delegation.encode().unwrap());
        }
        evidence
    }

    async fn run(&mut self, step: &Step) -> Result<(), String> {
        let mut wrong = vec![];
        if let (Some((away, instead, plan)), TwoNodes | TwoServers) = (&step.away, self.place) {
            self.cluster.hold(true);
            // No value comes, so the end of a page is final.
            let seen = self.reads(step, instead, Some(away), Duration::ZERO).await;
            self.cluster.hold(false);
            let error = match seen {
                Ok(answer) if answer == *instead => None,
                Ok(_) => Some(format!("works now. Remove the exception for change {plan}")),
                Err(error) => Some(error),
            };
            wrong.extend(error.map(|error| format!("while the other server is away: {error}")));
        }
        wrong.extend(self.answers(step).await.err());
        if wrong.is_empty() {
            return Ok(());
        }
        Err(wrong.join("; then: "))
    }

    async fn answers(&mut self, step: &Step) -> Result<(), String> {
        let gap = step.gaps.iter().find(|(place, ..)| *place == self.place);
        let instead = gap.map(|(_, answer, _)| answer);
        let expected = instead.unwrap_or(&step.answer);
        let answer = match &step.act {
            Act::Save(source) => self.save(source).await,
            Act::Call(event) => self.calls(step, event, true).await,
            Act::Read | Act::Look => {
                let better = instead.map(|_| &step.answer);
                let patience = match self.place {
                    TwoNodes | TwoServers => NOTHING,
                    _ => Duration::ZERO,
                };
                self.reads(step, expected, better, patience).await?
            }
            Act::Wake {
                event,
                output,
                open,
            } => {
                let limit = if gap.is_some() { NOTHING } else { ANSWER };
                self.wake(step, event, output, *open, limit).await?
            }
        };
        match gap {
            Some((_, _, plan)) if answer == step.answer => {
                return Err(format!("works now. Remove the exception for change {plan}"));
            }
            _ if answer != *expected => {
                return Err(format!("expected {expected:?}, got {answer:?}"));
            }
            _ => {}
        }
        // The next steps find what this one leaves in the other places.
        if gap.is_some()
            && let Act::Call(event) = &step.act
        {
            let direct = self.calls(step, event, false).await;
            if direct != step.answer {
                return Err(format!("the pattern itself answers {direct:?}"));
            }
        }
        Ok(())
    }

    /// Makes the change of `step`, and waits for the rule until `limit`. If it
    /// did not run, an event in its own instance has to run a rule. Otherwise the
    /// step would show nothing about the change.
    async fn wake(
        &mut self,
        step: &Step,
        event: &Json,
        output: &'static str,
        open: bool,
        limit: Duration,
    ) -> Result<Answer, String> {
        let Shown(value) = &step.answer else {
            unreachable!()
        };
        let mut watching = None;
        if open && self.place != Alone {
            let mut session = self.session(Reader, true, &ClientKind::Row).await;
            session.follow(&format!("noticed_{output}")).await;
            session.next().await;
            watching = Some(session);
        }
        let direct = self.calls(step, event, false).await;
        if direct != Done {
            return Err(format!("the pattern itself answers {direct:?}"));
        }
        if self.place == Alone {
            let read = read(step.person, output, value.clone());
            let limit = Duration::ZERO;
            return self.reads(&read, &step.answer, None, limit).await;
        }
        let text = notice(output, value);
        let ran = self.has_stored(&text, limit).await;
        drop(watching);
        if ran {
            return Ok(Shown(value.clone()));
        }
        let mut session = self.session(Owner, true, &ClientKind::Row).await;
        let start = Instant::now();
        while start.elapsed() < ANSWER {
            self.events += 1;
            self.nudges += 1;
            session.call(NUDGE, vec![], self.events).await;
            assert_eq!(answer(&session.outcome().await), Done, "{NUDGE}");
            // A rule that reads another space does not run at this event either,
            // but the rule about the page's own value does.
            let control = match self.place {
                OneSpace => text.clone(),
                _ => notice(NUDGES, self.nudges),
            };
            if self.has_stored(&control, Duration::from_secs(1)).await {
                return Ok(match self.rule_error(output).await.as_deref() {
                    None => Shown(Json::Null),
                    Some("policy") => Refused(ReasonClass::Policy),
                    Some(other) => return Err(format!("the rule failed with {other}")),
                });
            }
        }
        Err("no rule runs at an event in its own instance either".into())
    }

    /// The `error` of the rule that watches `output`, as its owner reads it.
    async fn rule_error(&self, output: &str) -> Option<String> {
        let mut session = self.session(Owner, true, &ClientKind::Row).await;
        session.follow(&format!("{output}_error")).await;
        let mut rows = Rows::default();
        let error = async {
            loop {
                match session.next().await {
                    ServerMessage::First(first) => {
                        rows = Rows::default();
                        rows.apply(&first.rows, false);
                    }
                    ServerMessage::Frame(frame) => {
                        for delta in &frame.deltas {
                            rows.apply(&delta.delta, true);
                        }
                    }
                    _ => continue,
                }
                if let Some(Json::String(error)) = rows.value() {
                    return error.clone();
                }
            }
        };
        timeout(NOTHING, error).await.ok()
    }

    /// Whether the space of the page stores `text` before `limit` is over.
    async fn has_stored(&self, text: &str, limit: Duration) -> bool {
        let stored = async {
            while !self.stores(text) {
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        };
        timeout(limit, stored).await.is_ok()
    }

    /// Whether the space of the page has stored `text`. A person who opened the
    /// page to see it would run the rules of the space.
    fn stores(&self, text: &str) -> bool {
        let data = self.near.dir.path().join("directory/data");
        let data = sharded_path(&data, self.page.space());
        ["space.sqlite", "space.sqlite-wal"].iter().any(|file| {
            let bytes = std::fs::read(data.join(file)).unwrap_or_default();
            bytes
                .windows(text.len())
                .any(|part| part == text.as_bytes())
        })
    }

    /// Saves against the lock of the pattern itself, wherever its page runs.
    async fn save(&mut self, source: &str) -> Answer {
        self.events += 1;
        let (host, pattern) = self.at(false);
        let mut owner = host.client(OWNER).await;
        let description = owner.describe(&pattern.instance).await.unwrap();
        let hash = description["plan_hash"].as_str().unwrap();
        let hash = hex::decode(hash).unwrap().try_into().unwrap();
        let current = owner.source(&pattern.base, hash).await.unwrap();
        let lock = current["lock"].as_str().unwrap().as_bytes().to_vec();
        let text = source.replace("OWNER", key(OWNER).did().as_ref());
        let save = Save {
            bundle: SourceBundle {
                entry: "main.tsx".into(),
                modules: [("main.tsx".into(), text)].into(),
                lock: Some(lock),
            },
            condition: Condition::Revision(1),
            check: false,
            update_lock: true,
            edits: vec![],
            event_id: [self.events; 32],
        };
        let saved = owner.send_save(&pattern.base, save).await.unwrap();
        assert_eq!(saved["status"], "committed", "{saved}");
        Done
    }

    /// Sends the call of `step` to the page, or to the pattern itself.
    async fn calls(&mut self, step: &Step, event: &Json, at_page: bool) -> Answer {
        self.events += 1;
        let kind = &ClientKind::Row;
        let mut session = self.session(step.person, at_page, kind).await;
        let verb = session.export(step.export);
        let fields = match &verb.event {
            Some(ty @ Type::Record(_)) => argument(ty, event, self.at(at_page).1.row()),
            _ => Argument::Record(BTreeMap::new()),
        };
        let Argument::Record(fields) = fields else {
            unreachable!()
        };
        let handler = verb.id;
        session.send_event(handler, &fields, self.events).await;
        answer(&session.outcome().await)
    }

    /// Opens the part on its space's stream with the page's session evidence.
    /// Across deployments only the page server can forward the request.
    async fn part(
        &self,
        person: Person,
        evidence: &ForwardedSession,
        first: &commonfabric_core_server::protocol::FirstMessage,
    ) -> Result<Session, Answer> {
        use commonfabric_core_exec::client::views::Opening;
        use commonfabric_core_server::protocol::{Choice, ClientMessage, ReadOptions};
        use futures_util::SinkExt;
        let parts = [&first.rows, &first.dictionaries.identifiers]
            .into_iter()
            .flat_map(|bytes| socket::part_addresses(bytes))
            .collect::<Vec<_>>();
        assert_eq!(
            parts,
            [(Opening::Public, self.pattern.space(), self.pattern.row())]
        );
        let (_, space, instance) = parts[0];
        let ClientMessage::Subscribe(mut request) =
            socket::subscribe(space.to_vec(), instance.to_vec(), false, 0)
        else {
            unreachable!()
        };
        request.sub_id = 2;
        let bytes = request
            .encode_read(&ReadOptions {
                page: Some(Choice::Public),
                ..Default::default()
            })
            .unwrap();
        if self.place == TwoServers {
            let url = format!("ws://localhost:{}/ws", self.near.addr.port());
            let (mut tab, _) = socket::open_engine(url, person.signer()).await;
            tab.send(tokio_tungstenite::tungstenite::Message::Binary(
                bytes.into(),
            ))
            .await
            .unwrap();
            let reply = socket::receive(&mut tab).await;
            assert!(
                matches!(reply, ServerMessage::Refusal(ref r) if r.reason == Refusal::NotSupported),
                "{reply:?}"
            );
            return Err(Refused(ReasonClass::Unavailable));
        }
        let (host, installed) = self.at(false);
        let mut part = host
            .session(evidence, person.signer(), &browser(), installed)
            .await;
        part.send(bytes).await;
        Ok(part)
    }

    /// Reads the output of `step` until the page shows `expected` or `better`. A
    /// page that ends as not found is opened again for as long as `patience`,
    /// because its value can be on its way.
    async fn reads(
        &self,
        step: &Step,
        expected: &Answer,
        better: Option<&Answer>,
        patience: Duration,
    ) -> Result<Answer, String> {
        let kind = match step.act {
            Act::Look => browser(),
            _ => ClientKind::Row,
        };
        // A page that is opened again has the authority that it had before.
        let evidence = self.evidence(step.person, true);
        let (host, installed) = self.at(true);
        let open = || host.session(&evidence, step.person.signer(), &kind, installed);
        let mut session = open().await;
        session.follow(step.export).await;
        let mut rows = Rows::default();
        let mut page = Page::default();
        let start = Instant::now();
        let mut seen: Vec<(Duration, Answer)> = vec![];
        let mut sees = |answer: Answer| {
            if seen.last().is_none_or(|(_, last)| *last != answer) {
                seen.push((start.elapsed(), answer));
            }
        };
        let mut ended = false;
        let found = timeout(ANSWER, async {
            loop {
                let mut message = session.next().await;
                if let ServerMessage::Refusal(refusal) = &message {
                    let refused = Refused(match refusal.reason {
                        Refusal::Refused => ReasonClass::Policy,
                        Refusal::NotFound | Refusal::NoView => ReasonClass::NotFound,
                        Refusal::Busy { .. } | Refusal::NotSupported | Refusal::Unavailable => {
                            ReasonClass::Unavailable
                        }
                        Refusal::Limit { .. } => ReasonClass::Budget,
                    });
                    let again = refused == Refused(ReasonClass::NotFound) && self.far.is_some();
                    if refused == *expected && !(again && start.elapsed() < patience) {
                        return refused;
                    }
                    if again {
                        ended = true;
                        tokio::time::sleep(Duration::from_millis(200)).await;
                        session = open().await;
                        session.follow(step.export).await;
                    }
                    sees(refused);
                    continue;
                }
                let answer = if step.act == Act::Look {
                    page.receive(&mut message);
                    if self.place != Alone
                        && let ServerMessage::First(first) = &message
                        && first.sub_id == 1
                    {
                        // Each routed stream starts with its own label dictionary.
                        page = Page::default();
                        session = match self.part(step.person, &evidence, first).await {
                            Ok(part) => part,
                            Err(answer) => return answer,
                        };
                        continue;
                    }
                    // The page can still show the answer of an exception beside the
                    // one that every place owes.
                    let shown = [better, Some(expected)].into_iter().flatten();
                    let mut shown = shown.filter(|answer| match answer {
                        Shown(Json::String(text)) => page.shows(text),
                        _ => false,
                    });
                    let Some(answer) = shown.next() else {
                        sees(Shown(page.words().into()));
                        continue;
                    };
                    answer.clone()
                } else {
                    match &message {
                        ServerMessage::First(first) => {
                            rows = Rows::default();
                            rows.apply(&first.rows, false);
                        }
                        ServerMessage::Frame(frame) if !frame.deltas.is_empty() => {
                            for delta in &frame.deltas {
                                rows.apply(&delta.delta, true);
                            }
                        }
                        _ => continue,
                    }
                    // Nobody may see a withheld value, not even before the reason
                    // or beside it.
                    if matches!(step.answer, Missing(_) | Refused(_))
                        && let Some(value) = rows.value()
                    {
                        return Shown(value.clone());
                    }
                    rows.answer(expected)
                };
                if answer == *expected || Some(&answer) == better {
                    return answer;
                }
                sees(answer);
            }
        });
        let found = found.await;
        if ended && matches!(found, Ok(Shown(_) | Missing(_))) {
            self.late.set(true);
        }
        found.map_err(|_| format!("expected {expected:?}, saw {seen:?}"))
    }

    async fn stop(self) {
        self.near.stop().await;
        if let Some(far) = self.far {
            far.stop().await;
        }
    }
}

/// Gives the writer and the reader their roles in the space of `installed`.
async fn admit(owner: &mut commonfabric_core_client::Client, installed: &Installed, n: u8) {
    grant(owner, installed, Writer.signer(), Role::Writer, n).await;
    grant(owner, installed, Reader.signer(), Role::Reader, n + 1).await;
}

fn answer(outcome: &Outcome) -> Answer {
    let reason = match outcome {
        Outcome::Committed { .. } => return Done,
        Outcome::Refused { reason } | Outcome::Rejected { reason } => reason,
        Outcome::Receipt(receipt) => match &receipt.disposition {
            Disposition::Committed { .. } => return Done,
            Disposition::Refused { reason } => reason,
            other => panic!("{other:?}"),
        },
        other => panic!("{other:?}"),
    };
    Refused(reason.class())
}

/// The rows of one output, as a page keeps them.
#[derive(Default)]
struct Rows {
    order: Vec<Id>,
    fields: BTreeMap<Id, BTreeMap<u32, Answer>>,
}

impl Rows {
    fn apply(&mut self, bytes: &[u8], delta: bool) {
        for edit in decode_projection(bytes, delta).unwrap().values().flatten() {
            match edit {
                Edit::Remove(id) => {
                    self.order.retain(|other| other != id);
                    self.fields.remove(id);
                }
                Edit::Place { id, at } => {
                    self.order.retain(|other| other != id);
                    let at = self.order.len().min(*at as usize);
                    self.order.insert(at, *id);
                }
                Edit::Update { id, fields, .. } => {
                    let shown = fields.iter().map(|(name, field)| {
                        let answer = match field {
                            Some(field) => match field.reason {
                                Some(reason) => Missing(reason),
                                None => Shown(field.value.as_ref().map_or(Json::Null, json)),
                            },
                            None => Shown(Json::Null),
                        };
                        (*name, answer)
                    });
                    self.fields.entry(*id).or_default().extend(shown);
                }
                Edit::Existence(_) => {}
                Edit::Reason(reason) => assert_eq!(*reason, None, "a list failed"),
            }
        }
    }

    /// The first value that the page shows.
    fn value(&self) -> Option<&Json> {
        let mut fields = self.fields.values().flat_map(BTreeMap::values);
        fields.find_map(|answer| match answer {
            Shown(value) if !value.is_null() => Some(value),
            _ => None,
        })
    }

    /// What the page shows, as a list where `expected` is one.
    fn answer(&self, expected: &Answer) -> Answer {
        let mut values = vec![];
        for id in &self.order {
            for answer in self.fields.get(id).into_iter().flat_map(BTreeMap::values) {
                match answer {
                    Shown(value) => values.push(value.clone()),
                    other => return other.clone(),
                }
            }
        }
        match (expected, values.as_slice()) {
            (Shown(Json::Array(_)), [Json::Array(items)]) => Shown(items.clone().into()),
            (Shown(Json::Array(_)), _) => Shown(values.into()),
            (_, [value]) => Shown(value.clone()),
            (_, []) => Shown("a page without rows".into()),
            _ => Shown(values.into()),
        }
    }
}

/// A stored value as JSON. A record becomes the list of its fields.
fn json(value: &Value) -> Json {
    match value {
        Value::Unit => Json::Null,
        Value::Bool(value) => (*value).into(),
        Value::Number(bits) => {
            let number = f64::from_bits(*bits);
            if number.fract() == 0.0 {
                (number as i64).into()
            } else {
                number.into()
            }
        }
        Value::Text(bytes) => String::from_utf8(bytes.clone()).unwrap().into(),
        Value::Array(items) => {
            let items = items.iter();
            items
                .map(|item| item.as_ref().map_or(Json::Null, json))
                .collect()
        }
        Value::Record(fields) => fields.values().map(json).collect(),
        other => format!("{other:?}").into(),
    }
}

/// In an instance slot, `"page"` names the page that sends the call.
fn argument(ty: &Type, value: &Json, page: [u8; 32]) -> Argument {
    match (ty, value) {
        (Type::Instance(_), Json::String(name)) if name == "page" => Argument::Handle(page),
        (Type::Optional(inner), _) => Argument::Some(Box::new(argument(inner, value, page))),
        (Type::Array(item), Json::Array(items)) => Argument::Array(
            items
                .iter()
                .map(|value| argument(item, value, page))
                .collect(),
        ),
        (Type::Record(fields), Json::Object(values)) => {
            let unknown = |name: &&String| !fields.iter().any(|field| field.name == **name);
            assert_eq!(values.keys().find(unknown), None, "{fields:?}");
            let given = fields.iter().filter_map(|field| {
                let value = values.get(&field.name)?;
                Some((field.id, argument(&field.ty, value, page)))
            });
            Argument::Record(given.collect())
        }
        (_, Json::Null) => Argument::Null,
        (_, Json::Bool(value)) => Argument::Bool(*value),
        (_, Json::Number(value)) => Argument::Number(Number::new(value.as_f64().unwrap())),
        (_, Json::String(value)) => Argument::Text(value.as_str().into()),
        other => panic!("Give {other:?} a case here"),
    }
}

/// What the rule stores when `output` has become `value`. Only the handler of
/// the rule makes this text.
fn notice(output: &str, value: impl fmt::Display) -> String {
    format!("[{output} is now {value}]")
}

/// The source of a pattern that shows the instance that `shape` describes, with
/// the `outputs` that the test reads, and calls its verbs. A rule notices each
/// change of the outputs in `watched`, and one the calls of [`NUDGE`].
fn outer(shape: &Described, outputs: &[(&str, &str)], watched: &BTreeSet<&str>) -> String {
    let mut inner = vec![];
    let mut fields = vec!["inner?: Inner".to_owned()];
    let mut rules = String::new();
    let mut handlers = String::new();
    let mut exports = vec!["useInner: useInner(s)".to_owned()];
    if !watched.is_empty() {
        fields.push(format!("{NUDGES}?: number"));
        handlers += &format!(
            "const {NUDGE} = handler<void, State>((_, s) => {{
  s.{NUDGES} = (s.{NUDGES} ?? 0) + 1;
}});
"
        );
        exports.push(format!("{NUDGE}: {NUDGE}(s)"));
    }
    let mut watch = |name: &str, source: String| {
        fields.push(format!("noticed_{name}?: string"));
        let text = notice(name, "${value}");
        handlers += &format!(
            "const notice_{name} = handler<{{ value: number }}, State>(({{ value }}, s) => {{
  s.noticed_{name} = `{text}`;
}});
"
        );
        rules += &format!(
            "  const notice_{name}_ = notice_{name}(s);
  const {name} = {source};
  const {name}_rule = once(
    notice_{name}_,
    {name} === undefined ? undefined : {{ value: {name} }},
    {name} ?? 0,
  );
"
        );
        exports.push(format!("notice_{name}: notice_{name}_"));
        exports.push(format!("{name}_error: {name}_rule.error"));
        exports.push(format!("noticed_{name}: s.noticed_{name}"));
    };
    if !watched.is_empty() {
        watch(NUDGES, format!("s.{NUDGES}"));
    }
    for name in watched {
        watch(name, format!("s.inner?.{name}"));
    }
    for (name, ty) in outputs {
        inner.push(format!("{name}: {ty}"));
        exports.push(format!("{name}: s.inner?.{name}"));
        if watched.contains(name) {
            assert_eq!(*ty, "number", "a step can wait for a number only");
        }
    }
    for verb in shape.exports.iter().filter(|e| e.kind == ExportKind::Verb) {
        let name = &verb.name;
        let (event, argument) = match &verb.event {
            Some(Type::Record(fields)) if !fields.is_empty() => {
                let event = Type::Record(fields.clone());
                let fields = fields.iter().map(|f| format!("{0}: event.{0}", f.name));
                let fields = fields.collect::<Vec<_>>().join(", ");
                (written(&event), format!("{{ {fields} }}"))
            }
            _ => ("void".into(), String::new()),
        };
        inner.push(format!("{name}: Verb<{event}>"));
        handlers += &format!(
            "const call_{name} = handler<{event}, State>((event, {{ inner }}) => {{
  if (inner === undefined) throw new Error(\"No instance\");
  inner.{name}({argument});
}});
"
        );
        exports.push(format!("{name}: call_{name}(s)"));
    }
    if shape.exports.iter().any(|export| export.name == "[UI]") {
        exports.push("[UI]: <main>{s.inner}</main>".to_owned());
    }
    format!(
        r#"import {{ handler, type InstanceRef, once, pattern, type PatternState, UI, type Verb }}
  from "@commonfabric/pattern-language";
type Inner = InstanceRef<{{ {} }}>;
type State = {{ {} }};
const useInner = handler<{{ inner: Inner }}, State>(({{ inner }}, s) => {{
  s.inner = inner;
}});
{handlers}export const Outer = pattern((s: PatternState<State>) => {{
{rules}  return {{
  {},
  }};
}});
"#,
        inner.join("; "),
        fields.join("; "),
        exports.join(",\n  "),
    )
}

/// `ty` as an author writes it.
fn written(ty: &Type) -> String {
    match ty {
        Type::Scalar(name) => match name.as_str() {
            "text" => "string".into(),
            "bool" => "boolean".into(),
            _ => name.clone(),
        },
        Type::Record(fields) => {
            let fields = fields.iter().map(|field| {
                let mark = if field.optional { "?" } else { "" };
                format!("{}{mark}: {}", field.name, written(&field.ty))
            });
            format!("{{ {} }}", fields.collect::<Vec<_>>().join("; "))
        }
        Type::Instance(_) => "InstanceRef<{}>".into(),
        Type::Array(item) => format!("({})[]", written(item)),
        Type::Optional(inner) => format!("({} | undefined)", written(inner)),
        other => panic!("Give {other:?} a case here"),
    }
}
