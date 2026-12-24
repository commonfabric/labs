//! Agent browsing in separate web sessions that a browser host of the
//! person holds (agent browsing; TOOL-35 to TOOL-38). One provider instance serves one
//! role of a browsing run: the job's agent that starts runs, a run's main
//! agent that acts blind, and the subagents that read pages. It reaches the
//! host on channels the row server relays, labels everything a page shows,
//! and starts the agents that code picks as children it asks the loop for
//! (AGENT-57).

#![forbid(unsafe_code)]
#![cfg(not(target_arch = "wasm32"))]

pub mod channel;
mod labels;
pub mod message;
pub mod need;
mod passage;
mod receipt;
pub mod release;
mod run;
mod tools;
pub mod wire;

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex, OnceLock},
};

use commonfabric_core_kernel::{Atom, WEB_PAGE_CAVEATS};
use harness_loop::{
    BoxFuture, Call, ChildRequest, ChildReturn, Consulted, Fault, Opening, Provider,
};
use harness_records::{
    Boundary, CallId, Class, Content, DescribedTool, Digest, Disposition, EffectClass,
    EnforcementMode, Health, Label, ModelView, ProfileName, ProviderEntry, ProviderSource,
    Referent, Span, ToolName, ToolOutcome, TrustKind,
};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::Mutex as AsyncMutex;

use channel::{Channel, Connect, Sent, Unusable};
use message::{Answer, Get, Kind, Operation, Page, Status};

/// What a provider instance is to its run.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "kebab-case")]
pub enum Role {
    /// The job's agent, which may start browsing runs.
    Job,
    /// A browsing run's main agent, which never sees a page.
    Run,
    /// A research agent, on read-only sessions.
    Research,
    /// A logged-in agent, on one locked-down session.
    LoggedIn,
    /// A logged-in agent whose question holds a released value, which may
    /// not scroll, so that none of its operations reaches the site
    /// (§13.13.19.4).
    Reader,
    /// A checker of one proposed action, on its session.
    Checker,
    /// The consent checker, which has no session.
    Consent,
    /// A reading run's main agent, which reads a need's value at one site
    /// in a scope of its own and never sees a page (BD36).
    Reading,
}

/// What the agents of a harness's browsing runs share. One record serves
/// every provider a harness makes: what the logged-in agents of reading runs
/// answered, by the scope and the call, the value and its label, so that the
/// run that stated a need takes its value from the answer its reading run
/// named, and no main agent writes or reads it; and what the agents know of
/// each session, so that what one agent does in a session marks it for every
/// other.
#[derive(Default)]
pub struct Readings {
    answers: Mutex<BTreeMap<(String, String), (Value, Label)>>,
    /// What the agents know of each session a provider took up, by its
    /// identity.
    sessions: Mutex<BTreeMap<String, Marks>>,
    /// Each passage an agent selected, by its scope and reference: its text
    /// and label (BD34), which takes the reference's place in a value read at
    /// a site, and the record the person's display is sent where an answer
    /// cites it.
    passages: Mutex<BTreeMap<(String, String), Selected>>,
    /// Each node reference and URL reference the harness minted, by its
    /// token (BD24).
    refs: Mutex<BTreeMap<String, Minted>>,
    /// The needs to the task counted toward the run of each scope, by what
    /// stated each: a run's eight, the starter's needs among them.
    counted: Mutex<BTreeMap<String, BTreeSet<String>>>,
    /// What the person declined in each turn, by the turn, the request (a
    /// hand-off, or a sign-in from `owner`) and the site, with the label of
    /// their answer (rule 14).
    declined: Mutex<BTreeMap<(Turn, &'static str, String), Label>>,
    /// The turn each reading run's scope serves, by the scope.
    turns: Mutex<BTreeMap<String, Turn>>,
}

/// A passage an agent selected (BD34): its text, its label, and the record
/// the person's display is sent of it.
struct Selected {
    text: String,
    label: Label,
    record: Value,
}

/// A turn of a job: its browsing scope, and the job's run of that turn.
pub(crate) type Turn = (String, String);

/// The most needs to the task a browsing run releases (§13.13.19.13).
const NEEDS: usize = 8;

impl Readings {
    /// Counts the need `need` toward the run of `scope`, where the run has
    /// fewer than eight; whether it is counted.
    pub(crate) fn count(&self, scope: &str, need: &str) -> bool {
        let mut counted = self.counted.lock().unwrap();
        let of = counted.entry(scope.to_owned()).or_default();
        of.contains(need) || of.len() < NEEDS && of.insert(need.to_owned())
    }

    /// Takes back the count of a need that came to no outcome.
    pub(crate) fn uncount(&self, scope: &str, need: &str) {
        if let Some(of) = self.counted.lock().unwrap().get_mut(scope) {
            of.remove(need);
        }
    }

    /// A new run of `scope` starts, and counts from none.
    pub(crate) fn started(&self, scope: &str) {
        self.counted.lock().unwrap().remove(scope);
    }

    /// The reading run of the scope `minted` serves `turn`.
    pub(crate) fn serve(&self, minted: &str, turn: Turn) {
        self.turns.lock().unwrap().insert(minted.to_owned(), turn);
    }

    /// The turn the reading run of `minted` serves.
    pub(crate) fn turn(&self, minted: &str) -> Option<Turn> {
        self.turns.lock().unwrap().get(minted).cloned()
    }

    /// The person declined `request` at `site` in `turn`, in an answer
    /// labeled `label`.
    pub(crate) fn decline(&self, turn: Turn, request: &'static str, site: &str, label: Label) {
        self.declined
            .lock()
            .unwrap()
            .insert((turn, request, site.to_owned()), label);
    }

    /// The label of the person's answer, where they declined `request` at
    /// `site` in `turn`.
    pub(crate) fn declined(&self, turn: &Turn, request: &'static str, site: &str) -> Option<Label> {
        self.declined
            .lock()
            .unwrap()
            .get(&(turn.clone(), request, site.to_owned()))
            .cloned()
    }

    /// `scope` ended: what its runs read and counted is forgotten.
    pub(crate) fn end(&self, scope: &str) {
        self.turns.lock().unwrap().remove(scope);
        self.declined
            .lock()
            .unwrap()
            .retain(|((of, _), _, _), _| of != scope);
        self.answers.lock().unwrap().retain(|(s, _), _| s != scope);
        self.sessions
            .lock()
            .unwrap()
            .retain(|identity, _| parse_session(identity).is_some_and(|(s, _)| s != scope));
        self.passages.lock().unwrap().retain(|(s, _), _| s != scope);
        self.refs
            .lock()
            .unwrap()
            .retain(|_, minted| minted.scope != scope);
        self.counted.lock().unwrap().remove(scope);
    }

    /// Keeps `minted` under a token of its own, which no agent can guess,
    /// and returns the token.
    pub(crate) fn mint(&self, minted: Minted) -> Option<String> {
        let token = token(match minted.of {
            Of::Node => "node",
            Of::Url { .. } => "url",
        })?;
        self.refs.lock().unwrap().insert(token.clone(), minted);
        Some(token)
    }

    /// The reference `token` names, where the harness minted one.
    pub(crate) fn minted(&self, token: &str) -> Option<Minted> {
        self.refs.lock().unwrap().get(token).cloned()
    }

    pub(crate) fn keep(&self, scope: &str, call: &str, value: Value, label: Label) {
        self.answers
            .lock()
            .unwrap()
            .insert((scope.to_owned(), call.to_owned()), (value, label));
    }

    pub(crate) fn take(&self, scope: &str, call: &str) -> Option<(Value, Label)> {
        self.answers
            .lock()
            .unwrap()
            .remove(&(scope.to_owned(), call.to_owned()))
    }

    /// What the agents know of the session `identity`, where a provider took
    /// it up.
    pub(crate) fn marks(&self, identity: &str) -> Option<Marks> {
        self.sessions.lock().unwrap().get(identity).cloned()
    }

    /// Takes up the session `identity` with `marks`, where no provider has.
    pub(crate) fn take_up(&self, identity: &str, marks: Marks) {
        self.sessions
            .lock()
            .unwrap()
            .entry(identity.to_owned())
            .or_insert(marks);
    }

    /// Changes what the agents know of the session `identity`, where a
    /// provider took it up, and returns what `change` returns.
    pub(crate) fn mark<T>(
        &self,
        identity: &str,
        change: impl FnOnce(&mut Marks) -> T,
    ) -> Option<T> {
        self.sessions.lock().unwrap().get_mut(identity).map(change)
    }

    /// Forgets the session `identity`, which closed.
    pub(crate) fn closed(&self, identity: &str) {
        self.sessions.lock().unwrap().remove(identity);
    }

    pub(crate) fn passage(
        &self,
        scope: &str,
        reference: &str,
        text: &str,
        label: &Label,
        record: Value,
    ) {
        self.passages.lock().unwrap().insert(
            (scope.to_owned(), reference.to_owned()),
            Selected {
                text: text.to_owned(),
                label: label.clone(),
                record,
            },
        );
    }

    /// The record and label of the passage `reference` of `scope`, for the
    /// person's display.
    fn cited(&self, scope: &str, reference: &str) -> Option<(Value, Label)> {
        let passages = self.passages.lock().unwrap();
        let selected = passages.get(&(scope.to_owned(), reference.to_owned()))?;
        Some((selected.record.clone(), selected.label.clone()))
    }

    /// `value` with each passage reference of `scope` it holds replaced by
    /// the passage's text, and the label of every passage it held.
    pub(crate) fn quoted(&self, scope: &str, value: &Value) -> (Value, Label) {
        let passages = self.passages.lock().unwrap();
        let mut label = Label::default();
        let value = walk(value, &mut |text| {
            passages
                .get(&(scope.to_owned(), text.to_owned()))
                .map(|selected| {
                    label = labels::join(&label, &selected.label);
                    selected.text.clone()
                })
        });
        (value, label)
    }
}

/// What the agents of a harness know of one session.
#[derive(Clone, Debug, Default)]
pub(crate) struct Marks {
    /// The site a locked-down session is bound to, and None for a read-only
    /// session.
    pub bound: Option<String>,

    /// Whether it holds the person's account data at its bound site (rule 9).
    pub holds: bool,

    /// Whether an agent of the scope's runs may have put text into it, or a
    /// run took it over from an earlier job, so that a passage read in it
    /// carries no observation atom (BD34).
    pub written: bool,

    /// The label of its latest result that had a page, where that page is
    /// away: that it is away is page state, which a refusal that reveals it
    /// carries (§13.13.19.2).
    pub away: Option<Label>,

    /// The label of its latest result that had a page, where that page of a
    /// locked-down session did not load over verified TLS, which is page
    /// state too.
    pub unverified: Option<Label>,

    /// The job's run of the turn whose browsing run opened it or took it
    /// over, where a run of this harness did.
    pub turn: Option<String>,
}

/// A node reference or a URL reference the harness minted in a session
/// (BD24): what the host named, and the label of the result it came from.
#[derive(Clone, Debug)]
pub(crate) struct Minted {
    pub scope: String,
    /// The name of the session it names an element or an address of.
    pub session: String,
    /// The host's bytes: a node's `ref`, or the address's `url-ref`.
    pub bytes: Vec<u8>,
    pub of: Of,
    pub label: Label,
}

/// What a [`Minted`] reference names.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum Of {
    /// An element of its session's page.
    Node,
    /// An address on `site`, which opens in any session of the scope where a
    /// read-only session minted it, and otherwise only in its own.
    Url {
        site: Option<String>,
        anywhere: bool,
    },
}

/// A token of `kind` no agent can guess, even one that knows a call's
/// identifier.
pub(crate) fn token(kind: &str) -> Option<String> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).ok()?;
    bytes[6] = (bytes[6] & 15) | 64;
    bytes[8] = (bytes[8] & 63) | 128;
    let id = format!("{:032x}", u128::from_be_bytes(bytes));
    Some(format!(
        "{kind}-{}-{}-{}-{}-{}",
        &id[..8],
        &id[8..12],
        &id[12..16],
        &id[16..20],
        &id[20..]
    ))
}

/// Forgets what the runs of a scope read when it goes out of use.
pub(crate) struct Forget<'a>(pub(crate) &'a Readings, pub(crate) &'a str);

impl Drop for Forget<'_> {
    fn drop(&mut self) {
        self.0.end(self.1);
    }
}

/// `value` with each string `replace` gives a replacement for replaced.
fn walk(value: &Value, replace: &mut impl FnMut(&str) -> Option<String>) -> Value {
    match value {
        Value::String(text) => Value::String(replace(text).unwrap_or_else(|| text.clone())),
        Value::Array(items) => Value::Array(items.iter().map(|v| walk(v, replace)).collect()),
        Value::Object(fields) => Value::Object(
            fields
                .iter()
                .map(|(k, v)| (k.clone(), walk(v, replace)))
                .collect(),
        ),
        other => other.clone(),
    }
}

/// The child profiles each role's provider starts.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct Children {
    pub run: Option<ProfileName>,
    pub research: Option<ProfileName>,
    pub logged_in: Option<ProfileName>,
    /// The checkers, one profile for each model family available, the run's
    /// own first. An action's goal checker runs on the first, and each further
    /// checker on the next in turn, so the checkers of an elevated action use
    /// as many families as there are (rule 8).
    #[serde(default)]
    pub checkers: Vec<ProfileName>,
    pub consent: Option<ProfileName>,
    /// The model call that picks a need's value from what a search found,
    /// with no tools and no session.
    pub finder: Option<ProfileName>,
    /// A reading run, which reads a need's value at a site (BD36).
    pub reading: Option<ProfileName>,
    /// A logged-in agent asked a question that holds a released value.
    pub reader: Option<ProfileName>,
}

/// The settings of a profile's built-in `browsing` provider.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    pub role: Role,
    /// How the provider reaches the person's host. A test gives the provider
    /// an [`Opener`] in its place.
    #[serde(default)]
    pub connect: Option<Connect>,
    #[serde(default)]
    pub children: Children,
    /// For a job, the caveat kinds of a web page its agent may observe: its
    /// observation policy, fixed as it starts. A job observes its run's
    /// answer only where this admits every caveat the answer carries, and
    /// otherwise holds it by reference (BD35). None by default, the
    /// strictest policy.
    #[serde(default)]
    pub observes: BTreeSet<String>,
}

/// Opens channels to the person's host.
pub trait Opener: Send + Sync {
    /// The person whose host it reaches, and the DID of the provider's key.
    fn identities(&self) -> Result<(String, String), Unusable>;

    /// Opens a channel that views `scope`.
    fn open(&self, scope: [u8; 16], reading: bool) -> BoxFuture<'_, Result<Channel, Unusable>>;
}

struct RowOpener(Connect);

impl Opener for RowOpener {
    fn identities(&self) -> Result<(String, String), Unusable> {
        let (person, signer) = self.0.identities()?;
        Ok((person.to_string(), signer.to_string()))
    }

    fn open(&self, scope: [u8; 16], reading: bool) -> BoxFuture<'_, Result<Channel, Unusable>> {
        Box::pin(async move {
            let journal = format!(
                "browsing-{}",
                Digest::of(&scope).as_str().trim_start_matches("sha256:")
            );
            self.0.open(&journal, scope, reading).await
        })
    }
}

/// The host's answer does not fit what the harness knows of its session: a
/// page away where it is not, or a record of labels that does not decode.
pub(crate) fn misfit() -> Fault {
    Fault {
        boundary: Boundary::Mediator,
        class: Class::fault(),
        message: "The browser host gave a result that does not fit its session, or kept a label \
                  that does not decode."
            .into(),
        detail: None,
    }
}

/// The harness could not encode a label it keeps with a session, which is
/// its own fault and not the host's.
pub(crate) fn unencodable() -> Fault {
    Fault {
        boundary: Boundary::Mediator,
        class: Class::fault(),
        message: "The browsing provider could not encode a label for the browser host.".into(),
        detail: None,
    }
}

pub(crate) fn fault(message: &str) -> Fault {
    Fault {
        boundary: Boundary::Configuration,
        class: Class::configuration(),
        message: message.into(),
        detail: None,
    }
}

pub(crate) fn refused(class: Class) -> ToolOutcome {
    ToolOutcome::of(Disposition::Refused { class })
}

/// The refusal of an operation on a session that ended, as one the main
/// agent closed while the operation was on its way.
pub(crate) fn ended() -> ToolOutcome {
    refused(Class::new(Status::SessionEnded.word()).unwrap_or_else(|_| Class::fault()))
}

/// An outcome with `text` and `fields` as its view, under `label`.
pub(crate) fn shown(text: impl Into<String>, fields: Option<Value>, label: Label) -> ToolOutcome {
    let mut outcome = ToolOutcome::of(Disposition::Ok);
    outcome.view = Some(ModelView {
        text: vec![Span::Text(text.into())],
        fields,
        ..Default::default()
    });
    outcome.label = Some(label);
    outcome
}

/// A refusal under the label of what decided it, which names the step that
/// refused and nothing a checker wrote (rule 6).
pub(crate) fn refused_at(step: &str, label: Label) -> ToolOutcome {
    let mut outcome = refused(Class::authority());
    outcome.view = Some(ModelView {
        text: vec![Span::Text(format!("Refused at {step}."))],
        fields: Some(json!({ "refused_at": step })),
        ..Default::default()
    });
    outcome.label = Some(label);
    outcome
}

/// A session this instance knows of.
#[derive(Clone, Debug)]
pub(crate) struct Known {
    pub kind: Kind,
    pub site: Option<String>,
}

/// The identity of a session's handle: the scope's name and the session's.
pub(crate) fn session_identity(scope: &str, name: &str) -> String {
    format!("{}:{scope}:{name}", tools::SESSION_KIND)
}

pub(crate) fn parse_session(identity: &str) -> Option<(&str, &str)> {
    let rest = identity
        .strip_prefix(tools::SESSION_KIND)?
        .strip_prefix(':')?;
    let (scope, name) = rest.rsplit_once(':')?;
    message::is_session_name(name).then_some((scope, name))
}

/// The provider of one session of one role.
pub struct Browsing {
    pub(crate) settings: Settings,
    opener: Arc<dyn Opener>,
    pub(crate) person: String,
    signer: String,
    /// The browsing scope's name: the job's harness session (AGENT-58).
    pub(crate) scope: OnceLock<String>,
    /// For a run's main agent, the job's run of the turn that started it.
    pub(crate) turn: OnceLock<String>,
    channels: AsyncMutex<BTreeMap<[u8; 16], Arc<Channel>>>,
    pub(crate) known: Mutex<BTreeMap<String, Known>>,
    listed: Mutex<BTreeSet<Atom>>,
    /// What each call of a tool that consults was doing between its rounds.
    pub(crate) rounds: Mutex<BTreeMap<CallId, run::Round>>,
    /// The label of which sessions the scope has: what the host kept for the
    /// scope, joined with the main agent's context at each opening and
    /// closing (rule 9), or None where the host's record does not decode.
    pub(crate) scoped: Mutex<Option<Label>>,
    /// The search of the person's data, where the deployment has one.
    pub(crate) search: Option<Arc<dyn release::Search>>,
    /// The values released to a site, by their referents' identities, kept
    /// in memory for as long as the provider is open (contract C).
    pub(crate) released: Mutex<BTreeMap<String, release::Release>>,
    /// What the agents of the harness's browsing runs share.
    pub(crate) readings: Arc<Readings>,
    /// The scopes this provider minted for reading runs, whose channels say
    /// so in their `hello`.
    pub(crate) minted: Mutex<BTreeSet<String>>,
    /// The receipts each call that consults has made so far, for its raw
    /// output (contract D).
    pub(crate) receipts: Mutex<BTreeMap<CallId, Vec<Value>>>,
}

impl Browsing {
    /// Reads the settings of `entry`, reaching the host through `opener`
    /// where there is one and otherwise through the settings' row server.
    pub fn new(entry: &ProviderEntry, opener: Option<Arc<dyn Opener>>) -> Result<Self, Fault> {
        let ProviderSource::BuiltIn { settings, .. } = &entry.source else {
            return Err(fault("Browsing is a built-in provider."));
        };
        let settings: Settings = serde_json::from_value(Value::Object(settings.clone()))
            .map_err(|_| fault("Invalid browsing provider settings."))?;
        if entry.trust != TrustKind::Mediator {
            return Err(fault("Browsing labels what it returns, as a mediator."));
        }
        if !settings
            .observes
            .iter()
            .all(|kind| WEB_PAGE_CAVEATS.contains(&kind.as_str()))
            || settings.role != Role::Job && !settings.observes.is_empty()
        {
            return Err(fault("Only a job states the page caveats it observes."));
        }
        let checkers = &settings.children.checkers;
        if checkers.iter().collect::<BTreeSet<_>>().len() != checkers.len() {
            return Err(fault(
                "Each checker profile is of a model family of its own.",
            ));
        }
        let opener: Arc<dyn Opener> = match (opener, &settings.connect) {
            (Some(opener), _) => opener,
            (None, Some(connect)) => Arc::new(RowOpener(connect.clone())),
            (None, None) => return Err(fault("Browsing needs a row server to reach the host.")),
        };
        let (person, signer) = opener
            .identities()
            .map_err(|_| fault("The browsing provider's identity cannot be read."))?;
        Ok(Self {
            settings,
            opener,
            person,
            signer,
            scope: OnceLock::new(),
            turn: OnceLock::new(),
            channels: AsyncMutex::default(),
            known: Mutex::default(),
            listed: Mutex::default(),
            rounds: Mutex::default(),
            scoped: Mutex::new(Some(Label::default())),
            search: None,
            released: Mutex::default(),
            readings: Arc::default(),
            minted: Mutex::default(),
            receipts: Mutex::default(),
        })
    }

    /// The provider, keeping and taking reading runs' answers in `readings`,
    /// which every provider of the harness shares.
    pub fn with_readings(mut self, readings: Arc<Readings>) -> Self {
        self.readings = readings;
        self
    }

    /// The provider, searching the person's data through `search`.
    pub fn with_search(mut self, search: Arc<dyn release::Search>) -> Self {
        self.search = Some(search);
        self
    }

    /// The 16 bytes that name the scope `name` on a channel.
    pub(crate) fn scope_bytes(&self, name: &str) -> [u8; 16] {
        let mut bytes = self.signer.as_bytes().to_vec();
        bytes.push(0);
        bytes.extend(name.as_bytes());
        let digest = Digest::of(&bytes).to_bytes();
        let mut scope = [0; 16];
        scope.copy_from_slice(&digest[..16]);
        scope
    }

    /// The channel of the scope `name`, opened on first use.
    pub(crate) async fn channel(&self, name: &str) -> Result<Arc<Channel>, Unusable> {
        let bytes = self.scope_bytes(name);
        let mut channels = self.channels.lock().await;
        // A channel whose link ended, as a connection that dropped between
        // turns ends it, is reached again; one the host ended is not.
        if let Some(channel) = channels.get(&bytes).filter(|channel| !channel.lost()) {
            return Ok(channel.clone());
        }
        let reading =
            self.settings.role == Role::Reading || self.minted.lock().unwrap().contains(name);
        let channel = Arc::new(self.opener.open(bytes, reading).await?);
        channels.insert(bytes, channel.clone());
        Ok(channel)
    }

    /// Takes up what the host still holds in the scope: its sessions, the
    /// label of which sessions there are, and what their sites list in the
    /// ceiling (AGENT-60), as a provider opened again for a restored session
    /// finds them. A scope no host answers for holds nothing yet. A run's main
    /// agent takes over each session from the earlier job that kept it, which
    /// is any but one a run of its own turn opened in this harness: from then
    /// on a locked-down one holds the person's account data at its site, and
    /// what is read in it may be the earlier run's own text (rule 9, BD34). A
    /// session whose label the host does not keep, or keeps in a record that
    /// does not decode, is not taken over.
    pub(crate) async fn recall(&self, scope: &str) -> Result<(), Fault> {
        let Ok(channel) = self.channel(scope).await else {
            return Ok(());
        };
        let answer = channel
            .perform(None, message::Operation::SessionList, Sent::default())
            .await;
        {
            let mut scoped = self.scoped.lock().unwrap();
            *scoped = scoped
                .as_ref()
                .zip(labels::kept(&answer.labels))
                .map(|(a, b)| labels::join(a, &b));
        }
        let turn = self.turn.get().cloned();
        for listed in answer.sessions {
            if labels::kept(&listed.labels).is_none() {
                continue;
            }
            let bound = listed
                .site
                .clone()
                .filter(|_| listed.kind == Kind::LockedDown);
            if let Some(site) = &bound {
                self.list([
                    labels::account_data(&self.person, site),
                    labels::released(&self.person, site),
                ]);
            }
            let identity = session_identity(scope, &listed.name);
            let earlier = self
                .readings
                .marks(&identity)
                .is_none_or(|marks| marks.turn != turn);
            self.readings.take_up(
                &identity,
                Marks {
                    bound,
                    ..Marks::default()
                },
            );
            if self.settings.role == Role::Run && earlier {
                self.readings.mark(&identity, |marks| {
                    marks.written = true;
                    marks.turn = turn.clone();
                });
                if !self.hold(&channel, scope, &listed.name).await? {
                    self.readings.closed(&identity);
                    continue;
                }
            }
            // That a session is away is page state, which the list does not
            // label, so the session is asked where its page is, under its own
            // label, and an action that waits for it to come back is refused
            // at the code checks (rule 5).
            if listed.away {
                let get = Operation::Get {
                    get: Get::Url,
                    target: None,
                };
                self.on_session(&channel, scope, &listed.name, get, None, false)
                    .await?;
            }
            self.known.lock().unwrap().insert(
                listed.name,
                Known {
                    kind: listed.kind,
                    site: listed.site,
                },
            );
        }
        Ok(())
    }

    /// Lists atoms in the session's ceiling (AGENT-60).
    pub(crate) fn list(&self, atoms: impl IntoIterator<Item = Atom>) {
        self.listed.lock().unwrap().extend(atoms);
    }

    /// Lists in the session's ceiling, which is `ceiling`, the person's
    /// account data and released values at a site that the children in
    /// `requests` list, since a child lists only atoms of its parent's
    /// ceiling (AGENT-60). A run's main agent admits both at every site
    /// (BD22), and lists them for the sites its operations name, which every
    /// child's are. Any other agent lists one only where `ceiling` admits it
    /// beside `User(p)`, where every clause that holds it has it, so the
    /// list lets that agent read no clause it could not read before.
    pub(crate) fn list_for(&self, ceiling: &Label, requests: &[ChildRequest]) {
        let atoms: Vec<Atom> = requests
            .iter()
            .flat_map(|request| &request.ceiling)
            .filter(|atom| {
                labels::of_a_site(atom, &self.person)
                    && (self.settings.role == Role::Run
                        || labels::admits_beside(ceiling, &self.person, atom))
            })
            .cloned()
            .collect();
        self.list(atoms);
    }

    /// Lists the caveats of every site of `page`.
    pub(crate) fn list_page(&self, page: &Page) {
        for site in &page.sites {
            self.list(labels::caveats(site.as_deref()));
        }
    }

    /// What an operation that sends something labeled `sent` to a page of a
    /// session of `scope` bound to `bound` gives the host (rule 9): what the
    /// session keeps of the label, and, where the label holds the person's
    /// state, their account data at the bound site, which the session holds
    /// from then on, and the audience the host checks as it delivers.
    pub(crate) fn sending(
        &self,
        scope: &str,
        bound: Option<&str>,
        sent: Option<&Label>,
    ) -> Result<Sent, Fault> {
        let audience = sent.is_some_and(|label| labels::holds_state(label, &self.person, scope));
        let holding = bound.filter(|_| audience);
        let keep = sent
            .map(|label| {
                let mut keep = labels::carried(label, &self.person);
                if let Some(site) = holding {
                    keep = labels::join(&keep, &labels::account(&self.person, site));
                }
                labels::encode(&keep).ok_or_else(unencodable)
            })
            .transpose()?;
        Ok(Sent {
            holds_account: holding.is_some(),
            audience,
            keep,
        })
    }

    /// Performs `operation` on the session `name` of `scope`, which a
    /// provider of the harness took up, keeping with the session first what
    /// [`Self::sending`] gives of `sent`, the label of what the operation
    /// sends the page (rule 9). Each request says whether the session holds
    /// the person's account data. An operation that may put text into the
    /// page marks the session written (BD34). Returns the answer and the label
    /// of what it shows ([`Self::noted`]), None where no provider holds the
    /// session, before the operation or once its answer came, and a fault
    /// where the answer does not fit the session.
    pub(crate) async fn on_session(
        &self,
        channel: &Channel,
        scope: &str,
        name: &str,
        operation: Operation,
        sent: Option<&Label>,
        content: bool,
    ) -> Result<Option<(Answer, Label)>, Fault> {
        let identity = session_identity(scope, name);
        let Some(marks) = self.readings.marks(&identity) else {
            return Ok(None);
        };
        let mut sending = self.sending(scope, marks.bound.as_deref(), sent)?;
        let written = writes_into(&operation);
        self.readings.mark(&identity, |marks| {
            marks.holds |= sending.holds_account;
            marks.written |= written;
        });
        sending.holds_account |= marks.holds;
        let audience = sending.audience;
        let answer = channel.perform(Some(name), operation, sending).await;
        let label = self.noted(&identity, &answer, content, audience)?;
        Ok(label.map(|label| (answer, label)))
    }

    /// What the host's `describe` reports of the element `node` of the
    /// session `name` of `scope`, as [`Self::on_session`] gives it.
    pub(crate) async fn describe(
        &self,
        channel: &Channel,
        scope: &str,
        name: &str,
        node: &[u8],
    ) -> Result<Option<(Answer, Label)>, Fault> {
        let describe = Operation::Describe(node.to_vec());
        self.on_session(channel, scope, name, describe, None, false)
            .await
    }

    /// Keeps `context`, the main agent's context as it opens or closes a
    /// session of the scope `channel` views, with the scope, whose label of
    /// which sessions there are joins its task clauses and caveats (rule 9);
    /// whether the host kept it.
    pub(crate) async fn note_scope(&self, channel: &Channel, context: &Label) -> bool {
        let context = labels::carried(context, &self.person);
        let Some(bytes) = labels::encode(&context) else {
            return false;
        };
        {
            let mut scoped = self.scoped.lock().unwrap();
            *scoped = scoped.as_ref().map(|label| labels::join(label, &context));
        }
        let answer = channel
            .perform(None, Operation::Keep(bytes), Sent::default())
            .await;
        answer.status == Status::Ok
    }

    /// Keeps with the session `name` of `scope` that it holds the person's
    /// account data at its bound site, from the moment it may hold their
    /// state there (rule 9); a read-only session never holds it. Returns
    /// false where the host did not keep it, and then nothing more goes to
    /// the session, and true otherwise.
    pub(crate) async fn hold(
        &self,
        channel: &Channel,
        scope: &str,
        name: &str,
    ) -> Result<bool, Fault> {
        let identity = session_identity(scope, name);
        let Some(marks) = self.readings.marks(&identity) else {
            return Ok(false);
        };
        let (Some(site), false) = (marks.bound, marks.holds) else {
            return Ok(true);
        };
        self.readings.mark(&identity, |marks| marks.holds = true);
        let label =
            labels::encode(&labels::account(&self.person, &site)).ok_or_else(unencodable)?;
        let kept = self
            .on_session(channel, scope, name, Operation::Keep(label), None, false)
            .await?;
        Ok(kept.is_some_and(|(answer, _)| answer.status == Status::Ok))
    }

    /// The label of the result that last showed the locked-down session
    /// `identity`'s page not loaded over verified TLS, where it did and
    /// `sent`, the label of what an operation sends that page, holds the
    /// person's state in `scope`. The host would refuse such an operation as
    /// it delivers it, and the harness refuses it first, at the code checks,
    /// so that no checker judges it (rule 6, step 1). An `open` loads another
    /// page, which this does not tell of.
    pub(crate) fn unverified(&self, identity: &str, scope: &str, sent: &Label) -> Option<Label> {
        let unverified = self.readings.marks(identity)?.unverified;
        unverified.filter(|_| labels::holds_state(sent, &self.person, scope))
    }

    /// Notes what `answer` says of the session `identity`, and returns the
    /// label of what it shows (rule 9): what the host keeps with the session,
    /// the person's account data at a locked-down session's site where it
    /// holds it, and the caveats of its page's sites. With `content`, the
    /// label is of the page's own content too, which carries the person's
    /// account data at each other site of the page where the session may hold
    /// their state; a page that is away shows no content, so that it is away
    /// carries none of that data (§13.13.19.2). A locked-down session holds
    /// their account data from the person's input or a sign-on, which the
    /// host's account record tells, and a result with no record is one after
    /// the person's input at every site. What it notes only grows, whatever
    /// another agent's answer noted meanwhile, but whether the session is away
    /// and whether its page loaded over verified TLS, which its latest page
    /// tells. None where no provider holds the session any longer, as when
    /// the main agent closed it while the answer was on its way. A fault where
    /// the host's record of labels does not decode, or the page does not fit
    /// the session: away exactly when off a locked-down session's site, never
    /// for a read-only session, and, in an ok answer to a request the host was
    /// to deliver only to a verified audience (`audience`), on the bound site
    /// only where it loaded over verified TLS (contract B).
    pub(crate) fn noted(
        &self,
        identity: &str,
        answer: &Answer,
        content: bool,
        audience: bool,
    ) -> Result<Option<Label>, Fault> {
        let Some(marks) = self.readings.marks(identity) else {
            return Ok(None);
        };
        let bound = marks.bound;
        let mut label = labels::kept(&answer.labels).ok_or_else(misfit)?;
        let page = answer.page.as_ref();
        let delivered = audience && answer.status == Status::Ok;
        let fits = page.is_none_or(|p| {
            p.away == (bound.is_some() && p.site != bound) && (p.away || p.tls || !delivered)
        });
        if !fits {
            return Err(misfit());
        }
        let away = page.is_some_and(|p| p.away);
        let sites = page.map_or(&[][..], |p| p.sites.as_slice());
        if let Some(bound) = &bound {
            let account = answer.account.as_ref();
            let recorded = account.is_none_or(|a| a.input || a.sign_on)
                || label
                    .0
                    .confidentiality
                    .iter()
                    .flatten()
                    .any(|atom| *atom == labels::account_data(&self.person, bound));
            let Some(holds) = self.readings.mark(identity, |marks| {
                marks.holds |= recorded;
                marks.holds
            }) else {
                return Ok(None);
            };
            let mut held: Vec<&String> = Vec::new();
            if holds {
                held.push(bound);
            }
            if content && !away {
                held.extend(sites.iter().flatten().filter(|site| {
                    *site != bound && account.is_none_or(|a| a.sites.contains(site))
                }));
            }
            for site in held {
                label = labels::join(&label, &labels::account(&self.person, site));
            }
        }
        let label = labels::with_caveats(&label, sites);
        if let Some(page) = page {
            let locked = bound.is_some();
            self.readings.mark(identity, |marks| {
                marks.away = page.away.then(|| label.clone());
                marks.unverified = (locked && !page.tls).then(|| label.clone());
            });
        }
        Ok(Some(label))
    }

    /// Performs an operation of a subagent on the session its handle names.
    async fn read(&self, call: Call<'_>) -> Result<ToolOutcome, Fault> {
        let Some(identity) = call.references.first().map(|r| r.referent.identity.clone()) else {
            return Ok(refused(Class::invalid()));
        };
        let Some((scope, name)) = parse_session(&identity) else {
            return Ok(refused(Class::invalid()));
        };
        let Some(operation) = run::operation(call.input) else {
            return Ok(refused(Class::invalid()));
        };
        let reads = matches!(
            operation,
            Operation::Snapshot { .. }
                | Operation::Get { .. }
                | Operation::Screenshot
                | Operation::Describe(_)
                | Operation::Wait(_)
        );
        let research = self.settings.role == Role::Research;
        let scrolls =
            self.settings.role != Role::Reader && matches!(operation, Operation::Scroll { .. });
        if !(research || reads || scrolls) {
            return Ok(refused(Class::authority()));
        }
        // A provider of the harness takes up every session it opens, so a
        // handle to any other names none of the run's.
        let Some(bound) = self.readings.marks(&identity).map(|marks| marks.bound) else {
            return Ok(refused(Class::invalid()));
        };
        // An operation that sends to the page, a scroll among them, releases
        // the agent's context to the session's site, or to any site from a
        // read-only session, and adds it to the session's label (rule 9).
        // What it holds of the person's goes only to a verified audience,
        // which the host checks as it delivers (§13.13.19.4).
        let sends = !reads && !matches!(operation, Operation::Console | Operation::Errors);
        let context = &call.context.conversation;
        if sends && !labels::goes_to(context, &self.person, bound.as_deref(), scope, true) {
            return Ok(refused_at("code-checks", context.clone()));
        }
        if let Some(seen) = self.unverified(&identity, scope, context).filter(|_| sends) {
            return Ok(refused_at("code-checks", labels::join(context, &seen)));
        }
        let channel = match self.channel(scope).await {
            Ok(channel) => channel,
            Err(_) => return Ok(run::failed()),
        };
        let action = operation.action();
        // What a `get` read, which a passage may be selected from only where
        // it is the page's text or title.
        let get = match &operation {
            Operation::Get { get, .. } => Some(get.word()),
            _ => None,
        };
        let shown_session = self
            .on_session(
                &channel,
                scope,
                name,
                operation,
                sends.then_some(context),
                true,
            )
            .await?;
        let Some((answer, label)) = shown_session else {
            return Ok(ended());
        };
        if let Some(page) = &answer.page {
            self.list_page(page);
        }
        let page = answer.page.clone().unwrap_or_default();
        // A locked-down session's address goes to no agent, which holds it as
        // a URL reference, since it may carry a sign-in token (§13.13.19.11).
        let locked = bound.is_some();
        // The bytes of the page's text in the view, before any fields.
        let mut text_bytes = 0;
        let mut outcome = if answer.status == Status::Ok {
            let mut fields = json!({
                "title": page.title, "site": page.site, "sites": page.sites, "away": page.away,
            });
            if !locked {
                fields["url"] = json!(page.url);
            }
            // A `get url` mints a URL reference, which the agent may answer
            // with: its holder sees its site, and its address goes only there
            // (BD24). One a read-only session minted opens in any session of
            // the scope, and one a locked-down session minted only in that
            // session, since its address may carry a sign-in token.
            // The reference carries the label of the result, and not the
            // account data of other sites that its page's content may hold
            // (rule 9).
            if let Some(bytes) = answer.url_ref.clone() {
                let site = page.site.clone();
                let address = labels::address(&self.person, site.as_deref().unwrap_or("null"));
                let Some(mut of) = self.noted(&identity, &answer, false, false)? else {
                    return Ok(ended());
                };
                of.0.confidentiality.push(vec![address]);
                let Some(minted) = self.readings.mint(Minted {
                    scope: scope.to_owned(),
                    session: name.to_owned(),
                    bytes,
                    of: Of::Url {
                        site,
                        anywhere: !locked,
                    },
                    label: of,
                }) else {
                    return Ok(run::failed());
                };
                fields["url_ref"] = json!(minted);
            }
            let text = match (&answer.url_ref, locked) {
                (Some(_), true) => "The address, as the URL reference url_ref.".to_owned(),
                _ => answer.text.clone().unwrap_or_default(),
            };
            text_bytes = text.len();
            let mut outcome = shown(text, Some(fields), label);
            if let Some(png) = &answer.png {
                let file = call
                    .files
                    .put(png.clone(), Some("image/png".into()))
                    .await?;
                if let Some(view) = &mut outcome.view {
                    view.attachments.push(harness_records::Attachment {
                        digest: file.digest.clone(),
                        media_type: "image/png".into(),
                        bytes: png.len() as u64,
                    });
                }
            }
            outcome
        } else {
            let class = Class::new(answer.status.word()).unwrap_or_else(|_| Class::fault());
            let mut outcome = refused(class);
            // A refusal's message may quote the page, so only a read-only
            // session's is shown, under that page's label.
            let text = match (&answer.message, locked) {
                (Some(message), false) => message.clone(),
                _ => format!("The host refused the operation: {}.", answer.status.word()),
            };
            outcome.view = Some(ModelView {
                text: vec![Span::Text(text)],
                ..Default::default()
            });
            outcome.label = Some(label);
            outcome
        };
        let received_at = call
            .observations
            .map(|run| run.now().0)
            .and_then(|ms| {
                time::OffsetDateTime::from_unix_timestamp_nanos(i128::from(ms) * 1_000_000).ok()
            })
            .and_then(|t| {
                t.format(&time::format_description::well_known::Rfc3339)
                    .ok()
            })
            .unwrap_or_default();
        outcome.origin = Some(harness_records::StatedOrigin {
            origin: harness_records::IngestSource::UrlFetch {
                url: page.url.clone(),
                redirects: Vec::new(),
                anonymous: false,
                final_url: page.url.clone(),
            },
            authenticated: None,
            received_at,
            value_digest: Digest::of(answer.text.as_deref().unwrap_or_default().as_bytes()),
        });
        outcome.raw = Some(Content::Inline(json!({
            "action": action, "get": get, "session": identity, "site": page.site,
            "sites": page.sites, "url": page.url, "tls": page.tls, "credentialed": locked,
            "text_bytes": text_bytes,
            "written": self.readings.marks(&identity).is_some_and(|marks| marks.written),
        })));
        Ok(outcome)
    }
}

impl Browsing {
    /// Sends the person's display each passage of `scope` that `answer`, a
    /// browsing run's answer to the person, cites as `[[passage-<id>]]`: once
    /// each, in the order first cited, and at most 50 (contract D, BD34).
    pub(crate) async fn cite(&self, scope: &str, answer: &str) {
        let Ok(channel) = self.channel(scope).await else {
            return;
        };
        if !channel.has("display") {
            return;
        }
        let mut cited: Vec<&str> = Vec::new();
        for reference in answer
            .split("[[")
            .skip(1)
            .filter_map(|rest| Some(rest.split_once("]]")?.0))
        {
            if cited.len() == run::PASSAGES || cited.contains(&reference) {
                continue;
            }
            let Some((passage, label)) = self.readings.cited(scope, reference) else {
                continue;
            };
            cited.push(reference);
            let text = |v: &Value| v.as_str().unwrap_or_default().to_owned();
            let mut f = wire::Fields::new();
            f.text(1, reference)
                .text(2, &text(&passage["site"]))
                .text(3, &text(&passage["text"]));
            if let Some(url) = passage["address"]["url"].as_str() {
                f.text(4, url);
            }
            let observed = &passage["observed"];
            if observed.is_object() {
                // The atom's fields in the order BD34 lists them. A field the
                // atom leaves out, as `secure` for a page not over TLS, reads
                // as null.
                let mut o = wire::Fields::new();
                o.text(1, &text(&observed["view"]))
                    .text(2, &text(&observed["viewDigest"]))
                    .text(3, &text(&observed["site"]))
                    .flag(4, observed["credentialed"] == true)
                    .flag(5, observed["secure"] == true)
                    .text(6, &text(&observed["observedAt"]))
                    .text(7, &text(&observed["harness"]["name"]));
                f.record(5, &o);
            }
            f.flag(6, passage["label_assumed"] == true);
            let mut confidentiality = Label::default();
            harness_loop::include_inputs(&mut confidentiality, &label);
            if let Some(label) = labels::encode(&confidentiality) {
                f.bytes(7, &label);
            }
            let _ = channel.send(message::ToHost::Passage(f.into_bytes())).await;
        }
    }
}

impl Provider for Browsing {
    fn selects_observation(&self, tool: &ToolName) -> bool {
        tool.as_str() == "browser_passage"
    }

    fn open<'a>(
        &'a self,
        opening: Opening<'a>,
    ) -> BoxFuture<'a, Result<Vec<DescribedTool>, Fault>> {
        Box::pin(async move {
            if !matches!(
                opening.profile.enforcement,
                EnforcementMode::EnforceExplicit | EnforcementMode::EnforceStrict
            ) {
                return Err(fault("Browsing requires an enforcing profile."));
            }
            let offered = tools::of(self.settings.role);
            if opening
                .entry
                .tools
                .iter()
                .any(|tool| !offered.contains(&tool.as_str()))
            {
                return Err(fault("A browsing role is offered only its own tools."));
            }
            let scope = match self.settings.role {
                Role::Job => Some(opening.session.as_str().to_owned()),
                Role::Run => opening.parent.map(|p| p.session.as_str().to_owned()),
                _ => None,
            };
            if let Some(scope) = scope {
                let scope = self.scope.get_or_init(|| scope).clone();
                self.list([labels::task(&self.person, &scope)]);
                if self.settings.role == Role::Run {
                    if let Some(parent) = opening.parent {
                        self.turn.get_or_init(|| parent.run.as_str().to_owned());
                    }
                    self.recall(&scope).await?;
                }
            }
            Ok(opening
                .entry
                .tools
                .iter()
                .filter_map(|tool| tools::descriptor_of(self.settings.role, tool))
                // A description is the provider's own text, which no page
                // or person wrote.
                .map(|descriptor| DescribedTool {
                    label: Some(Label::default()),
                    ..descriptor.into()
                })
                .collect())
        })
    }

    fn health(&self) -> BoxFuture<'_, Health> {
        Box::pin(async {
            Health {
                reachable: true,
                detail: None,
            }
        })
    }

    fn authority(&self) -> Option<String> {
        Some("Sessions of the person's browser host, through the row server.".into())
    }

    fn effect_of(&self, tool: &ToolName, input: &Value) -> EffectClass {
        let reads = matches!(
            input["action"].as_str(),
            Some("snapshot" | "get" | "screenshot" | "describe" | "wait")
        );
        match tool.as_str() {
            "browser_passage" => EffectClass::Read,
            "page" | "browse" if reads => EffectClass::Read,
            _ => EffectClass::External,
        }
    }

    fn invoke<'a>(&'a self, call: Call<'a>) -> BoxFuture<'a, Result<ToolOutcome, Fault>> {
        Box::pin(async move {
            match call.tool.as_str() {
                "browse" | "page" => self.read(call).await,
                "browser_passage" => passage::select(self, call),
                _ => Ok(refused(Class::invalid())),
            }
        })
    }

    fn consults(&self, tool: &ToolName) -> bool {
        matches!(
            tool.as_str(),
            "start_browsing"
                | "browser_sessions"
                | "browser_act"
                | "ask_agent"
                | "release_search"
                | "state_need"
        )
    }

    /// A message to the job's turn cancels the browsing run it works in,
    /// and the job's agent reads it with the start's outcome (AGENT-18).
    fn yields_to_messages(&self, tool: &ToolName) -> bool {
        tool.as_str() == "start_browsing"
    }

    /// The provider reaches the host of its chain's principal, whose
    /// browser it is, so a command another person gave is none of the
    /// person's, and no consent to act there (rule 7). It is text beside the
    /// person's words, which carries its own label (BD33).
    fn consult<'a>(
        &'a self,
        call: Call<'a>,
        returns: &'a [ChildReturn],
    ) -> BoxFuture<'a, Result<Consulted, Fault>> {
        Box::pin(async move {
            let commands: Vec<_> = call
                .commands
                .iter()
                .filter(|command| command.subject == self.person)
                .cloned()
                .collect();
            let beyond = harness_loop::Beyond {
                labeled: call.beyond.labeled || commands.len() < call.commands.len(),
                ..call.beyond
            };
            let call = Call {
                commands: &commands,
                beyond,
                ..call
            };
            run::consult(self, call, returns).await
        })
    }

    fn listed(&self) -> Vec<Atom> {
        self.listed.lock().unwrap().iter().cloned().collect()
    }

    fn outcome<'a>(&'a self, _: Call<'a>) -> BoxFuture<'a, Result<Option<ToolOutcome>, Fault>> {
        Box::pin(async { Ok(None) })
    }

    fn settled<'a>(&'a self, _: Call<'a>) -> BoxFuture<'a, Result<ToolOutcome, Fault>> {
        Box::pin(async { Err(fault("Browser calls never return pending.")) })
    }

    fn cancel<'a>(&'a self, _: &'a CallId) -> BoxFuture<'a, ()> {
        Box::pin(async {})
    }

    fn holds_beyond_process(&self) -> bool {
        self.settings.role == Role::Job
    }

    fn end(&self) -> BoxFuture<'_, ()> {
        Box::pin(async {
            // The scope is its job session's, and ends with it ("Browsing
            // scope"): the host ends its kept sessions and frees their names.
            if self.settings.role == Role::Job
                && let Some(scope) = self.scope.get()
                && let Ok(channel) = self.channel(scope).await
            {
                let _ = channel.send(message::ToHost::EndScope).await;
                self.readings.end(scope);
            }
        })
    }

    fn close(&self) -> BoxFuture<'_, ()> {
        Box::pin(async {
            // A read-only session ends with the run that opened it (rule 12).
            if self.settings.role == Role::Run
                && let Some(scope) = self.scope.get()
                && let Ok(channel) = self.channel(scope).await
            {
                let read_only: Vec<String> = self
                    .known
                    .lock()
                    .unwrap()
                    .iter()
                    .filter(|(_, k)| k.kind == Kind::ReadOnly)
                    .map(|(name, _)| name.clone())
                    .collect();
                for name in read_only {
                    channel
                        .perform(Some(&name), Operation::SessionClose, Sent::default())
                        .await;
                    self.readings.closed(&session_identity(scope, &name));
                }
            }
            self.channels.lock().await.clear();
        })
    }
}

/// Whether `operation` may put text into its session's page that its site
/// did not: a script, an input, or the person's own (BD34).
fn writes_into(operation: &Operation) -> bool {
    matches!(
        operation,
        Operation::Evaluate(_)
            | Operation::Fill { .. }
            | Operation::Type { .. }
            | Operation::Select { .. }
            | Operation::Press { .. }
            | Operation::Handoff(_)
    )
}

/// A referent naming the session `name` of the scope `scope`.
pub(crate) fn session_referent(scope: &str, name: &str, known: &Known, label: Label) -> Referent {
    Referent {
        identity: session_identity(scope, name),
        kind: tools::SESSION_KIND.into(),
        space: None,
        label: Some(label),
        shape: format!(
            "the {} session {name}{}",
            known.kind.word(),
            known
                .site
                .as_ref()
                .map(|site| format!(" at {site}"))
                .unwrap_or_default()
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_read_value_quotes_each_passage_it_names_with_its_label() {
        let readings = Readings::default();
        let mut label = Label::default();
        label
            .0
            .confidentiality
            .push(vec![Atom::User("did:peer:3alice".into())]);
        readings.passage("s", "passage-1", "Order 4471", &label, Value::Null);
        let (quoted, of) = readings.quoted(
            "s",
            &json!({"number": "passage-1", "other": "passage-2", "n": 3}),
        );
        assert_eq!(
            quoted,
            json!({"number": "Order 4471", "other": "passage-2", "n": 3})
        );
        assert_eq!(of, label);
    }
}
