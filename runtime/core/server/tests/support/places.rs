//! Runs the same steps with a pattern in four places, as
//! `docs/development/runtime-layers.md` asks for a change to what a person can
//! read or do. A place says where the pattern is and where the page is that
//! uses it. Every place has to answer every step alike.

use std::{collections::BTreeMap, fmt, sync::Arc, time::Duration};

use commonfabric_core_abi::describe::Described;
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
    interconnect::SessionDelegation,
    peer_protocol::consumer::{Limits, RemoteExports},
    protocol::{Disposition, Outcome, ReasonClass, ServerMessage},
};
use commonfabric_core_store::schema::Value;
use serde_json::Value as Json;
use tokio::time::timeout;

use super::{
    cluster::{AUTHORITY, Cluster, Page, Peers, Session, browser},
    host::{DEPLOYMENT, Host, Installed, OWNER, grant, id, key, now},
};

/// Bounds the wait for an answer. A value of a server that does not answer
/// disappears when its lease ends, after 15 seconds.
const ANSWER: Duration = Duration::from_secs(40);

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
    /// An instance on another server uses it.
    TwoServers,
}
pub use Place::*;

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
    /// Reads an output.
    Read,
    /// Looks at the page of the instance, which shows the pattern's own page.
    Look,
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
    /// What the page shows while the other server does not answer.
    away: Option<Answer>,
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

impl Step {
    /// Every place refuses the call.
    pub fn refused(self, reason: ReasonClass) -> Self {
        Self {
            answer: Refused(reason),
            ..self
        }
    }

    /// Every place shows no value.
    pub fn missing(self, reason: UnavailableReason) -> Self {
        Self {
            answer: Missing(reason),
            ..self
        }
    }

    /// `place` gives `answer` until change `plan` of `docs/plans/runtime-layers`
    /// lands. The test fails once the place answers as the others do.
    pub fn except(mut self, place: Place, answer: Answer, plan: &'static str) -> Self {
        assert_ne!(answer, self.answer, "This is no exception");
        // A value that is on its way passes through these.
        let passing = [UnavailableReason::Syncing, UnavailableReason::Pending];
        assert!(!passing.map(Missing).contains(&answer), "{answer:?}");
        self.gaps.push((place, answer, plan));
        self
    }

    /// While the server that holds the pattern does not answer, the page of
    /// another server shows no value for this reason. Afterwards it shows the
    /// value again.
    pub fn while_away(self, reason: UnavailableReason) -> Self {
        Self {
            away: Some(Missing(reason)),
            ..self
        }
    }
}

impl fmt::Display for Step {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self { person, export, .. } = self;
        match &self.act {
            Act::Call(event) => write!(f, "{person:?} calls {export} with {event}"),
            Act::Read => write!(f, "{person:?} reads {export}"),
            Act::Look => write!(f, "{person:?} looks at the page"),
        }
    }
}

/// Runs `steps` with an instance of `pattern` in every place, one after the
/// other. `outputs` names the outputs that the steps read, with their types.
/// Panics with every answer that differs from the one of its step.
pub async fn places(pattern: &str, outputs: &[(&str, &str)], steps: &[Step]) {
    let mut wrong = vec![];
    for place in [Alone, OneSpace, TwoSpaces, TwoServers] {
        let mut stage = Stage::new(place, pattern, outputs).await;
        for (n, step) in steps.iter().enumerate() {
            if let Err(error) = stage.run(step).await {
                wrong.push(format!("{place:?}, step {}: {step}: {error}", n + 1));
            }
        }
        stage.stop().await;
    }
    assert!(wrong.is_empty(), "\n{}\n", wrong.join("\n"));
}

/// A pattern in one place, and the servers that hold it and its page.
struct Stage {
    place: Place,
    cluster: Arc<Cluster>,
    /// Holds the page, and in all places but one also the pattern.
    near: Host,
    /// Holds the pattern in [`TwoServers`].
    far: Option<Host>,
    pattern: Installed,
    /// The instance that a person uses.
    page: Installed,
    /// How many events were sent.
    events: u8,
}

impl Stage {
    async fn new(place: Place, source: &str, outputs: &[(&str, &str)]) -> Self {
        let cluster = Arc::new(Cluster::default());
        let peers = Arc::new(Peers(cluster.clone()));
        let view = Arc::new(RemoteExports::new(peers, Limits::default()));
        let near = Host::start_with(Some(AUTHORITY), Some(view)).await;
        cluster.join("near", &near);
        let mut far = None;
        if place == TwoServers {
            let host = Host::start_with(Some(AUTHORITY), None).await;
            cluster.join("far", &host);
            far = Some(host);
        }

        let holder = far.as_ref().unwrap_or(&near);
        let mut owner = holder.client(OWNER).await;
        let pattern = holder.install(&mut owner, 100, source).await;
        admit(&mut owner, &pattern, 110).await;
        if far.is_some() {
            cluster.serve(pattern.space(), "far", 1);
            // A gate never opens a space that lives elsewhere.
            let name = pattern.name().to_owned();
            near.gate.seen.lock().unwrap().insert(name);
        }
        let mut stage = Self {
            place,
            cluster,
            page: pattern.clone(),
            pattern,
            near,
            far,
            events: 0,
        };
        if place != Alone {
            stage.show(outputs).await;
        }
        stage
    }

    /// Installs an instance that shows the pattern and calls its verbs.
    async fn show(&mut self, outputs: &[(&str, &str)]) {
        let shape = self.session(Owner, false, &ClientKind::Row).await.shape;
        let source = outer(&shape, outputs);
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
        let instance = Argument::ExternalInstance {
            space: self.pattern.space(),
            instance: self.pattern.row(),
        };
        let mut session = self.session(Owner, true, &ClientKind::Row).await;
        session.call("useInner", vec![("inner", instance)], 1).await;
        assert_eq!(answer(&session.outcome().await), Done, "{source}");
        self.events = 1;
    }

    /// A session of `person` at the page, or at the pattern itself. A new one
    /// for each step, as an agent's delegation is short.
    async fn session(&self, person: Person, at_page: bool, kind: &ClientKind) -> Session {
        let (host, installed) = match (&self.far, at_page) {
            (Some(far), false) => (far, &self.pattern),
            (None, false) => (&self.near, &self.pattern),
            (_, true) => (&self.near, &self.page),
        };
        let signer = person.signer();
        let mut evidence = host.evidence(signer);
        if person == Agent {
            let start = now() / 1000 * 1000;
            let link = Delegation::issue(
                &key(Writer.signer()),
                key(signer).did().clone(),
                Some(key(DEPLOYMENT).did().clone()),
                Kind::ActsFor,
                Scope::ALL,
                start,
                Some(start + 120_000),
            );
            let delegation = SessionDelegation {
                chain: vec![link.unwrap().encode().unwrap()],
                ..Default::default()
            };
            evidence.principal = id(Writer.signer());
            evidence.delegation = Some(delegation.encode().unwrap());
        }
        host.session(&evidence, signer, kind, installed).await
    }

    async fn run(&mut self, step: &Step) -> Result<(), String> {
        let gap = step.gaps.iter().find(|(place, ..)| *place == self.place);
        if let (Some(away), TwoServers) = (&step.away, self.place) {
            self.cluster.hold(true);
            let seen = self.reads(step, away, None).await;
            self.cluster.hold(false);
            seen.map_err(|error| format!("while the other server is away: {error}"))?;
        }
        let instead = gap.map(|(_, answer, _)| answer);
        let expected = instead.unwrap_or(&step.answer);
        let answer = match &step.act {
            Act::Call(event) => self.calls(step, event, true).await,
            Act::Read | Act::Look => {
                let better = instead.map(|_| &step.answer);
                self.reads(step, expected, better).await?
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

    /// Sends the call of `step` to the page, or to the pattern itself.
    async fn calls(&mut self, step: &Step, event: &Json, at_page: bool) -> Answer {
        self.events += 1;
        let kind = &ClientKind::Row;
        let mut session = self.session(step.person, at_page, kind).await;
        let fields = event.as_object().into_iter().flatten();
        let fields = fields.map(|(name, value)| (name.as_str(), argument(value)));
        session
            .call(step.export, fields.collect(), self.events)
            .await;
        answer(&session.outcome().await)
    }

    /// Reads the output of `step` until the page shows `expected` or `better`.
    async fn reads(
        &self,
        step: &Step,
        expected: &Answer,
        better: Option<&Answer>,
    ) -> Result<Answer, String> {
        let kind = match step.act {
            Act::Look => browser(),
            _ => ClientKind::Row,
        };
        let mut session = self.session(step.person, true, &kind).await;
        session.follow(step.export).await;
        let mut rows = Rows::default();
        let mut page = Page::default();
        let mut last = None;
        let found = timeout(ANSWER, async {
            loop {
                let mut message = session.next().await;
                if let ServerMessage::Refusal(refusal) = &message {
                    let refused = Refused(refusal.reason.class());
                    if refused == *expected {
                        return refused;
                    }
                    last = Some(refused);
                    continue;
                }
                let answer = if step.act == Act::Look {
                    page.receive(&mut message);
                    let shown = [Some(expected), better].into_iter().flatten();
                    let mut shown = shown.filter(|answer| match answer {
                        Shown(Json::String(text)) => page.shows(text),
                        _ => false,
                    });
                    match shown.next() {
                        Some(answer) => answer.clone(),
                        None => continue,
                    }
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
                    rows.answer(expected)
                };
                // Nobody may see a withheld value, not even before the reason.
                let leaked = matches!(step.answer, Missing(_))
                    && matches!(&answer, Shown(value) if !value.is_null());
                if leaked || answer == *expected || Some(&answer) == better {
                    return answer;
                }
                last = Some(answer);
            }
        });
        let found = found.await;
        found.map_err(|_| format!("expected {expected:?}, last saw {last:?}"))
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
            }
        }
    }

    /// What the page shows, as a list where `expected` is one.
    fn answer(&self, expected: &Answer) -> Answer {
        let mut values = vec![];
        for id in &self.order {
            for answer in self.fields[id].values() {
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
            (_, []) => Shown(Json::Null),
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

fn argument(value: &Json) -> Argument {
    match value {
        Json::Null => Argument::Null,
        Json::Bool(value) => Argument::Bool(*value),
        Json::Number(value) => Argument::Number(Number::new(value.as_f64().unwrap())),
        Json::String(value) => Argument::Text(value.as_str().into()),
        other => panic!("Give {other} a case here"),
    }
}

/// The source of a pattern that shows the instance that `shape` describes, with
/// the `outputs` that the test reads, and calls its verbs.
fn outer(shape: &Described, outputs: &[(&str, &str)]) -> String {
    let mut inner = vec![];
    let mut handlers = String::new();
    let mut exports = vec!["useInner: useInner(s)".to_owned()];
    for (name, ty) in outputs {
        inner.push(format!("{name}: {ty}"));
        exports.push(format!("{name}: s.inner?.{name}"));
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
        exports.push("[UI]: <main>{s.inner}</main>".into());
    }
    format!(
        r#"import {{ handler, type InstanceRef, pattern, type PatternState, UI, type Verb }}
  from "@commonfabric/pattern-language";
type Inner = InstanceRef<{{ {} }}>;
type State = {{ inner?: Inner }};
const useInner = handler<{{ inner: Inner }}, State>(({{ inner }}, s) => {{
  s.inner = inner;
}});
{handlers}export const Outer = pattern((s: PatternState<State>) => ({{
  {},
}}));
"#,
        inner.join("; "),
        exports.join(",\n  "),
    )
}

/// `ty` as an author writes it.
fn written(ty: &Type) -> String {
    match ty {
        Type::Scalar(name) => name.clone(),
        Type::Record(fields) => {
            let fields = fields.iter().map(|field| {
                let mark = if field.optional { "?" } else { "" };
                format!("{}{mark}: {}", field.name, written(&field.ty))
            });
            format!("{{ {} }}", fields.collect::<Vec<_>>().join("; "))
        }
        Type::Array(item) => format!("({})[]", written(item)),
        Type::Optional(inner) => format!("({} | undefined)", written(inner)),
        other => panic!("Give {other:?} a case here"),
    }
}
