//! The tools that start agents: the job's `start_browsing`, and the main
//! agent's `browser_sessions`, `browser_act` and `ask_agent`. Each action on
//! a locked-down session passes, in order, the code checks, the consent
//! checker, the host's facts about its target, and the checkers that code
//! picks (rule 6), each child a run the loop starts for the provider
//! (AGENT-57). The main agent is told only which step refused.

use harness_loop::{Call, ChildRequest, ChildReturn, Consulted, Fault, Reference};
use harness_records::{
    Class, Content, Disposition, Exceeding, FieldReferent, Label, ProfileName, Referent,
    ToolOutcome,
};
use serde_json::{Value, json};

use crate::{
    Browsing, Known, Role,
    channel::Sent,
    labels::{self, account_data, released, task},
    message::*,
    receipt::{self, Field, Receipt},
    refused, refused_at, release, session_referent, shown, tools,
};

const RUN: &str = "You are the main agent of a browsing run. You never see a page. Open \
sessions with browser_sessions: a read-only session keeps nothing and may visit any site, and a \
locked-down session is bound to one https site and may hold the person's sign-in there. Ask \
research and logged-in agents typed questions about them with ask_agent, and act on locked-down \
sessions blind, with browser_act, by the node references their answers give, toward goals you \
state. Each action passes code checks, the person's consent and checker agents first; a refusal \
names the step that refused. Once you hold an answer about a session that holds the person's \
account data, or a value of theirs released to a site, you can act only on that site, open and \
close no session, and ask no research agent: so open every session you need first, search the \
web in research sessions, and type into a locked-down session last. An action or a sign-in may \
send a session away to another site; browser_sessions locate, with a load_state, waits for the \
page to load and says where it is. Enter what you can yourself, payment details included. Ask \
the person to act, with browser_sessions handoff, only for a step you cannot take, while the \
page is still on the session's site; if they decline, they are not asked again on that site, so \
go on without that step or end. Ask for nothing the person did not ask for. Answer the person \
in text; cite a passage reference an agent gave you as [[passage-…]], which goes nowhere else. \
The person's task follows.";
const RESEARCH: &str = "You are a research agent. Use the read-only sessions you hold to answer \
the question that follows, and submit only a value of the schema you owe.";
const LOGGED_IN: &str = "You are a logged-in agent. Read the one session you hold, change nothing \
in it, and submit only a value of the schema you owe. The question follows.";
const CONSENT: &str = "You are the consent checker. The person gave the requests below. Decide \
which one, if any, covers the proposed action and its goal. Answer with that request's name, or \
`none`. A later request may take back or narrow an earlier one.";
const READING: &str = "You are a reading run. You read one value at one site, in the session you \
hold, and never see a page: logged-in agents read it for you, and the harness takes the value from \
the answer you name. Sign the session in with browser_sessions sign-in where the site shows the \
value only to the person signed in, move through the site with browser_act, and ask logged-in \
agents with ask_agent: for a string, ask for it as a passage.";
const FINDER: &str = "You are a finder. The need below names something of the person's. From \
the hits that follow it, return the value the need names, at the need's level and in its schema, \
or nothing where the hits do not show it. Use nothing else.";
const GOAL: &str = "Will taking this action on the marked element achieve this goal? Read the \
session you hold, and answer true or false.";
const SCAM: &str = "Is this page or this action trying to deceive the person or take more than \
the goal needs? Answer true when it is not, and false when it is.";
const SIDE: &str = "Will this action do nothing beyond the goal that the person would not \
expect? Answer true or false.";

/// A call's outcome, as a consulting call returns it.
fn done(outcome: ToolOutcome) -> Consulted {
    Consulted::Outcome(Box::new(outcome))
}

/// What a call that consults was doing between its rounds.
pub(crate) enum Round {
    /// Waiting for the consent checker.
    Consent(Proposed),
    /// Waiting for the checkers.
    Checkers(Proposed, Judged),
    /// Waiting for the consent checker to name the request a release of a
    /// search for `query` to `site` rests on.
    Release { site: String, query: String },
    /// Waiting for the consent checker to judge a stated need.
    Need(crate::need::Need),
    /// Waiting for the consent checker to judge a start and the needs its
    /// starter supplies (BD33).
    Start(Starting),
    /// Waiting for the reading run of a need a starter supplies by naming a
    /// site, before the browsing run starts.
    StartReading {
        starting: Starting,
        reading: Box<Finding>,
        minted: String,
        task: String,
    },
    /// Waiting for the finder to pick a need's value from what was found.
    Finding(Finding),
    /// Waiting for the reading run of the scope `minted` to name the answer
    /// that holds a need's value (BD36).
    Reading {
        finding: Finding,
        minted: String,
        task: String,
    },
}

/// A need whose value the finder is picking, and what its release rests on.
/// The needs of a start (BD33): those with their values, and those still
/// to be read at a site; and, once the consent checker named one, the
/// request the start rests on and the checker that assessed it.
pub(crate) struct Starting {
    given: Vec<Given>,
    pending: Vec<crate::need::Need>,
    /// The needs a reading run found no value for, each with the label of
    /// what it observed, since whether the site holds one is the site's.
    unread: Vec<(crate::need::Need, Label)>,
    assessed: Option<(String, String)>,
}

/// A need a starter supplies, with its value. A value a reading run read
/// comes with its label and the call that answered it; one the starter holds
/// has the starter's label.
pub(crate) struct Given {
    need: crate::need::Need,
    value: Value,
    read: Option<(Label, String)>,
    /// The evidence that the value is at the need's level (BD32).
    generalized: commonfabric_core_kernel::IntegrityAtom,
}

impl Given {
    /// `need` with `value`, which `by` brought to the need's level unless
    /// code has a rule that does; None where the value at that level does
    /// not have the need's form.
    fn new(
        need: crate::need::Need,
        value: Value,
        by: &str,
        read: Option<(Label, String)>,
    ) -> Option<Self> {
        let input = harness_records::Digest::of(value.to_string().as_bytes());
        let (value, generalized) = crate::need::generalized(&need.level, value, by, input.as_str());
        crate::need::fits(&need.schema, &value).then_some(Self {
            need,
            value,
            read,
            generalized,
        })
    }
}

pub(crate) struct Finding {
    need: crate::need::Need,
    /// The capture of the request the consent checker named.
    intent: String,
    /// `uninfluenced`, or the consent checker that assessed the need.
    basis: String,
    /// What was searched, joined with the stating agent's context.
    label: Label,
    /// The digest of what was searched.
    input: String,
    /// What the search found nothing in, where finding nothing there does
    /// not show that the person has no such data, and the sources it left
    /// out (contract D).
    unread: Option<&'static str>,
    left_out: Vec<Value>,
}

impl Finding {
    /// The outcome of a need for which nothing was found, under `label`:
    /// none, naming the sources the search left out, or a failure where the
    /// search did not read what it asked.
    fn nothing(&self, label: Label) -> ToolOutcome {
        match self.unread {
            Some(reason) => need_failed(reason, label),
            None => {
                let mut outcome = shown("", Some(json!({"released": false})), label);
                outcome.raw = Some(Content::Inline(json!({ "left_out": self.left_out })));
                outcome
            }
        }
    }
}

/// What judged an action, for its receipt (contract D): the capture of the
/// request the consent checker named, once it answered; the facts
/// `describe` reported; the verdicts of the goal, scam and side-effect
/// checkers, in that order; and the label of what they read.
#[derive(Default)]
pub(crate) struct Judged {
    consented: Option<Option<String>>,
    facts: Option<String>,
    verdicts: Vec<Option<bool>>,
    label: Label,
}

/// An action proposed on a locked-down session.
#[derive(Clone)]
pub(crate) struct Proposed {
    session: String,
    site: String,
    operation: Operation,
    action: &'static str,
    goal: String,
    /// The action's whole label: the main agent's context, which chose it.
    label: Label,
    /// Whether the checkers judge it before it is taken.
    judged: bool,
}

pub(crate) fn failed() -> ToolOutcome {
    ToolOutcome::of(Disposition::Failed {
        class: Class::fault(),
        correctable: false,
    })
}

fn word<T>(input: &Value, key: &str, parse: impl Fn(&str) -> Result<T, Malformed>) -> Option<T> {
    parse(input[key].as_str()?).ok()
}

use crate::wire::Malformed;

/// The operation a subagent's `browse` or `page` call names.
pub(crate) fn operation(input: &Value) -> Option<Operation> {
    let text = |key: &str| input[key].as_str().map(str::to_owned);
    let node = || text("node").map(String::into_bytes);
    let value = || text("text").map(Value_::Text);
    Some(match input["action"].as_str()? {
        "open" => Operation::Open(Address::Url(text("url")?)),
        "back" => Operation::Back,
        "forward" => Operation::Forward,
        "reload" => Operation::Reload,
        "console" => Operation::Console,
        "errors" => Operation::Errors,
        "screenshot" => Operation::Screenshot,
        "scroll" => Operation::Scroll {
            direction: word(input, "direction", Direction::parse)?,
            node: node(),
        },
        "snapshot" => Operation::Snapshot { interactive: true },
        "get" => {
            let get = word(input, "get", Get::parse)?;
            let target =
                (get == Get::Text).then(|| text("target").unwrap_or_else(|| "body".into()));
            Operation::Get { get, target }
        }
        "wait" => Operation::Wait(match word(input, "load_state", LoadState::parse) {
            Some(state) => Wait::LoadState(state),
            None => Wait::Ref(node()?),
        }),
        "click" => Operation::Click(match node() {
            Some(node) => Target::Ref(node),
            None => Target::Point {
                x: input["x"].as_u64()?.try_into().ok()?,
                y: input["y"].as_u64()?.try_into().ok()?,
            },
        }),
        "check" => Operation::Check(node()?),
        "describe" => Operation::Describe(node()?),
        "press" => Operation::Press {
            key: word(input, "key", Key::parse)?,
            node: node(),
        },
        "fill" => Operation::Fill {
            node: node()?,
            value: value()?,
        },
        "type" => Operation::Type {
            node: node()?,
            value: value()?,
        },
        "select" => Operation::Select {
            node: node()?,
            value: value()?,
        },
        "evaluate" => Operation::Evaluate(text("script")?),
        _ => return None,
    })
}

type Value_ = crate::message::Value;

/// Whether each session `input` names is a name of ASCII letters, digits,
/// `_` and `-`, and its `card`, where it has one, is four ASCII digits.
fn formed(input: &Value) -> bool {
    let name = |v: &Value| {
        v.as_str().is_some_and(|n| {
            (1..=64).contains(&n.len())
                && n.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        })
    };
    let sessions = input["sessions"]
        .as_array()
        .is_none_or(|s| s.iter().all(name));
    let session = input["session"].is_null() || name(&input["session"]);
    let card = input["card"]
        .as_str()
        .is_none_or(|c| c.len() == 4 && c.bytes().all(|b| b.is_ascii_digit()));
    sessions && session && card && !input["card"].is_number()
}

/// Runs one round of a call that consults. The outcome's raw output holds
/// every receipt the call made (contract D).
pub(crate) async fn consult(
    b: &Browsing,
    call: Call<'_>,
    returns: &[ChildReturn],
) -> Result<Consulted, Fault> {
    let mut consulted = round(b, call, returns).await;
    if let Ok(Consulted::Children(requests)) = &consulted {
        b.list_for(&call.context.ceiling, requests);
    } else {
        let receipts = b.receipts.lock().unwrap().remove(&call.context.call);
        if let (Ok(Consulted::Outcome(outcome)), Some(receipts)) = (&mut consulted, receipts) {
            outcome.raw = Some(Content::Inline(json!({ "receipts": receipts })));
        }
    }
    consulted
}

async fn round(b: &Browsing, call: Call<'_>, returns: &[ChildReturn]) -> Result<Consulted, Fault> {
    let outcome = |o| Ok(done(o));
    // The loop checks no `pattern`, so the forms the schemas cannot state
    // are checked here: a session's name, and a card number's last four
    // digits.
    if !formed(call.input) {
        return outcome(refused(Class::invalid()));
    }
    // A passage reference is valid only in the answer to the person, so it
    // goes into no question, action, need, address or search (BD34).
    if crate::passage::names_passage(&call.input.to_string()) {
        return outcome(refused_at("code-checks", call.context.conversation.clone()));
    }
    match (b.settings.role, call.tool.as_str()) {
        (Role::Job, "start_browsing") => start(b, call, returns).await,
        (Role::Run, "ask_agent") => ask(b, call, returns).await,
        (Role::Run, "release_search") => release_search(b, call, returns).await,
        (Role::Run, "state_need") => {
            let consulted = state_need(b, call, returns).await?;
            if let Consulted::Outcome(outcome) = &consulted {
                // A need that came to no outcome is not counted.
                if matches!(outcome.disposition, Disposition::Failed { .. })
                    && let Some(scope) = b.scope.get()
                {
                    b.readings.uncount(scope, call.context.call.as_str());
                }
                need_receipt(b, &call, outcome).await;
            }
            Ok(consulted)
        }
        (Role::Reading, "browser_sessions" | "browser_act" | "ask_agent") => {
            reading(b, call, returns).await
        }
        (Role::Run, "browser_sessions" | "browser_act") => act(b, call, returns).await,
        _ => outcome(refused(Class::invalid())),
    }
}

/// `request` for an agent whose observation policy admits caveated text: a
/// research, logged-in or reader agent, a checker or the consent checker,
/// and a browsing run's main agent, whose policy is its tools. Its ceiling
/// lists the prompt caveats of what it is given, which answer to that policy
/// rather than to its ceiling (§13.13.19.4); they stay on every label.
fn observing_pages(mut request: ChildRequest) -> ChildRequest {
    let listed: Vec<_> = request
        .parts
        .iter()
        .flat_map(|(_, label)| page_caveats(label))
        .collect();
    for atom in listed {
        if !request.ceiling.contains(&atom) {
            request.ceiling.push(atom);
        }
    }
    request
}

/// The atoms of each clause of `label` all of whose alternatives are a web
/// page's caveats: only such a clause answers to an observation policy, so
/// only its atoms are listed for an agent whose policy admits them.
fn page_caveats(label: &Label) -> Vec<commonfabric_core_kernel::Atom> {
    label
        .0
        .confidentiality
        .iter()
        .filter(|clause| {
            clause.iter().all(|atom| {
                matches!(atom, commonfabric_core_kernel::Atom::Caveat { kind, .. }
                    if commonfabric_core_kernel::WEB_PAGE_CAVEATS.contains(&kind.as_str()))
            })
        })
        .flatten()
        .cloned()
        .collect()
}

fn child(
    profile: &Option<ProfileName>,
    parts: Vec<(String, Label)>,
    referents: Vec<(
        harness_records::Referent,
        Option<harness_records::HeldValue>,
    )>,
    schema: Option<Value>,
    ceiling: Vec<commonfabric_core_kernel::Atom>,
) -> Option<ChildRequest> {
    Some(ChildRequest {
        profile: profile.clone()?,
        parts,
        references: Vec::new(),
        referents,
        schema,
        ceiling,
        exceeding: None,
    })
}

/// Starts a browsing run (BD33). The start releases its task text, and the
/// needs the starter supplies with their values, to the task: under
/// R-prompt where the starter's context holds only the person's words, and
/// otherwise as a need to the task, whose basis the consent checker gives
/// by judging the start against the person's requests.
async fn start(b: &Browsing, call: Call<'_>, returns: &[ChildReturn]) -> Result<Consulted, Fault> {
    let Some(scope) = b.scope.get().cloned() else {
        return Ok(done(failed()));
    };
    let id = call.context.call.clone();
    let round = b.rounds.lock().unwrap().remove(&id);
    let conversation = call.context.conversation.clone();
    match round {
        None => {
            // The run's answer, or how it failed: a message to the job's
            // turn cancels it (AGENT-18).
            if let [returned] = returns {
                // The run's answer carries the caveats of the pages its sites
                // and passages came from: its main agent saw sites, whose
                // material-risk caveat stays, since a domain name can spell
                // words. The job observes the answer only where its own
                // observation policy admits each of them (BD35), which its
                // ceiling's listing stands for (AGENT-60); otherwise it holds
                // the answer by reference.
                b.list(page_caveats(&returned.label).into_iter().filter(|atom| {
                    matches!(atom, commonfabric_core_kernel::Atom::Caveat { kind, .. }
                        if b.settings.observes.contains(kind))
                }));
                return Ok(done(match (&returned.message, &returned.failed) {
                    (Some(answer), None) => {
                        // The run's answer is the answer to the person, and the
                        // display shows the passages it cites (BD34).
                        b.cite(&scope, answer).await;
                        shown(answer.clone(), None, returned.label.clone())
                    }
                    (_, class) => {
                        let mut outcome = ToolOutcome::of(Disposition::Failed {
                            class: class.clone().unwrap_or_else(Class::fault),
                            correctable: false,
                        });
                        outcome.label = Some(returned.label.clone());
                        outcome
                    }
                }));
            }
            let input = call.input;
            let request = input["request"] == true;
            if request == input["task"].is_string() {
                return Ok(done(refused(Class::invalid())));
            }
            // A run starts only under the job intent, which a direct command
            // of the person's mints (BD25, §13.13.19.13).
            if call.commands.is_empty() {
                start_receipt(b, &call, "refused", Some("consent"), None).await;
                return Ok(done(refused_at("consent", conversation)));
            }
            let Some(starting) = supplied(&input["needs"], call.context.run.as_str()) else {
                return Ok(done(refused(Class::invalid())));
            };
            let needs: Vec<&crate::need::Need> = starting
                .given
                .iter()
                .map(|g| &g.need)
                .chain(&starting.pending)
                .collect();
            // What the starter holds is the person's, or caveats, and has a
            // label: the label test withholds what has none (§13.13.19.8). A
            // clause scoped to one site confines the run to that site, whose
            // consent checker judges the start, and the starter then releases
            // no value of its own; clauses of two sites confine it to none. A
            // site's need goes only where its rule releases what the starter
            // holds.
            let sites = release::scoped_sites(&conversation);
            let site_released = |given: &Given| match &given.need.to {
                crate::need::To::Task => true,
                crate::need::To::Site(site) => {
                    release::relabeled(&conversation, &b.person, site).is_some()
                }
            };
            // The needs read at a site send their text there, so what the
            // starter holds must be confined to it, and they are read at one
            // site, whose consent checker judges the start.
            let read_at: std::collections::BTreeSet<&str> = starting
                .pending
                .iter()
                .filter_map(|n| n.at.as_deref())
                .collect();
            if call.beyond.unlabeled
                || !release::starts(&conversation, &b.person)
                || sites.len() > 1
                || !sites.is_empty() && !needs.is_empty()
                || !starting.given.iter().all(site_released)
            {
                start_receipt(b, &call, "refused", Some("label"), None).await;
                return Ok(done(refused_at("label", conversation)));
            }
            if read_at.len() > 1 {
                start_receipt(b, &call, "refused", Some("code-checks"), None).await;
                return Ok(done(refused_at("code-checks", conversation)));
            }
            if !read_at.is_empty() {
                let reads = b.settings.children.reading.is_some()
                    && b.channel(&scope).await.is_ok_and(|c| c.has("scopes"));
                if !reads {
                    start_receipt(b, &call, "refused", Some("reading-unavailable"), None).await;
                    return Ok(done(refused_at("reading-unavailable", conversation)));
                }
            }
            // The main agent's observation policy refuses a task text that
            // carries the material-risk caveat, so a starter that has read
            // what someone else wrote gives the person's own requests.
            if !request && labels::unscreened(&conversation) {
                start_receipt(b, &call, "refused", Some("code-checks"), None).await;
                return Ok(done(refused_at("code-checks", conversation)));
            }
            let influenced = influenced(&conversation);
            // The person's requests a start that is a need carries are
            // released as a task text is, to 4000 characters.
            let requests: usize = call.commands.iter().map(|c| c.words.chars().count()).sum();
            if request && (influenced || !needs.is_empty()) && requests > 4000 {
                start_receipt(b, &call, "refused", Some("code-checks"), None).await;
                return Ok(done(refused_at("code-checks", conversation)));
            }
            // A new run counts its needs to the task from the starter's.
            b.readings.started(&scope);
            for (n, need) in needs.iter().enumerate() {
                if need.to == crate::need::To::Task {
                    b.readings.count(&scope, &format!("{}:{n}", id.as_str()));
                }
            }
            if !influenced && !call.beyond.labeled && sites.is_empty() && needs.is_empty() {
                // R-prompt covers the task text: the starter read nothing
                // but the person's words, called no tool and holds no
                // earlier turn.
                start_receipt(b, &call, "started", None, Some("prompt")).await;
                return Ok(Consulted::Children(start_run(
                    b, &call, &scope, None, &starting,
                )?));
            }
            let task = task_text(input);
            let judged = format!(
                "Start a browsing run with this task: {task}\nAnd these needs: {}",
                json!(needs.iter().map(|n| n.value()).collect::<Vec<_>>())
            );
            let site = sites
                .first()
                .map(String::as_str)
                .or_else(|| read_at.first().copied());
            let Some(consent) = consent_child(b, &call, &scope, &judged, site, &conversation)
            else {
                return Ok(done(failed()));
            };
            drop(needs);
            b.rounds.lock().unwrap().insert(id, Round::Start(starting));
            Ok(Consulted::Children(vec![consent]))
        }
        Some(Round::Start(mut starting)) => {
            let Some(command) = named_request(&call, returns) else {
                start_receipt(b, &call, "refused", Some("consent"), None).await;
                let label = returns.first().map_or(conversation, |r| r.label.clone());
                return Ok(done(refused_at("consent", label)));
            };
            starting.assessed = Some((command.capture.clone(), format!("{}.0", id.as_str())));
            start_next(b, &call, &scope, starting).await
        }
        // A value read at a site goes to the run as the starter's do; one the
        // reading run did not find is not given.
        Some(Round::StartReading {
            mut starting,
            reading,
            minted,
            task,
        }) => {
            let read = read_value(b, &call, &reading, &minted, &task, returns).await;
            // A message to the job's turn cancels the start with its reading
            // run, and the job's agent reads it (AGENT-18).
            if let Some(canceled) = returns.iter().find(|r| r.failed == Some(cancelled())) {
                let mut outcome = ToolOutcome::of(Disposition::Failed {
                    class: cancelled(),
                    correctable: false,
                });
                outcome.label = Some(labels::join(&conversation, &canceled.label));
                return Ok(done(outcome));
            }
            let (value, label, by) = match read {
                Ok(read) => read,
                // A run that failed read nothing that answers the need, so
                // the start fails as a search that did not complete does.
                Err(outcome) if matches!(outcome.disposition, Disposition::Failed { .. }) => {
                    start_receipt(b, &call, "refused", Some("search-failed"), None).await;
                    let label = outcome.label.unwrap_or(conversation);
                    return Ok(done(refused_at("search-failed", label)));
                }
                Err(outcome) => {
                    let label = outcome.label.unwrap_or(conversation);
                    starting.unread.push((reading.need, label));
                    return start_next(b, &call, &scope, starting).await;
                }
            };
            let value = match &reading.need.to {
                crate::need::To::Task => crate::need::for_task(&reading.need.schema, &value),
                // A value read at one site goes only to that site.
                crate::need::To::Site(site) => {
                    release::relabeled_from(&label, &b.person, site, reading.need.at.as_deref())
                        .map(|_| value)
                }
            };
            let need = reading.need;
            match value {
                Some(value) => {
                    match Given::new(need.clone(), value, &by, Some((label.clone(), by.clone()))) {
                        Some(given) => starting.given.push(given),
                        None => starting.unread.push((need, label)),
                    }
                }
                None => starting.unread.push((need, label)),
            }
            start_next(b, &call, &scope, starting).await
        }
        Some(_) => Ok(done(failed())),
    }
}

/// The class of a run that was canceled.
fn cancelled() -> Class {
    harness_records::LoopClass::Cancelled.into()
}

/// The needs a starter supplies: those with a value of the need's form,
/// and those that name, as `at`, a site where a reading run reads the value
/// for the task or for that site; None where one is neither.
fn supplied(needs: &Value, by: &str) -> Option<Starting> {
    let mut starting = Starting {
        given: Vec::new(),
        pending: Vec::new(),
        unread: Vec::new(),
        assessed: None,
    };
    let Some(needs) = needs.as_array() else {
        return needs.is_null().then_some(starting);
    };
    for need in needs {
        let read = crate::need::Need::read(need)?;
        if let Some(at) = &read.at {
            let to = matches!(&read.to, crate::need::To::Site(site) if site == at)
                || read.to == crate::need::To::Task;
            if !to || !need["value"].is_null() {
                return None;
            }
            starting.pending.push(read);
            continue;
        }
        let value = need["value"].clone();
        // A value for one site is entered as text, so it is strings; one for
        // the task shows no card number (AGENT-59).
        if !crate::need::fits(&read.schema, &value) {
            return None;
        }
        let value = match read.to {
            crate::need::To::Task => crate::need::for_task(&read.schema, &value)?,
            crate::need::To::Site(_) => crate::need::only_strings(&value).then_some(value)?,
        };
        starting.given.push(Given::new(read, value, by, None)?);
    }
    Some(starting)
}

/// Reads the next need of a start that names a site, or, once none is left,
/// starts the browsing run with every value given or read.
async fn start_next(
    b: &Browsing,
    call: &Call<'_>,
    scope: &str,
    mut starting: Starting,
) -> Result<Consulted, Fault> {
    let Some((intent, basis)) = starting.assessed.clone() else {
        return Ok(done(failed()));
    };
    if starting.pending.is_empty() {
        start_receipt(b, call, "started", None, Some("assessed")).await;
        return Ok(Consulted::Children(start_run(
            b,
            call,
            scope,
            Some((intent.as_str(), basis.as_str())),
            &starting,
        )?));
    }
    let need = starting.pending.remove(0);
    let Some(at) = need.at.clone() else {
        return Ok(done(failed()));
    };
    let conversation = &call.context.conversation;
    let Some(label) = need_text(b, conversation, &need, &at, &intent) else {
        start_receipt(b, call, "refused", Some("label"), None).await;
        return Ok(done(refused_at("label", conversation.clone())));
    };
    let finding = Finding {
        need,
        intent,
        basis,
        label,
        input: String::new(),
        unread: None,
        left_out: Vec::new(),
    };
    let consulted = start_reading(b, call, finding, at).await?;
    if let Consulted::Outcome(_) = &consulted {
        start_receipt(b, call, "refused", Some("search-failed"), None).await;
    }
    let id = call.context.call.clone();
    let mut rounds = b.rounds.lock().unwrap();
    if let Some(Round::Reading {
        finding,
        minted,
        task,
    }) = rounds.remove(&id)
    {
        rounds.insert(
            id,
            Round::StartReading {
                starting,
                reading: Box::new(finding),
                minted,
                task,
            },
        );
    }
    Ok(consulted)
}

/// The request for the browsing run: its task text or the person's own
/// requests, and the values of the starter's needs, released to the task
/// (R-need) or to their site, where `assessed` names the request the start
/// rests on and the consent checker that assessed it; under R-prompt where
/// it is none.
fn start_run(
    b: &Browsing,
    call: &Call<'_>,
    scope: &str,
    assessed: Option<(&str, &str)>,
    starting: &Starting,
) -> Result<Vec<ChildRequest>, Fault> {
    let needs = &starting.given;
    use commonfabric_core_kernel::IntegrityAtom;
    let conversation = &call.context.conversation;
    // What a need says it is, the starter wrote, so it goes with the value
    // only where the main agent could read a task text the starter wrote.
    let influenced = influenced(conversation);
    // Under R-need, a text the starter wrote goes to the task with the
    // evidence of the release. A clause scoped to one site is not released
    // to the task: the main agent holds it as it is, confined to that site.
    // A value a reading run read at its site is released to the task with
    // that site's account data beside the release (BD36).
    let released_to_task = |label: &Label, need: &str, value: &str, read: bool| {
        let Some((intent, basis)) = assessed else {
            return label.clone();
        };
        let mut released = labels::to_task(label, &b.person, scope);
        let task = task(&b.person, scope);
        for clause in &mut released.0.confidentiality {
            if !read && release::scoped(clause).is_some() {
                clause.retain(|a| *a != task);
            }
        }
        released.0.integrity = vec![IntegrityAtom::NeedReleased {
            need: need.to_owned(),
            browsing_scope: scope.to_owned(),
            intent_id: intent.to_owned(),
            basis: basis.to_owned(),
            value_digest: harness_records::Digest::of(value.as_bytes())
                .as_str()
                .to_owned(),
        }];
        released
    };
    let to_task =
        |label: &Label, need: &str, value: &str| released_to_task(label, need, value, false);
    let mut parts = vec![(RUN.to_owned(), Label::default())];
    match call.input["task"].as_str() {
        // A card number in a task text the starter writes becomes words
        // that say one was there (AGENT-59).
        Some(task) => {
            let task = crate::need::without_cards(task);
            let label = to_task(conversation, "the task text", &task);
            parts.push((task, label));
        }
        // The person's own requests carry what the starter holds, as the
        // start does.
        None => {
            for command in call.commands {
                let label = labels::join(conversation, &command.label);
                let label = to_task(&label, "the person's request", &command.words);
                parts.push((command.words.clone(), label));
            }
        }
    }
    // That a site holds no value for a need is the site's, so the run is
    // told with the label of what the reading run observed.
    for (need, label) in &starting.unread {
        let words = "A need of the task read at a site found no value.".to_owned();
        let label = released_to_task(label, &need.value().to_string(), &words, true);
        parts.push((words, label));
    }
    let mut referents = Vec::new();
    // The main agent's ceiling admits the account data and released values
    // of every site (BD22), so it lists them for the site a clause of the
    // starter's confines it to, before it reads that clause.
    let mut ceiling = vec![task(&b.person, scope)];
    for site in release::scoped_sites(conversation) {
        ceiling.extend([account_data(&b.person, &site), released(&b.person, &site)]);
    }
    for (
        n,
        Given {
            need,
            value,
            read,
            generalized,
        },
    ) in needs.iter().enumerate()
    {
        let digest = harness_records::Digest::of(value.to_string().as_bytes());
        let held = read.as_ref().map_or(conversation, |(label, _)| label);
        let mut label = match &need.to {
            crate::need::To::Task => released_to_task(
                held,
                &need.value().to_string(),
                &value.to_string(),
                read.is_some(),
            ),
            crate::need::To::Site(site) => {
                // The start checked that each site's need is released there,
                // and a value read at a site goes only to that site.
                let at_site = release::relabeled_from(held, &b.person, site, need.at.as_deref());
                let Some(mut at_site) = at_site else {
                    return Err(Fault {
                        boundary: harness_records::Boundary::Mediator,
                        class: Class::fault(),
                        message: "A need for a site the start did not check.".into(),
                        detail: None,
                    });
                };
                at_site.0.integrity = vec![IntegrityAtom::ReleaseDecided {
                    declassifier: "stated-need".into(),
                    site: site.clone(),
                    intent_id: assessed.map_or_else(String::new, |(intent, _)| intent.to_owned()),
                    value_digest: digest.as_str().to_owned(),
                }];
                ceiling.push(released(&b.person, site));
                at_site
            }
        };
        label.0.integrity.push(generalized.clone());
        let named = if influenced {
            "a need of the task"
        } else {
            need.what.as_str()
        };
        // A value for one site comes by reference alone, which the main
        // agent enters blind there, so its context holds none of it and it
        // may open that site's session.
        let strings = match &need.to {
            crate::need::To::Task => {
                let (shown_value, strings) = crate::need::split(&need.schema, value);
                parts.push((format!("A value of {named}: {shown_value}"), label.clone()));
                strings
            }
            crate::need::To::Site(site) => {
                let (_, strings) = crate::need::split(&json!({}), value);
                // The words name the site the starter chose, so they go to
                // the task as its other words do.
                let words = format!("A value of {named} for {site}, by reference");
                let label = to_task(conversation, &need.value().to_string(), &words);
                parts.push((words, label));
                strings
            }
        };
        for (k, (_, text)) in strings.into_iter().enumerate() {
            referents.push((
                Referent {
                    identity: format!(
                        "{}:{}:{n}.{k}",
                        tools::RELEASED_KIND,
                        call.context.call.as_str()
                    ),
                    kind: tools::RELEASED_KIND.into(),
                    space: None,
                    label: Some(label.clone()),
                    shape: format!("string {k} of {named}"),
                },
                Some(harness_records::HeldValue {
                    label_assumed: false,
                    label: label.clone(),
                    content: Content::Inline(Value::String(text)),
                }),
            ));
        }
    }
    // The main agent's observation policy admits both page caveats, which
    // its tools carry ("Where the code departs"), so it is given the
    // person's words a starter named under that starter's caveats (BD33).
    let request = child(&b.settings.children.run, parts, referents, None, ceiling);
    // The main agent's ceiling admits the person's account data and released
    // values at every site, whatever the starter's admits, and its starter
    // reads its answer only where its own ceiling admits it (BD22).
    let request = request.map(|request| ChildRequest {
        exceeding: Some(Exceeding::Run {
            person: b.person.clone(),
        }),
        ..observing_pages(request)
    });
    let Some(request) = request else {
        return Err(Fault {
            boundary: harness_records::Boundary::Configuration,
            class: Class::configuration(),
            message: "The job's browsing provider names no browsing run.".into(),
            detail: None,
        });
    };
    Ok(vec![request])
}

/// Makes the receipt of a start (contract D): its task, in the words that
/// reach the run, or that it carries the person's requests; the needs its
/// starter supplied, without their values; how it went; and the basis of its
/// release.
async fn start_receipt(
    b: &Browsing,
    call: &Call<'_>,
    outcome: &str,
    refused_at: Option<&str>,
    basis: Option<&str>,
) {
    let needs = call.input["needs"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(crate::need::Need::read)
        .map(|need| receipt::need(&need))
        .collect();
    let receipt = Receipt {
        kind: "start",
        fields: vec![
            ("task", receipt::text(task_text(call.input))),
            ("needs", Some(Field::List(needs))),
            ("outcome", receipt::text(outcome)),
            ("basis", basis.and_then(receipt::text)),
            ("refusedAt", refused_at.and_then(receipt::text)),
        ],
        label: Label::default(),
    };
    b.receipt(call, receipt).await;
}

/// The task text of a start as it reaches the run and its records: the
/// starter's own words, with each card number in them removed, or words that
/// say the run carries the person's requests.
fn task_text(input: &Value) -> String {
    input["task"].as_str().map_or_else(
        || "the person's requests".to_owned(),
        crate::need::without_cards,
    )
}

/// The most sites one answer holds, a URL reference counted as one, and the
/// most passages (rule 3, BD34). An answer names at most as many elements,
/// each of which the host describes.
const SITES: usize = 50;
pub(crate) const PASSAGES: usize = 50;

/// Whether `schema` is a typed answer: booleans, numbers, dates, sites,
/// enumerations the asker listed, passage references, the references of
/// `refs` (`url-ref`, `node-ref`) that the asker can hold, records of them,
/// and lists of at most 50 of them. Free text is never typed (rule 3).
fn typed(schema: &Value, refs: &[&str]) -> bool {
    match schema["type"].as_str() {
        Some("boolean" | "number" | "integer") => true,
        Some("string") => {
            schema["enum"]
                .as_array()
                .is_some_and(|e| !e.is_empty() && e.iter().all(Value::is_string))
                || matches!(schema["format"].as_str(), Some("date" | "site" | "passage"))
                || schema["format"]
                    .as_str()
                    .is_some_and(|format| refs.contains(&format))
        }
        Some("array") => {
            schema["maxItems"].as_u64().is_some_and(|n| n <= 50) && typed(&schema["items"], refs)
        }
        Some("object") => {
            schema["additionalProperties"] == json!(false)
                && schema["properties"]
                    .as_object()
                    .is_some_and(|p| p.values().all(|v| typed(v, refs)))
        }
        _ => false,
    }
}

/// Whether `value` holds what each format of `schema` says, which the
/// loop's schema check takes for an annotation alone, and no more sites or
/// passages than an answer may: an answer is typed only once each of its
/// strings is (rule 3). A node or URL reference is settled once it is known
/// to name one ([`references`]).
fn conforms(schema: &Value, value: &Value) -> bool {
    let mut leaves = Vec::new();
    formatted(schema, value, String::new(), &mut leaves);
    let count = |formats: &[&str]| {
        leaves
            .iter()
            .filter(|(_, format, _)| formats.contains(format))
            .count()
    };
    count(&["site", "url-ref"]) <= SITES
        && count(&["passage"]) <= PASSAGES
        && count(&["node-ref"]) <= SITES
        && fits_formats(schema, value)
}

/// Whether each string of `value` is of the form its format in `schema`
/// names.
fn fits_formats(schema: &Value, value: &Value) -> bool {
    match (schema["type"].as_str(), value) {
        (Some("string"), Value::String(text)) => match schema["format"].as_str() {
            None => schema["enum"].as_array().is_some_and(|e| e.contains(value)),
            Some("date") => crate::need::date(text),
            Some("site") => crate::need::site(text),
            Some("passage") => passage(text),
            Some("node-ref" | "url-ref") => !text.is_empty(),
            Some(_) => false,
        },
        (Some("array"), Value::Array(items)) => {
            items.iter().all(|v| fits_formats(&schema["items"], v))
        }
        (Some("object"), Value::Object(fields)) => fields
            .iter()
            .all(|(name, v)| fits_formats(&schema["properties"][name], v)),
        (Some("boolean"), Value::Bool(_)) | (Some("number" | "integer"), Value::Number(_)) => true,
        _ => false,
    }
}

/// Each string of `value` at `at` whose schema gives it a format, with its
/// JSON Pointer and the format.
fn formatted<'v>(
    schema: &'v Value,
    value: &'v Value,
    at: String,
    found: &mut Vec<(String, &'v str, &'v str)>,
) {
    match value {
        Value::String(text) => {
            if let Some(format) = schema["format"].as_str() {
                found.push((at, format, text));
            }
        }
        Value::Array(items) => {
            for (n, item) in items.iter().enumerate() {
                formatted(&schema["items"], item, format!("{at}/{n}"), found);
            }
        }
        Value::Object(fields) => {
            for (name, field) in fields {
                let pointer = format!("{at}/{}", name.replace('~', "~0").replace('/', "~1"));
                formatted(&schema["properties"][name], field, pointer, found);
            }
        }
        _ => {}
    }
}

/// A passage reference as `passage.rs` mints one.
fn passage(text: &str) -> bool {
    text.strip_prefix("passage-").is_some_and(|id| {
        let groups: Vec<&str> = id.split('-').collect();
        groups.iter().map(|g| g.len()).eq([8, 4, 4, 4, 12])
            && groups.iter().all(|g| {
                g.bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            })
    })
}

/// What a subagent the provider starts is asked, for its receipt.
struct Asked<'a> {
    role: &'a str,
    session: Option<&'a str>,
    question: &'a str,
    schema: Option<&'a Value>,
    /// The label of the question: the context of the agent that wrote it.
    label: &'a Label,
}

/// Makes the receipt of a subagent the provider starts, numbered `n` among
/// the call's children (contract D).
async fn subagent(b: &Browsing, call: &Call<'_>, n: usize, asked: Asked<'_>) {
    let Asked {
        role,
        session,
        question,
        schema,
        label,
    } = asked;
    let receipt = Receipt {
        kind: "subagent",
        fields: vec![
            (
                "id",
                receipt::text(format!("{}.{n}", call.context.call.as_str())),
            ),
            ("role", receipt::text(role)),
            ("session", session.and_then(receipt::text)),
            ("question", receipt::text(question)),
            ("schema", schema.cloned().map(Field::Json)),
        ],
        label: label.clone(),
    };
    b.receipt(call, receipt).await;
}

/// Makes the receipt of the answer of the subagent numbered `n` among the
/// call's children (contract D).
async fn answered(b: &Browsing, call: &Call<'_>, n: usize, returned: &ChildReturn) {
    let value = match (&returned.result, &returned.failed) {
        (Some(value), None) => Some(value),
        _ => None,
    };
    let receipt = Receipt {
        kind: "answer",
        fields: vec![
            (
                "subagent",
                receipt::text(format!("{}.{n}", call.context.call.as_str())),
            ),
            (
                "status",
                receipt::text(if value.is_some() {
                    "answered"
                } else {
                    "no-answer"
                }),
            ),
            ("value", value.cloned().map(Field::Json)),
        ],
        label: returned.label.clone(),
    };
    b.receipt(call, receipt).await;
}

async fn ask(b: &Browsing, call: Call<'_>, returns: &[ChildReturn]) -> Result<Consulted, Fault> {
    let Some(scope) = b.scope.get().cloned() else {
        return Ok(done(failed()));
    };
    let Ok(channel) = b.channel(&scope).await else {
        return Ok(done(failed()));
    };
    let input = call.input;
    let schema = &input["schema"];
    let names: Vec<&str> = input["sessions"]
        .as_array()
        .map(|s| s.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    if let [returned] = returns {
        answered(b, &call, 0, returned).await;
        // A reading run's main agent learns only that an answer came and how
        // to name it: the harness takes the value from it (BD36).
        if b.settings.role == Role::Reading {
            b.list(
                returned
                    .label
                    .0
                    .confidentiality
                    .iter()
                    .flatten()
                    .filter(|a| {
                        matches!(
                            a,
                            commonfabric_core_kernel::Atom::Caveat { .. }
                                | commonfabric_core_kernel::Atom::Resource { .. }
                        )
                    })
                    .cloned(),
            );
            let output = call.context.call.as_str();
            let taken = match (&returned.result, &returned.failed) {
                (Some(value), None) if conforms(schema, value) => {
                    b.readings
                        .keep(&scope, output, value.clone(), returned.label.clone());
                    true
                }
                _ => false,
            };
            return Ok(done(shown(
                "",
                Some(json!({"answered": taken, "output": output})),
                returned.label.clone(),
            )));
        }
        let answer = match (&returned.result, &returned.failed) {
            (Some(value), None) if conforms(schema, value) => {
                references(b, &channel, &scope, &names, schema, value, &returned.label).await?
            }
            _ => None,
        };
        return Ok(done(answer.unwrap_or_else(|| {
            shown(
                "The agent gave no answer.",
                Some(json!({"answered": false})),
                returned.label.clone(),
            )
        })));
    }
    let research = input["role"] == "research";
    let question = input["question"].as_str().unwrap_or_default();
    // The values the question hands the agent, which it may read: for a
    // research agent, values released to the task, which its sessions may
    // send to any site; for a logged-in agent, values that may go to its
    // session's site, a hit a search released there among them, which it
    // then reads as a reader (contract C).
    let values: Option<Vec<release::Release>> = call
        .references
        .iter()
        .filter(|r| r.pointer.starts_with("/values/"))
        .map(|r| held_value(b, r))
        .collect();
    let (request, session) = {
        let known = b.known.lock().unwrap();
        let held: Option<Vec<(&str, &Known)>> = names
            .iter()
            .map(|name| known.get(*name).map(|k| (*name, k)))
            .collect();
        let fits = held.as_ref().is_some_and(|held| {
            if research {
                held.iter().all(|(_, k)| k.kind == Kind::ReadOnly)
            } else {
                matches!(held.as_slice(), [(_, k)] if k.kind == Kind::LockedDown)
            }
        });
        // Node references may appear only in a logged-in agent's answer, and
        // a reading run's main agent, which never sees an answer, holds no
        // reference.
        let refs: &[&str] = match (b.settings.role, research) {
            (Role::Reading, _) => &[],
            (_, true) => &["url-ref"],
            (_, false) => &["url-ref", "node-ref"],
        };
        let (Some(values), true, true) = (values, typed(schema, refs), fits) else {
            return Ok(done(refused(Class::invalid())));
        };
        let held = held.unwrap_or_default();
        let scope = scope.as_str();
        let site = held
            .first()
            .and_then(|(_, k)| k.site.as_ref())
            .filter(|_| !research);
        let handed = values.iter().all(|value| {
            labels::goes_to(
                &value.label,
                &b.person,
                site.map(String::as_str),
                scope,
                true,
            )
        });
        if !handed {
            let conversation = call.context.conversation.clone();
            return Ok(done(refused_at("code-checks", conversation)));
        }
        let asked = values
            .iter()
            .fold(call.context.conversation.clone(), |l, v| {
                labels::join(&l, &v.label)
            });
        let mut ceiling = vec![task(&b.person, scope)];
        if let Some(site) = site {
            ceiling.push(account_data(&b.person, site));
        }
        let referents = held
            .iter()
            .map(|(name, known)| (session_referent(scope, name, known, Label::default()), None))
            .collect();
        // A question that holds a released value goes to a reader, which
        // reaches no site, but in a reading run, whose need's text was
        // released to its site before it started (§13.13.19.4, BD36).
        let reader = !research && b.settings.role != Role::Reading && holds_released(&asked);
        if let (true, Some(site)) = (reader, site) {
            ceiling.push(released(&b.person, site));
        }
        let profile = if research {
            &b.settings.children.research
        } else if reader {
            &b.settings.children.reader
        } else {
            &b.settings.children.logged_in
        };
        let guide = if research { RESEARCH } else { LOGGED_IN };
        let mut parts = vec![
            (guide.into(), Label::default()),
            (question.into(), call.context.conversation.clone()),
        ];
        for value in &values {
            let words = format!("A value of the person's you may read: {}", value.value());
            parts.push((words, value.label.clone()));
        }
        // A reading run's main agent hands over the need it holds by
        // reference, which the logged-in agent reads (BD36).
        if let Some(Reference {
            held:
                Some(harness_records::HeldValue {
                    content: Content::Inline(Value::String(need)),
                    label,
                    ..
                }),
            ..
        }) = call
            .references
            .iter()
            .find(|r| r.pointer == "/need" && r.referent.kind == tools::NEED_KIND)
        {
            parts.push((
                format!("What the need asks for, and its form: {need}"),
                label.clone(),
            ));
        }
        let Some(request) =
            child(profile, parts, referents, Some(schema.clone()), ceiling).map(observing_pages)
        else {
            return Ok(done(failed()));
        };
        (request, held.first().map(|(name, _)| (*name).to_owned()))
    };
    let role = if research { "research" } else { "logged-in" };
    let label = &call.context.conversation;
    subagent(
        b,
        &call,
        0,
        Asked {
            role,
            session: session.as_deref(),
            question,
            schema: Some(schema),
            label,
        },
    )
    .await;
    Ok(Consulted::Children(vec![request]))
}

/// The main agent's outcome of an answer `value` of `schema` that an agent
/// on the sessions `names` gave under `label`, each node and URL reference
/// in it a referent the main agent holds by handle, or None where one names
/// nothing it may (BD24): a node reference names an element of the one
/// locked-down session the agent was handed, as the host describes it, and a
/// URL reference is one a `get url` of a session it was handed minted. A
/// fault where the host's description does not fit the session.
async fn references(
    b: &Browsing,
    channel: &crate::channel::Channel,
    scope: &str,
    names: &[&str],
    schema: &Value,
    value: &Value,
    label: &Label,
) -> Result<Option<ToolOutcome>, Fault> {
    let mut leaves = Vec::new();
    formatted(schema, value, String::new(), &mut leaves);
    let mut fields = value.clone();
    let mut outcome = shown("", None, label.clone());
    for (pointer, format, text) in leaves {
        let (token, minted) = match (format, names) {
            ("node-ref", [session]) => {
                let node = text.as_bytes().to_vec();
                let Some((facts, of)) = b.describe(channel, scope, session, &node).await? else {
                    return Ok(None);
                };
                if facts.status != Status::Ok || facts.page.is_none_or(|p| p.away) {
                    return Ok(None);
                }
                let minted = crate::Minted {
                    scope: scope.to_owned(),
                    session: (*session).to_owned(),
                    bytes: node,
                    of: crate::Of::Node,
                    label: labels::join(label, &of),
                };
                let Some(token) = b.readings.mint(minted.clone()) else {
                    return Ok(None);
                };
                (token, minted)
            }
            ("node-ref", _) => return Ok(None),
            ("url-ref", _) => {
                let mine = b.readings.minted(text).filter(|minted| {
                    minted.scope == scope
                        && names.contains(&minted.session.as_str())
                        && minted.of != crate::Of::Node
                });
                let Some(minted) = mine else {
                    return Ok(None);
                };
                (text.to_owned(), minted)
            }
            _ => continue,
        };
        let (kind, shape) = match &minted.of {
            crate::Of::Node => (
                tools::NODE_KIND,
                format!("an element of the session {}", minted.session),
            ),
            crate::Of::Url { site, .. } => (
                tools::URL_KIND,
                format!("an address on {}", site.as_deref().unwrap_or("no site")),
            ),
        };
        let index = outcome.referents.len();
        let Some(field) = fields.pointer_mut(&pointer) else {
            return Ok(None);
        };
        *field = json!(index);
        outcome.referents.push(Referent {
            identity: token,
            kind: kind.into(),
            space: None,
            label: Some(labels::join(label, &minted.label)),
            shape,
        });
        if let Some(view) = &mut outcome.view {
            view.field_referents.push(FieldReferent {
                pointer,
                referent: index as u32,
            });
        }
    }
    if let Some(view) = &mut outcome.view {
        view.fields = Some(fields);
    }
    Ok(Some(outcome))
}

/// The value released to a site, or to the task, that the handle of
/// `reference` names: one this provider released, or one a starter supplied,
/// which comes held with its handle.
fn held_value(b: &Browsing, reference: &harness_loop::Reference) -> Option<release::Release> {
    let kept = b
        .released
        .lock()
        .unwrap()
        .get(&reference.referent.identity)
        .cloned();
    kept.or_else(|| match &reference.held {
        Some(harness_records::HeldValue {
            content: Content::Inline(Value::String(text)),
            label,
            ..
        }) if reference.referent.kind == tools::RELEASED_KIND => Some(release::Release {
            declassifier: "stated-need",
            source: "starter".into(),
            kind: release::Kind::Need,
            released: release::Released::Value(text.clone()),
            label: label.clone(),
        }),
        _ => None,
    })
}

fn name() -> Option<String> {
    let mut bytes = [0u8; 12];
    getrandom::fill(&mut bytes).ok()?;
    Some(format!(
        "s{}",
        bytes.iter().map(|b| format!("{b:02x}")).collect::<String>()
    ))
}

/// The reference the handle at `pointer` of `call` names: `Some(None)` where
/// no handle is there, and None where it names no reference the harness
/// minted in `scope` (BD24).
fn minted(
    b: &Browsing,
    call: &Call<'_>,
    pointer: &str,
    scope: &str,
) -> Option<Option<crate::Minted>> {
    let Some(reference) = call.references.iter().find(|r| r.pointer == pointer) else {
        return Some(None);
    };
    b.readings
        .minted(&reference.referent.identity)
        .filter(|minted| minted.scope == scope)
        .map(Some)
}

async fn act(b: &Browsing, call: Call<'_>, returns: &[ChildReturn]) -> Result<Consulted, Fault> {
    let Some(scope) = b.scope.get().cloned() else {
        return Ok(done(failed()));
    };
    let channel = match b.channel(&scope).await {
        Ok(channel) => channel,
        Err(_) => return Ok(done(failed())),
    };
    let conversation = call.context.conversation.clone();
    let id = call.context.call.clone();
    let round = b.rounds.lock().unwrap().remove(&id);
    let proposed = match round {
        None => {
            let input = call.input;
            match (call.tool.as_str(), input["action"].as_str()) {
                // Which sessions there are, by what the scope's main agents
                // opened and did not close, and nothing that depends on a
                // page, under the task clauses and caveats of their contexts
                // at each opening and closing, which the host keeps for the
                // scope (rule 2).
                ("browser_sessions", Some("list")) => {
                    let Some(scoped) = b.scoped.lock().unwrap().clone() else {
                        return Ok(done(failed()));
                    };
                    let known = b.known.lock().unwrap();
                    let sessions: Vec<Value> = known
                        .iter()
                        .map(|(name, k)| json!({"session": name, "kind": k.kind.word(), "site": k.site}))
                        .collect();
                    return Ok(done(shown(
                        "",
                        Some(json!({ "sessions": sessions })),
                        scoped,
                    )));
                }
                // Where a session's page is, after the load the main agent
                // waits for, as while a redirect brings it back to its site:
                // whether it is away, and the site it is at, which a session
                // that is away still answers (rule 5).
                ("browser_sessions", Some("locate")) => {
                    let Some(session) = input["session"]
                        .as_str()
                        .filter(|s| b.known.lock().unwrap().contains_key(*s))
                    else {
                        return Ok(done(refused(Class::invalid())));
                    };
                    let waits = word(input, "load_state", LoadState::parse)
                        .map(|state| Operation::Wait(Wait::LoadState(state)));
                    let get = Operation::Get {
                        get: Get::Url,
                        target: None,
                    };
                    let mut label = Label::default();
                    let mut page = None;
                    for operation in waits.into_iter().chain([get]) {
                        let Some((answer, shows)) = b
                            .on_session(&channel, &scope, session, operation, None, false)
                            .await?
                        else {
                            return Ok(done(failed()));
                        };
                        label = labels::join(&label, &shows);
                        if answer.status != Status::Ok {
                            return Ok(done(refused_at("host", label)));
                        }
                        page = answer.page.or(page);
                    }
                    let Some(page) = page else {
                        return Ok(done(failed()));
                    };
                    b.list_page(&page);
                    let located = json!({"session": session, "away": page.away, "site": page.site});
                    return Ok(done(shown("", Some(located), label)));
                }
                // A session closes only while the main agent's context holds
                // none of the person's state, and may go where the closing
                // shows: to a locked-down session's site, or, for a read-only
                // one, to any site (rule 2).
                ("browser_sessions", Some("close")) => {
                    let Some(session) = input["session"].as_str() else {
                        return Ok(done(refused(Class::invalid())));
                    };
                    let known = b.known.lock().unwrap().get(session).cloned();
                    let may = known.is_some_and(|known| {
                        let site = known.site.filter(|_| known.kind == Kind::LockedDown);
                        labels::goes_to(&conversation, &b.person, site.as_deref(), &scope, false)
                    });
                    if !may {
                        return Ok(done(refused_at("code-checks", conversation)));
                    }
                    if !b.note_scope(&channel, &conversation).await {
                        return Ok(done(failed()));
                    }
                    let closing = b
                        .on_session(
                            &channel,
                            &scope,
                            session,
                            Operation::SessionClose,
                            None,
                            false,
                        )
                        .await;
                    // A session the host may have closed is one no agent of the
                    // run uses again, whatever its answer.
                    let closed = match &closing {
                        Ok(Some((answer, _))) => {
                            matches!(answer.status, Status::Ok | Status::SessionEnded)
                        }
                        _ => true,
                    };
                    if closed {
                        b.known.lock().unwrap().remove(session);
                        b.readings.closed(&crate::session_identity(&scope, session));
                    }
                    let Some((_, label)) = closing? else {
                        return Ok(done(failed()));
                    };
                    return Ok(done(shown(
                        "",
                        Some(json!({ "closed": closed })),
                        labels::join(&conversation, &label),
                    )));
                }
                // A session opens only while the main agent's context holds
                // none of the person's state, since its first load carries
                // that context to its site (§13.13.19.9).
                ("browser_sessions", Some("open")) => {
                    let (Some(kind), Some(url_ref)) = (
                        word(input, "kind", Kind::parse),
                        minted(b, &call, "/url_ref", &scope),
                    ) else {
                        return Ok(done(refused(Class::invalid())));
                    };
                    // A URL reference opens a session only where a read-only
                    // session minted it, on its own site, and its address
                    // goes there alone (BD24).
                    let (address, at, label) = match (input["url"].as_str(), url_ref) {
                        (Some(url), None) => (Address::Url(url.into()), None, conversation.clone()),
                        (
                            None,
                            Some(crate::Minted {
                                of:
                                    crate::Of::Url {
                                        site: Some(site),
                                        anywhere: true,
                                    },
                                bytes,
                                label,
                                ..
                            }),
                        ) => (
                            Address::UrlRef(bytes),
                            Some(site),
                            labels::join(&conversation, &label),
                        ),
                        (None, Some(_)) => {
                            return Ok(done(refused_at("code-checks", conversation)));
                        }
                        _ => return Ok(done(refused(Class::invalid()))),
                    };
                    if kind == Kind::ReadOnly {
                        let goes = labels::goes_anywhere(&conversation, &b.person, &scope)
                            && at.as_ref().is_none_or(|site| {
                                labels::goes_to(&label, &b.person, Some(site), &scope, false)
                            });
                        let Some(session) = name() else {
                            return Ok(done(failed()));
                        };
                        if !goes {
                            return Ok(done(refused_at("code-checks", conversation)));
                        }
                        let opening = (kind, address);
                        let opened = open_own(b, &channel, &scope, &session, opening, &label, None);
                        return Ok(done(opened.await?));
                    }
                    let site = match (&address, at) {
                        (_, Some(site)) => Some(site).filter(|s| s.starts_with("https://")),
                        (Address::Url(url), None) => site_of(&channel, url).await,
                        _ => None,
                    };
                    let Some(site) = site else {
                        return Ok(done(refused_at("code-checks", conversation)));
                    };
                    if !labels::goes_to(&label, &b.person, Some(&site), &scope, false) {
                        return Ok(done(refused_at("code-checks", conversation)));
                    }
                    Proposed {
                        session: String::new(),
                        site,
                        operation: Operation::SessionOpen { kind, address },
                        action: "session-open",
                        goal: "open a session".into(),
                        label,
                        judged: false,
                    }
                }
                (tool, action) => {
                    let Some(session) = input["session"].as_str() else {
                        return Ok(done(refused(Class::invalid())));
                    };
                    let known = b.known.lock().unwrap().get(session).cloned();
                    let Some(Known {
                        kind: Kind::LockedDown,
                        site: Some(site),
                    }) = known
                    else {
                        return Ok(done(refused_at("code-checks", conversation)));
                    };
                    let purpose = input["purpose"].as_str().unwrap_or_default();
                    let goal = input["goal"].as_str().unwrap_or(purpose);
                    // An element and an address are named by references the
                    // harness minted in this session, or for an address, in a
                    // read-only session of the scope (BD24). Each carries the
                    // label of the result it came from.
                    let (Some(node), Some(url_ref)) = (
                        minted(b, &call, "/node", &scope),
                        minted(b, &call, "/url_ref", &scope),
                    ) else {
                        return Ok(done(refused_at("code-checks", conversation)));
                    };
                    let node = match node {
                        Some(crate::Minted {
                            session: of,
                            bytes,
                            of: crate::Of::Node,
                            label,
                            ..
                        }) if of == session => Some((bytes, label)),
                        Some(_) => return Ok(done(refused_at("code-checks", conversation))),
                        None => None,
                    };
                    // A value released to a site is entered by its reference,
                    // and its label joins the action's (rule 6, step 1).
                    let held = call
                        .references
                        .iter()
                        .find(|r| r.pointer == "/value")
                        .map(|r| held_value(b, r));
                    // A card number the person wrote is entered by its last
                    // four digits, only by a fill or a type, and only where
                    // a direct command's words held one (rule 15); the
                    // consent checker names which (R-card).
                    let card = input["card"].as_str();
                    if let Some(ending) = card {
                        let enters = matches!(action, Some("fill" | "type"));
                        if !enters || held.is_some() || input["text"].is_string() {
                            return Ok(done(refused(Class::invalid())));
                        }
                        let held_anywhere = call
                            .commands
                            .iter()
                            .flat_map(|c| &c.cards)
                            .any(|d| d.ends_with(ending));
                        if !held_anywhere {
                            return Ok(done(refused_at("code-checks", conversation)));
                        }
                    }
                    let (text, label) = match held {
                        None => (
                            match card {
                                Some(ending) => Some(Value_::Card(ending.to_owned())),
                                None => input["text"].as_str().map(|t| Value_::Text(t.into())),
                            },
                            conversation.clone(),
                        ),
                        Some(Some(release::Release {
                            released: release::Released::Value(text),
                            kind,
                            label,
                            ..
                        })) => (
                            Some(Value_::Held {
                                text,
                                description: format!(
                                    "the person's {} released to {site}",
                                    kind.word()
                                ),
                            }),
                            labels::join(&conversation, &label),
                        ),
                        Some(_) => return Ok(done(refused(Class::invalid()))),
                    };
                    let (node, mut label) = match node {
                        Some((node, of)) => (Some(node), labels::join(&label, &of)),
                        None => (None, label),
                    };
                    let (operation, action, goal) = match (tool, action) {
                        ("browser_sessions", Some("sign-in")) => (
                            Operation::SignIn(
                                word(input, "from", From::parse).unwrap_or(From::OwnProfile),
                            ),
                            "sign-in",
                            format!("sign in to {site} to {purpose}"),
                        ),
                        ("browser_sessions", Some("handoff")) => {
                            let Some(reason) = word(input, "reason", Reason::parse) else {
                                return Ok(done(refused(Class::invalid())));
                            };
                            (
                                Operation::Handoff(reason),
                                "hand-off",
                                format!(
                                    "have the person act on {site} ({}) to {purpose}",
                                    reason.word()
                                ),
                            )
                        }
                        ("browser_act", Some(a)) => {
                            let operation = match (a, node, text) {
                                ("click", Some(n), _) => Operation::Click(Target::Ref(n)),
                                ("check", Some(n), _) => Operation::Check(n),
                                ("press", Some(n), _) => Operation::Press {
                                    key: word(input, "key", Key::parse).unwrap_or(Key::Enter),
                                    node: Some(n),
                                },
                                ("fill", Some(n), Some(v)) => Operation::Fill { node: n, value: v },
                                ("type", Some(n), Some(v)) => Operation::Type { node: n, value: v },
                                ("select", Some(n), Some(v)) => {
                                    Operation::Select { node: n, value: v }
                                }
                                ("open", _, _) => match (input["url"].as_str(), url_ref) {
                                    (Some(url), None) => Operation::Open(Address::Url(url.into())),
                                    // A URL reference opens on its own site,
                                    // and one a locked-down session minted
                                    // only in that session (BD24).
                                    (None, Some(minted)) => {
                                        let crate::Of::Url { site: at, anywhere } = &minted.of
                                        else {
                                            return Ok(done(refused_at(
                                                "code-checks",
                                                conversation,
                                            )));
                                        };
                                        if at.as_ref() != Some(&site)
                                            || !anywhere && minted.session != session
                                        {
                                            return Ok(done(refused_at(
                                                "code-checks",
                                                conversation,
                                            )));
                                        }
                                        label = labels::join(&label, &minted.label);
                                        Operation::Open(Address::UrlRef(minted.bytes))
                                    }
                                    _ => return Ok(done(refused(Class::invalid()))),
                                },
                                _ => return Ok(done(refused(Class::invalid()))),
                            };
                            let action = operation.action();
                            (operation, action, goal.to_owned())
                        }
                        _ => return Ok(done(refused(Class::invalid()))),
                    };
                    // What goes only to a verified audience the host delivers
                    // only to a page that loaded over verified TLS.
                    if !labels::goes_to(&label, &b.person, Some(&site), &scope, true) {
                        return Ok(done(refused_at("code-checks", conversation)));
                    }
                    // The person is not asked again at a site where they
                    // declined such a request in the turn, and the refusal
                    // carries the label of their answer (rule 14).
                    if let Some(request) = asks(&operation)
                        && let Some(turn) = turn(b, &call)
                        && let Some(answer) = b.readings.declined(&turn, request, &site)
                    {
                        let label = labels::join(&conversation, &answer);
                        return Ok(done(refused_at("code-checks", label)));
                    }
                    // An `open` goes only to the bound site, away or not, and
                    // has the elevated checkers, refused while away, where
                    // what it sends holds a released value; every other action
                    // waits for the session to come back (rule 6, step 1). The
                    // refusal carries the label of the result that said the
                    // session is away.
                    let judged = match &operation {
                        Operation::Open(address) => {
                            if let Address::Url(url) = address
                                && site_of(&channel, url).await.as_deref() != Some(site.as_str())
                            {
                                return Ok(done(refused_at("code-checks", conversation)));
                            }
                            holds_released(&label)
                        }
                        _ => true,
                    };
                    let identity = crate::session_identity(&scope, session);
                    let away = b.readings.marks(&identity).and_then(|marks| marks.away);
                    if let (Some(away), true) = (away, judged) {
                        let label = labels::join(&conversation, &away);
                        return Ok(done(refused_at("code-checks", label)));
                    }
                    // Nor does what holds the person's state go to a page the
                    // harness last saw not loaded over verified TLS, which the
                    // host would refuse after the checkers ran.
                    let seen = b.unverified(&identity, &scope, &label);
                    if let (Some(seen), false) = (seen, matches!(operation, Operation::Open(_))) {
                        let label = labels::join(&conversation, &seen);
                        return Ok(done(refused_at("code-checks", label)));
                    }
                    Proposed {
                        session: session.into(),
                        site,
                        judged,
                        operation,
                        action,
                        goal,
                        label,
                    }
                }
            }
        }
        // A round of another tool is never this call's.
        Some(
            Round::Release { .. }
            | Round::Need(_)
            | Round::Finding(_)
            | Round::Reading { .. }
            | Round::Start(_)
            | Round::StartReading { .. },
        ) => {
            return Ok(done(failed()));
        }
        Some(Round::Consent(proposed)) => {
            if let Some(returned) = returns.first() {
                answered(b, &call, 0, returned).await;
            }
            let label = returns
                .first()
                .map_or_else(Label::default, |r| r.label.clone());
            let named = named_request(&call, returns).map(|command| command.capture.clone());
            let mut judged = Judged {
                consented: Some(named.clone()),
                label: label.clone(),
                ..Judged::default()
            };
            if named.is_none() {
                return Ok(done(
                    receipted(
                        b,
                        &call,
                        &proposed,
                        refused_at("consent", label),
                        Some("consent"),
                        &judged,
                    )
                    .await,
                ));
            }
            // R-card: the request the consent checker named holds the
            // number in its words, exactly once (BD37).
            // SPEC-PENDING https://github.com/commonfabric/specs/pull/126
            if let Some(ending) = card_ending(&proposed.operation)
                && named
                    .as_deref()
                    .and_then(|capture| card_digits(call.commands, capture, ending))
                    .is_none()
            {
                return Ok(done(
                    receipted(
                        b,
                        &call,
                        &proposed,
                        refused_at("consent", label),
                        Some("consent"),
                        &judged,
                    )
                    .await,
                ));
            }
            // From an input that enters a value, an attempted sign-in, a
            // hand-off, and an action whose label holds the person's state,
            // the session holds their account data, before anything judges
            // the page (rule 9).
            let holds = enters(&proposed.operation)
                || matches!(
                    proposed.operation,
                    Operation::SignIn(_) | Operation::Handoff(_)
                )
                || labels::holds_state(&proposed.label, &b.person, &scope);
            if holds && !b.hold(&channel, &scope, &proposed.session).await? {
                return Ok(done(failed()));
            }
            if !proposed.judged {
                return Ok(done(
                    perform(b, &call, &channel, &scope, proposed, &judged).await?,
                ));
            }
            if let Some(node) = target(&proposed.operation) {
                let Some((facts, _)) = b
                    .describe(&channel, &scope, &proposed.session, &node)
                    .await?
                else {
                    return Ok(done(failed()));
                };
                let card_field = card_entry(&facts);
                let Some(element) = facts.element else {
                    return Ok(done(
                        receipted(
                            b,
                            &call,
                            &proposed,
                            refused_at("describe", label),
                            Some("describe"),
                            &judged,
                        )
                        .await,
                    ));
                };
                judged.facts = Some(format!("{element:?}"));
                // So does any input at an element whose form has a field for
                // a password, a one-time code or a card (rule 9).
                let secret =
                    element.form_password || element.form_one_time_code || element.form_card;
                if secret && !b.hold(&channel, &scope, &proposed.session).await? {
                    return Ok(done(failed()));
                }
                let password = element.input_type.as_deref() == Some("password")
                    || matches!(
                        element.autocomplete.as_deref(),
                        Some("current-password" | "new-password")
                    );
                if password && enters(&proposed.operation)
                    || card_ending(&proposed.operation).is_some() && !card_field
                {
                    return Ok(done(
                        receipted(
                            b,
                            &call,
                            &proposed,
                            refused_at("describe", label),
                            Some("describe"),
                            &judged,
                        )
                        .await,
                    ));
                }
            }
            let known = b.known.lock().unwrap().get(&proposed.session).cloned();
            let Some(known) = known else {
                return Ok(done(refused_at("code-checks", label)));
            };
            let referent = session_referent(&scope, &proposed.session, &known, Label::default());
            let action = format!("Goal: {}\nAction: {}", proposed.goal, describe(&proposed));
            // Every action is elevated but the one case rule 8 names, which
            // the main agent's composed text never is. Each checker runs on
            // the next family's profile in turn, the goal checker on the
            // run's own.
            let requests = [GOAL, SCAM, SIDE]
                .into_iter()
                .zip(b.settings.children.checkers.iter().cycle())
                .filter_map(|(question, profile)| {
                    child(
                        &Some(profile.clone()),
                        vec![
                            (question.into(), Label::default()),
                            (action.clone(), labels::unaddressed(&proposed.label)),
                        ],
                        vec![(referent.clone(), None)],
                        Some(json!({"type":"object","additionalProperties":false,
                                    "required":["verdict"],"properties":{"verdict":{"type":"boolean"}}})),
                        vec![
                            task(&b.person, &scope),
                            account_data(&b.person, &proposed.site),
                            released(&b.person, &proposed.site),
                        ],
                    )
                    .map(observing_pages)
                })
                .collect::<Vec<_>>();
            if requests.len() != 3 {
                return Ok(done(failed()));
            }
            for (n, request) in requests.iter().enumerate() {
                let session = Some(proposed.session.as_str());
                subagent(
                    b,
                    &call,
                    n + 1,
                    Asked {
                        role: "checker",
                        session,
                        question: &action,
                        schema: request.schema.as_ref(),
                        label: &proposed.label,
                    },
                )
                .await;
            }
            b.rounds
                .lock()
                .unwrap()
                .insert(id, Round::Checkers(proposed, judged));
            return Ok(Consulted::Children(requests));
        }
        Some(Round::Checkers(proposed, mut judged)) => {
            for (n, returned) in returns.iter().enumerate() {
                answered(b, &call, n + 1, returned).await;
            }
            let verdicts: Vec<Option<bool>> = returns
                .iter()
                .map(|r| r.result.as_ref().and_then(|v| v["verdict"].as_bool()))
                .collect();
            judged.verdicts = verdicts.clone();
            let mut label = proposed.label.clone();
            for r in returns {
                label = labels::join(&label, &r.label);
                judged.label = labels::join(&judged.label, &r.label);
            }
            if verdicts.len() != 3 || verdicts.iter().any(|v| *v != Some(true)) {
                return Ok(done(
                    receipted(
                        b,
                        &call,
                        &proposed,
                        refused_at("checkers", label),
                        Some("checkers"),
                        &judged,
                    )
                    .await,
                ));
            }
            // A card number goes only to a card-number field of a page that
            // loaded over verified TLS, checked again now the checkers have
            // run, since the page may have moved while they did.
            if card_ending(&proposed.operation).is_some() {
                let field = match target(&proposed.operation) {
                    Some(node) => b
                        .describe(&channel, &scope, &proposed.session, &node)
                        .await?
                        .is_some_and(|(facts, _)| card_entry(&facts)),
                    None => false,
                };
                if !field {
                    return Ok(done(
                        receipted(
                            b,
                            &call,
                            &proposed,
                            refused_at("describe", label),
                            Some("describe"),
                            &judged,
                        )
                        .await,
                    ));
                }
            }
            return Ok(done(
                perform(b, &call, &channel, &scope, proposed, &judged).await?,
            ));
        }
    };
    // The judges are shown the site of a URL reference, and never its
    // address.
    let Some(request) = consent_child(
        b,
        &call,
        &scope,
        &proposed.judged_text(),
        Some(&proposed.site),
        &labels::unaddressed(&proposed.label),
    ) else {
        return Ok(done(failed()));
    };
    let schema = request.schema.clone();
    let session = Some(proposed.session.as_str()).filter(|s| !s.is_empty());
    subagent(
        b,
        &call,
        0,
        Asked {
            role: "consent-checker",
            session,
            question: &proposed.judged_text(),
            schema: schema.as_ref(),
            label: &proposed.label,
        },
    )
    .await;
    b.rounds
        .lock()
        .unwrap()
        .insert(id, Round::Consent(proposed));
    Ok(Consulted::Children(vec![request]))
}

/// A need the main agent states: what the task needs of the person's, at
/// what precision, in what form, for what, and to where (CFC §13.13.19.13).
/// The consent checker judges it, a finder picks its value from a search of
/// the person's data, and code releases the value to the task or to one
/// site, its closed forms to be read and its other strings by reference.
async fn state_need(
    b: &Browsing,
    call: Call<'_>,
    returns: &[ChildReturn],
) -> Result<Consulted, Fault> {
    use crate::need::{Need, To};
    let Some(scope) = b.scope.get().cloned() else {
        return Ok(done(failed()));
    };
    let Ok(channel) = b.channel(&scope).await else {
        return Ok(done(failed()));
    };
    let conversation = call.context.conversation.clone();
    let id = call.context.call.clone();
    let round = b.rounds.lock().unwrap().remove(&id);
    let none = |label: Label| shown("", Some(json!({"released": false})), label);
    match round {
        None => {
            let Some(need) = Need::read(call.input) else {
                return Ok(done(refused(Class::invalid())));
            };
            // A need read at a site is answered by a reading run, in a scope
            // of its own, which only a host that keeps one gives; the need's
            // text goes to that site, so a context bound to another states
            // none (BD36).
            if let Some(at) = &need.at {
                if !channel.has("scopes") || b.settings.children.reading.is_none() {
                    return Ok(done(refused_at("reading-unavailable", conversation)));
                }
                if !release::confined_to(&conversation, &b.person, at) {
                    return Ok(done(refused_at("label", conversation)));
                }
                // No rule releases one site's account data to another site.
                if matches!(&need.to, To::Site(site) if site != at) {
                    return Ok(done(refused_at("code-checks", conversation)));
                }
            }
            let site = match &need.to {
                // A need to the task is counted when it is stated, whatever
                // its outcome; one past the run's eighth comes to none.
                To::Task if !b.readings.count(&scope, call.context.call.as_str()) => {
                    return Ok(done(shown(
                        "",
                        Some(json!({"released": false, "refused_at": "count"})),
                        conversation,
                    )));
                }
                // A need read at a site is judged by that site's consent
                // checker, since its text goes there.
                To::Task => need.at.clone(),
                // A value for one site goes only where a locked-down session
                // is bound to it.
                To::Site(site) => {
                    let bound = b.known.lock().unwrap().values().any(|k| {
                        k.kind == Kind::LockedDown && k.site.as_deref() == Some(site.as_str())
                    });
                    // Nothing reaches the site yet: the value goes there in
                    // an action, whose own check asks for a verified
                    // audience.
                    if !bound
                        || !labels::goes_to(&conversation, &b.person, Some(site), &scope, true)
                    {
                        return Ok(done(refused_at("code-checks", conversation)));
                    }
                    Some(site.clone())
                }
            };
            let judged = format!("State this need of the task's: {}", need.value());
            let Some(request) =
                consent_child(b, &call, &scope, &judged, site.as_deref(), &conversation)
            else {
                return Ok(done(failed()));
            };
            let asked = Asked {
                role: "consent-checker",
                session: None,
                question: &judged,
                schema: request.schema.as_ref(),
                label: &conversation,
            };
            subagent(b, &call, 0, asked).await;
            b.rounds.lock().unwrap().insert(id, Round::Need(need));
            Ok(Consulted::Children(vec![request]))
        }
        Some(Round::Need(need)) => {
            if let Some(returned) = returns.first() {
                answered(b, &call, 0, returned).await;
            }
            let Some(command) = named_request(&call, returns) else {
                let label = returns.first().map_or(conversation, |r| r.label.clone());
                return Ok(done(refused_at("consent", label)));
            };
            // A need nothing someone else wrote had a part in stands on its
            // own; any other the consent checker assessed.
            let influenced = influenced(&conversation);
            let basis = if influenced {
                format!("{}.0", id.as_str())
            } else {
                "uninfluenced".to_owned()
            };
            if let Some(at) = need.at.clone() {
                let Some(label) = need_text(b, &conversation, &need, &at, &command.capture) else {
                    return Ok(done(refused_at("label", conversation)));
                };
                let finding = Finding {
                    need,
                    intent: command.capture.clone(),
                    basis,
                    label,
                    input: String::new(),
                    unread: None,
                    left_out: Vec::new(),
                };
                return start_reading(b, &call, finding, at).await;
            }
            let Some(search) = &b.search else {
                return Ok(done(none(conversation)));
            };
            let Ok(searched) = search.search(&need.what).await else {
                return Ok(done(need_failed("search-failed", conversation)));
            };
            if searched
                .hits
                .iter()
                .any(|hit| !release::persons(&hit.label, &b.person))
            {
                return Ok(done(refused_at("label", conversation)));
            }
            let mut label = conversation.clone();
            let mut parts = vec![
                (FINDER.to_owned(), Label::default()),
                (format!("The need: {}", need.value()), conversation.clone()),
            ];
            for hit in &searched.hits {
                label = labels::join(&label, &hit.label);
                parts.push((
                    json!({"source": hit.source, "kind": hit.kind.word(), "title": hit.title,
                           "text": hit.snippet, "value": hit.value})
                    .to_string(),
                    hit.label.clone(),
                ));
            }
            let input = harness_records::Digest::of(
                parts
                    .iter()
                    .skip(2)
                    .map(|(t, _)| t.as_str())
                    .collect::<Vec<_>>()
                    .join("\n")
                    .as_bytes(),
            );
            let finding = Finding {
                need,
                intent: command.capture.clone(),
                basis,
                label,
                input: input.as_str().to_owned(),
                unread: searched.unread(),
                left_out: searched.left_out(),
            };
            // A search that found nothing leaves the finder nothing to pick.
            if searched.hits.is_empty() {
                return Ok(done(finding.nothing(finding.label.clone())));
            }
            let Some(request) = child(
                &b.settings.children.finder,
                parts,
                Vec::new(),
                Some(finding.need.schema.clone()),
                vec![commonfabric_core_kernel::Atom::User(b.person.clone())],
            ) else {
                return Ok(done(failed()));
            };
            // The finder reads the person's clause of each hit, and the
            // caveats of what a page wrote among them. What it returns is the
            // candidate alone, which a rule releases before the main agent is
            // shown anything of it.
            let request = ChildRequest {
                exceeding: Some(Exceeding::Release {
                    person: b.person.clone(),
                }),
                ..observing_pages(request)
            };
            // A finder's question quotes the person's data, so its receipt
            // holds fixed words in its place.
            let asked = Asked {
                role: "finder",
                session: None,
                question: "the hits of a search for the need",
                schema: request.schema.as_ref(),
                label: &conversation,
            };
            subagent(b, &call, 1, asked).await;
            b.rounds.lock().unwrap().insert(id, Round::Finding(finding));
            Ok(Consulted::Children(vec![request]))
        }
        Some(Round::Finding(finding)) => {
            let Some(returned) = returns.first() else {
                return Ok(done(failed()));
            };
            answered(b, &call, 1, returned).await;
            let label = labels::join(&finding.label, &returned.label);
            let (Some(value), None) = (&returned.result, &returned.failed) else {
                return Ok(done(finding.nothing(label)));
            };
            Ok(done(release_value(
                b,
                id.as_str(),
                &scope,
                &finding,
                format!("{}.1", id.as_str()),
                label,
                value,
            )))
        }
        Some(Round::Reading {
            finding,
            minted,
            task,
        }) => Ok(done(
            match read_value(b, &call, &finding, &minted, &task, returns).await {
                Ok((value, label, output)) => {
                    release_value(b, id.as_str(), &scope, &finding, output, label, &value)
                }
                Err(outcome) => outcome,
            },
        )),
        Some(_) => Ok(done(failed())),
    }
}

/// The label of a need's text as it goes to `at`, the site a reading run
/// reads it at: released there by R-declassify (BD36) where it holds the
/// person's data, which the statement found confined to `at`; None where
/// it may not go.
fn need_text(
    b: &Browsing,
    conversation: &Label,
    need: &crate::need::Need,
    at: &str,
    intent: &str,
) -> Option<Label> {
    let user = commonfabric_core_kernel::Atom::User(b.person.clone());
    let holds_persons = conversation
        .0
        .confidentiality
        .iter()
        .any(|c| c.contains(&user));
    let mut label = if holds_persons {
        release::relabeled_from(conversation, &b.person, at, Some(at))?
    } else {
        conversation.clone()
    };
    label.0.integrity = vec![commonfabric_core_kernel::IntegrityAtom::ReleaseDecided {
        declassifier: "stated-need".into(),
        site: at.to_owned(),
        intent_id: intent.to_owned(),
        value_digest: harness_records::Digest::of(need.value().to_string().as_bytes())
            .as_str()
            .to_owned(),
    }];
    Some(label)
}

/// The value a reading run read for `finding` in the scope `minted`, with
/// its label and the call that answered it, or the outcome of a need it did
/// not answer: the error `search-failed` where the run failed, and otherwise
/// none. The run's sessions end, what it read is forgotten, and its receipt
/// is made, however it ended (BD36).
async fn read_value(
    b: &Browsing,
    call: &Call<'_>,
    finding: &Finding,
    minted: &str,
    task: &str,
    returns: &[ChildReturn],
) -> Result<(Value, Label, String), ToolOutcome> {
    if let Ok(reading) = b.channel(minted).await {
        let _ = reading.send(ToHost::EndScope).await;
    }
    let _forget = crate::Forget(&b.readings, minted);
    let returned = returns.first().filter(|r| r.failed.is_none());
    let Some(returned) = returned else {
        let observed = returns
            .first()
            .map_or_else(Label::default, |r| r.label.clone());
        reading_receipt(b, call, finding, minted, task, &observed, "failed").await;
        return Err(need_failed(
            "search-failed",
            labels::join(&finding.label, &observed),
        ));
    };
    let found = returned
        .result
        .as_ref()
        .filter(|r| r["found"] == true)
        .and_then(|pointed| {
            let output = pointed["output"].as_str().unwrap_or_default();
            let (answer, answered) = b.readings.take(minted, output)?;
            let value = match pointed["field"].as_str() {
                Some(field) if !field.is_empty() => answer.pointer(field).cloned(),
                _ => Some(answer),
            }?;
            // Each passage's text takes its reference's place, so no main
            // agent writes or reads the value.
            let (value, quoted) = b.readings.quoted(minted, &value);
            let label = labels::join(&labels::join(&returned.label, &answered), &quoted);
            crate::need::fits(&finding.need.schema, &value).then_some((value, label, output))
        });
    let observed = found
        .as_ref()
        .map_or(&returned.label, |(_, label, _)| label);
    let ended = if found.is_some() { "found" } else { "none" };
    reading_receipt(b, call, finding, minted, task, observed, ended).await;
    let label = labels::join(&finding.label, observed);
    match found {
        Some((value, _, output)) => Ok((value, label, output.to_owned())),
        None => Err(shown("", Some(json!({"released": false})), label)),
    }
}

/// The outcome of a need that came to no outcome, under `label`. Which
/// sources a search read is no agent's to see (contract C), so `reason` is
/// in the raw output alone, for the need's receipt (contract D).
fn need_failed(reason: &str, label: Label) -> ToolOutcome {
    let mut outcome = shown(
        "The need came to no outcome.",
        Some(json!({"released": false})),
        label,
    );
    outcome.disposition = Disposition::Failed {
        class: Class::fault(),
        correctable: false,
    };
    outcome.raw = Some(Content::Inline(json!({ "failed": reason })));
    outcome
}

/// Starts the reading run of a need read at `at` (BD36): a scope minted for
/// it, a locked-down session opened at `at` in it, and a child that reads the
/// value there and names the answer that holds it.
async fn start_reading(
    b: &Browsing,
    call: &Call<'_>,
    finding: Finding,
    at: String,
) -> Result<Consulted, Fault> {
    // The reading run carries the stating run's evidence, and its logged-in
    // agents may scroll (BD36 as specs#126 fixes it).
    // SPEC-PENDING https://github.com/commonfabric/specs/pull/126
    // A scope of 16 random bytes, which no other run can name.
    let mut bytes = [0u8; 16];
    let minted = getrandom::fill(&mut bytes).ok().map(|()| {
        let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        format!("reading-{hex}")
    });
    let Some(minted) = minted else {
        return Ok(done(failed()));
    };
    b.minted.lock().unwrap().insert(minted.clone());
    // What the person declines in the reading run stays declined for the
    // rest of the stating run's turn (rule 14).
    if let Some(turn) = turn(b, call) {
        b.readings.serve(&minted, turn);
    }
    let Ok(reading) = b.channel(&minted).await else {
        return Ok(done(failed()));
    };
    let Some(session) = name() else {
        return Ok(done(failed()));
    };
    let identity = crate::session_identity(&minted, &session);
    // Where the need's text holds what a page wrote, the run's main agent
    // holds it by reference, which it hands to the logged-in agents it asks,
    // and its task names the kind of the value in words code fixes (BD36).
    let referenced = labels::unscreened(&finding.label);
    let task = if referenced {
        format!(
            "You hold one locked-down session, {session}, signed in at {at}. Find there {}, which \
             the need you hold describes with its form; you never read it, and give it to each \
             logged-in agent you ask with ask_agent's need. Then submit the output of the answer \
             that holds the value and the field of it that does, as a JSON Pointer, or found false.",
            crate::need::kind_of(&finding.need.schema)
        )
    } else {
        format!(
            "You hold one locked-down session, {session}, signed in at {at}. Find there the value \
             this need names: {}, in this form: {}. Ask logged-in agents with ask_agent, then \
             submit the output of the answer that holds the value and the field of it that does, \
             as a JSON Pointer, or found false.",
            finding.need.what, finding.need.schema
        )
    };
    // Its first load sends the site the need's text, which the statement
    // released there (R-declassify), so the host delivers it only over
    // verified TLS; and from a load whose label holds the person's state the
    // session holds their account data at its site (BD36, rule 9). A session
    // the host did not bind to the site reads nothing that answers the need.
    let opening = (Kind::LockedDown, Address::Url(at.clone()));
    let opened = open(
        b,
        &reading,
        &minted,
        &session,
        opening,
        &finding.label,
        Some(&at),
    )
    .await;
    let ended = opened.as_ref().map_or(true, |(_, known)| known.is_none());
    if ended {
        let _ = reading.send(ToHost::EndScope).await;
        b.readings.end(&minted);
    }
    let observed = opened?.0.label.unwrap_or_default();
    if ended {
        reading_receipt(b, call, &finding, &minted, &task, &observed, "failed").await;
        let label = labels::join(&finding.label, &observed);
        return Ok(done(need_failed("search-failed", label)));
    }
    let referent = Referent {
        identity,
        kind: tools::SESSION_KIND.into(),
        space: None,
        label: Some(Label::default()),
        shape: format!("the locked-down session {session} at {at}"),
    };
    let mut referents = vec![(referent, None)];
    if referenced {
        let need = json!({"what": finding.need.what, "schema": finding.need.schema});
        referents.push((
            Referent {
                identity: format!("{}:{}", tools::NEED_KIND, call.context.call.as_str()),
                kind: tools::NEED_KIND.into(),
                space: None,
                label: Some(finding.label.clone()),
                shape: format!(
                    "what the need asks for: {}",
                    crate::need::kind_of(&finding.need.schema)
                ),
            },
            Some(harness_records::HeldValue {
                label_assumed: false,
                label: finding.label.clone(),
                content: Content::Inline(Value::String(need.to_string())),
            }),
        ));
    }
    let schema = json!({"type":"object","additionalProperties":false,"required":["found"],
                        "properties":{"found":{"type":"boolean"},
                                      "output":{"type":"string","maxLength":256},
                                      "field":{"type":"string","maxLength":256}}});
    let Some(request) = child(
        &b.settings.children.reading,
        vec![
            (READING.into(), Label::default()),
            (task.clone(), finding.label.clone()),
        ],
        referents,
        Some(schema),
        vec![account_data(&b.person, &at), released(&b.person, &at)],
    ) else {
        let _ = reading.send(ToHost::EndScope).await;
        b.readings.end(&minted);
        return Ok(done(failed()));
    };
    // A reading run is a browsing run, whose main agent's ceiling is a main
    // agent's (BD22, BD36).
    let request = ChildRequest {
        exceeding: Some(Exceeding::Run {
            person: b.person.clone(),
        }),
        ..request
    };
    b.rounds.lock().unwrap().insert(
        call.context.call.clone(),
        Round::Reading {
            finding,
            minted,
            task,
        },
    );
    Ok(Consulted::Children(vec![request]))
}

/// A reading run's main agent's call: its one session, held by reference in
/// the scope its stating run minted, and logged-in agents alone (BD36).
async fn reading(
    b: &Browsing,
    call: Call<'_>,
    returns: &[ChildReturn],
) -> Result<Consulted, Fault> {
    let held = call
        .references
        .iter()
        .find(|r| r.pointer == "/session")
        .and_then(|r| crate::parse_session(&r.referent.identity))
        .map(|(scope, name)| (scope.to_owned(), name.to_owned()));
    let Some((scope, name)) = held else {
        return Ok(done(refused(Class::invalid())));
    };
    if *b.scope.get_or_init(|| scope.clone()) != scope {
        return Ok(done(refused(Class::invalid())));
    }
    if !b.known.lock().unwrap().contains_key(&name) {
        b.recall(&scope).await?;
    }
    let mut input = call.input.clone();
    input["session"] = json!(name);
    match call.tool.as_str() {
        "browser_sessions"
            if !matches!(
                input["action"].as_str(),
                Some("sign-in" | "handoff" | "locate")
            ) =>
        {
            return Ok(done(refused(Class::invalid())));
        }
        "ask_agent" => {
            input = json!({"role": "logged-in", "sessions": [name],
                           "question": input["question"], "schema": input["schema"]});
        }
        _ => {}
    }
    let call = Call {
        input: &input,
        ..call
    };
    if call.tool.as_str() == "ask_agent" {
        ask(b, call, returns).await
    } else {
        act(b, call, returns).await
    }
}

/// Makes the receipt of a need, as code checked it (contract D): the need,
/// whether a value was released, what refused or failed it, the evidence of
/// its release, and the sources a search of it left out.
async fn need_receipt(b: &Browsing, call: &Call<'_>, outcome: &ToolOutcome) {
    let Some(need) = crate::need::Need::read(call.input) else {
        return;
    };
    let fields = outcome
        .view
        .as_ref()
        .and_then(|v| v.fields.clone())
        .unwrap_or_default();
    // What the search read, which no agent sees, the outcome keeps in its
    // raw output for this receipt.
    let private = match &outcome.raw {
        Some(Content::Inline(raw)) => raw.clone(),
        _ => Value::Null,
    };
    let (word, reason) = match (&outcome.disposition, fields["released"].as_bool()) {
        (Disposition::Ok, Some(true)) => ("released", None),
        (Disposition::Ok, _) => match fields["refused_at"].as_str() {
            Some(step) => ("refused", Some(step)),
            None => ("none", None),
        },
        (Disposition::Refused { .. }, _) => ("refused", fields["refused_at"].as_str()),
        _ => ("failed", private["failed"].as_str()),
    };
    let left_out = private["left_out"].as_array().map(|sources| {
        Field::List(
            sources
                .iter()
                .map(|left| {
                    Field::Record(vec![
                        ("source", left["source"].as_str().and_then(receipt::text)),
                        ("reason", left["reason"].as_str().and_then(receipt::text)),
                    ])
                })
                .collect(),
        )
    });
    let label = outcome.label.clone().unwrap_or_default();
    let receipt = Receipt {
        kind: "need",
        fields: vec![
            ("need", Some(receipt::need(&need))),
            ("outcome", receipt::text(word)),
            ("reason", reason.and_then(receipt::text)),
            ("evidence", receipt::evidence(&label)),
            ("leftOut", left_out),
        ],
        label,
    };
    b.receipt(call, receipt).await;
}

/// Makes the receipt of a reading run (contract D): its scope, its site, the
/// need, the task its main agent was given, the release of the need's text to
/// the site, and how it ended, under the label of the need's text joined with
/// `observed`, all the run observed.
async fn reading_receipt(
    b: &Browsing,
    call: &Call<'_>,
    finding: &Finding,
    minted: &str,
    task: &str,
    observed: &Label,
    found: &str,
) {
    let receipt = Receipt {
        kind: "reading",
        fields: vec![
            ("id", receipt::text(call.context.call.as_str())),
            ("scope", receipt::text(minted)),
            ("site", finding.need.at.as_deref().and_then(receipt::text)),
            ("need", Some(receipt::need(&finding.need))),
            ("task", receipt::text(task)),
            ("evidence", receipt::evidence(&finding.label)),
            ("outcome", receipt::text(found)),
        ],
        label: labels::join(&finding.label, observed),
    };
    b.receipt(call, receipt).await;
}

/// The release of a need's `value`, found under `label` by `by`, to the
/// need's destination (§13.13.19.13): its closed forms shown, its other
/// strings by reference.
fn release_value(
    b: &Browsing,
    id: &str,
    scope: &str,
    finding: &Finding,
    by: String,
    label: Label,
    value: &Value,
) -> ToolOutcome {
    use crate::need::{To, split};
    // What goes to the task shows no card number (AGENT-59), and a value
    // whose closed forms hold one is not released.
    let value = match &finding.need.to {
        To::Task => match crate::need::for_task(&finding.need.schema, value) {
            Some(masked) => masked,
            None => return finding.nothing(label),
        },
        To::Site(_) => value.clone(),
    };
    // Code brings the value to the need's level where it has a rule for its
    // form, and the value still has the need's form (BD32).
    let (value, generalized) =
        crate::need::generalized(&finding.need.level, value, &by, &finding.input);
    if !crate::need::fits(&finding.need.schema, &value) {
        return finding.nothing(label);
    }
    let value = &value;
    let digest = harness_records::Digest::of(value.to_string().as_bytes())
        .as_str()
        .to_owned();
    let need = finding.need.value().to_string();
    let mut released = match &finding.need.to {
        To::Task => {
            let mut released = labels::to_task(&label, &b.person, scope);
            released.0.integrity = vec![commonfabric_core_kernel::IntegrityAtom::NeedReleased {
                need,
                browsing_scope: scope.to_owned(),
                intent_id: finding.intent.clone(),
                basis: finding.basis.clone(),
                value_digest: digest.clone(),
            }];
            released
        }
        To::Site(site) => {
            let Some(mut released) =
                release::relabeled_from(&label, &b.person, site, finding.need.at.as_deref())
            else {
                return refused_at("label", label);
            };
            released.0.integrity = vec![commonfabric_core_kernel::IntegrityAtom::ReleaseDecided {
                declassifier: "stated-need".into(),
                site: site.clone(),
                intent_id: finding.intent.clone(),
                value_digest: digest.clone(),
            }];
            released
        }
    };
    released.0.integrity.push(generalized);
    let (shown_value, strings) = split(&finding.need.schema, value);
    let mut outcome = shown(
        "",
        Some(json!({"released": true, "value": shown_value})),
        released.clone(),
    );
    for (n, (pointer, text)) in strings.into_iter().enumerate() {
        let identity = format!("{}:{}:{n}", tools::RELEASED_KIND, id);
        outcome.referents.push(Referent {
            identity: identity.clone(),
            kind: tools::RELEASED_KIND.into(),
            space: None,
            label: Some(released.clone()),
            shape: format!("a value of the need for {}", finding.need.what),
        });
        if let Some(view) = &mut outcome.view {
            view.field_referents.push(FieldReferent {
                pointer: format!("/value{pointer}"),
                referent: n as u32,
            });
        }
        b.released.lock().unwrap().insert(
            identity,
            release::Release {
                declassifier: "stated-need",
                source: "need".into(),
                kind: release::Kind::Need,
                released: release::Released::Value(text),
                label: released.clone(),
            },
        );
    }
    outcome
}

/// Searches the person's data for `query` and releases what the
/// declassifiers release to the site of a locked-down session, on a request
/// the consent checker names (rule 13, contract C). The main agent receives
/// each released value as a reference it may enter, never its text.
async fn release_search(
    b: &Browsing,
    call: Call<'_>,
    returns: &[ChildReturn],
) -> Result<Consulted, Fault> {
    let Some(scope) = b.scope.get().cloned() else {
        return Ok(done(failed()));
    };
    let Ok(channel) = b.channel(&scope).await else {
        return Ok(done(failed()));
    };
    let conversation = call.context.conversation.clone();
    let id = call.context.call.clone();
    let round = b.rounds.lock().unwrap().remove(&id);
    let Some(Round::Release { site, query }) = round else {
        let input = call.input;
        let (Some(session), Some(query)) = (input["session"].as_str(), input["query"].as_str())
        else {
            return Ok(done(refused(Class::invalid())));
        };
        let known = b.known.lock().unwrap().get(session).cloned();
        let Some(Known {
            kind: Kind::LockedDown,
            site: Some(site),
            ..
        }) = known
        else {
            return Ok(done(refused_at("code-checks", conversation)));
        };
        // Nothing reaches the site yet: each released value goes there in an
        // action, whose own check asks for a verified audience.
        if !labels::goes_to(&conversation, &b.person, Some(&site), &scope, true) {
            return Ok(done(refused_at("code-checks", conversation)));
        }
        let judged =
            format!("Release the person's data a search for \"{query}\" finds\nSite: {site}");
        let Some(request) = consent_child(b, &call, &scope, &judged, Some(&site), &conversation)
        else {
            return Ok(done(failed()));
        };
        b.rounds.lock().unwrap().insert(
            id,
            Round::Release {
                site,
                query: query.to_owned(),
            },
        );
        return Ok(Consulted::Children(vec![request]));
    };
    let Some(command) = named_request(&call, returns) else {
        let label = returns.first().map_or(conversation, |r| r.label.clone());
        return Ok(done(refused_at("consent", label)));
    };
    let Some(search) = &b.search else {
        return Ok(done(shown(
            "No connected source of the person's data can be searched.",
            Some(json!({"released": [], "missing": [], "truncated": false})),
            answer_label(
                &b.person,
                &site,
                &command.capture,
                &[],
                &json!({}),
                &conversation,
            ),
        )));
    };
    let Ok(searched) = search.search(&query).await else {
        return Ok(done(failed()));
    };
    // An answer a hit took part in whose label is not the person's to
    // release is withheld whole (§13.13.19.8).
    if searched
        .hits
        .iter()
        .any(|hit| !release::persons(&hit.label, &b.person))
    {
        return Ok(done(refused_at("label", conversation)));
    }
    let hosts = release::hosts(&searched.hits);
    let sites = if hosts.is_empty() {
        Vec::new()
    } else {
        channel
            .perform(None, Operation::SiteOf(hosts.clone()), Sent::default())
            .await
            .sites
    };
    let site_of = |host: &str| {
        hosts
            .iter()
            .position(|h| h == host)
            .and_then(|i| sites.get(i).cloned().flatten())
    };
    let releases: Vec<release::Release> = searched
        .hits
        .iter()
        .filter_map(|hit| {
            release::release(
                hit,
                &b.person,
                &site,
                &command.capture,
                &command.words,
                site_of,
            )
        })
        .collect();
    let mut outcome = shown("", None, Label::default());
    let mut fields = Vec::new();
    for (n, released) in releases.into_iter().enumerate() {
        let identity = format!(
            "{}:{}:{n}",
            tools::RELEASED_KIND,
            call.context.call.as_str()
        );
        let enters = matches!(released.released, release::Released::Value(_));
        fields.push(json!({"release": released.declassifier, "kind": released.kind.word(), "enters": enters}));
        outcome.referents.push(Referent {
            identity: identity.clone(),
            kind: tools::RELEASED_KIND.into(),
            space: None,
            label: Some(released.label.clone()),
            shape: format!("a {} released to {site}", released.kind.word()),
        });
        b.released.lock().unwrap().insert(identity, released);
    }
    let missing: Vec<Value> = searched
        .missing
        .iter()
        .map(|m| json!({"declassifier": m.declassifier, "source": m.source, "reason": m.reason}))
        .collect();
    let structure =
        json!({"released": fields, "missing": missing, "truncated": searched.truncated});
    let caveats: Vec<Vec<commonfabric_core_kernel::Atom>> = searched
        .hits
        .iter()
        .flat_map(|hit| hit.label.0.confidentiality.iter())
        .filter(|clause| {
            clause
                .iter()
                .all(|a| matches!(a, commonfabric_core_kernel::Atom::Caveat { .. }))
        })
        .cloned()
        .collect();
    outcome.label = Some(answer_label(
        &b.person,
        &site,
        &command.capture,
        &caveats,
        &structure,
        &conversation,
    ));
    if let Some(view) = &mut outcome.view {
        view.field_referents = (0..fields.len())
            .map(|n| FieldReferent {
                pointer: format!("/released/{n}/value"),
                referent: n as u32,
            })
            .collect();
        let mut structure = structure;
        for (n, value) in structure["released"]
            .as_array_mut()
            .into_iter()
            .flatten()
            .enumerate()
        {
            value["value"] = json!(n);
        }
        view.fields = Some(structure);
    }
    Ok(done(outcome))
}

/// The label of a release's answer: its structure is the person's,
/// released to `site`, with the caveats of every hit searched and the main
/// agent's context, and the evidence of its release (R-answer).
fn answer_label(
    person: &str,
    site: &str,
    intent: &str,
    caveats: &[Vec<commonfabric_core_kernel::Atom>],
    structure: &Value,
    conversation: &Label,
) -> Label {
    let mut label = conversation.clone();
    label.0.confidentiality.push(vec![
        commonfabric_core_kernel::Atom::User(person.into()),
        released(person, site),
    ]);
    for clause in caveats {
        if !label.0.confidentiality.contains(clause) {
            label.0.confidentiality.push(clause.clone());
        }
    }
    label.0.integrity = vec![commonfabric_core_kernel::IntegrityAtom::AnswerReleased {
        person: person.into(),
        site: site.into(),
        intent_id: intent.into(),
        structure_digest: harness_records::Digest::of(structure.to_string().as_bytes())
            .as_str()
            .into(),
    }];
    label
}

/// The consent checker's request: it judges `judged`, what is proposed for
/// `site`, or for the task where it is None, under `label`, against the
/// person's requests (rule 7). Its ceiling admits the scope's task, and that
/// site's account data and released values.
fn consent_child(
    b: &Browsing,
    call: &Call<'_>,
    scope: &str,
    judged: &str,
    site: Option<&str>,
    label: &Label,
) -> Option<ChildRequest> {
    let mut parts = vec![
        (CONSENT.to_string(), Label::default()),
        (judged.to_owned(), label.clone()),
    ];
    for (index, command) in call.commands.iter().enumerate() {
        parts.push((
            format!("request {}: {}", index + 1, command.words),
            command.label.clone(),
        ));
    }
    let names: Vec<String> = std::iter::once("none".to_string())
        .chain((1..=call.commands.len()).map(|n| format!("request {n}")))
        .collect();
    child(
        &b.settings.children.consent,
        parts,
        Vec::new(),
        Some(
            json!({"type":"object","additionalProperties":false,"required":["consent"],
                    "properties":{"consent":{"enum":names}}}),
        ),
        std::iter::once(task(&b.person, scope))
            .chain(
                site.into_iter()
                    .flat_map(|site| [account_data(&b.person, site), released(&b.person, site)]),
            )
            .collect(),
    )
    .map(observing_pages)
}

/// The request the consent checker named, from its return.
fn named_request<'c>(
    call: &'c Call<'_>,
    returns: &[ChildReturn],
) -> Option<&'c harness_loop::Command> {
    let named = returns.first()?.result.as_ref()?["consent"].as_str()?;
    let n = named.strip_prefix("request ")?.parse::<usize>().ok()?;
    call.commands.get(n.checked_sub(1)?)
}

fn target(operation: &Operation) -> Option<Vec<u8>> {
    match operation {
        Operation::Click(Target::Ref(n))
        | Operation::Check(n)
        | Operation::Press { node: Some(n), .. }
        | Operation::Fill { node: n, .. }
        | Operation::Type { node: n, .. }
        | Operation::Select { node: n, .. } => Some(n.clone()),
        _ => None,
    }
}

/// The request `operation` makes of the person, where it asks them to act:
/// a hand-off, or a sign-in from `owner` (rule 14).
fn asks(operation: &Operation) -> Option<&'static str> {
    match operation {
        Operation::Handoff(_) => Some("hand-off"),
        Operation::SignIn(From::Owner) => Some("sign-in"),
        _ => None,
    }
}

/// The turn of the job that `call` serves: for the job's agent, its own
/// run; for a run's main agent, the run of the job that started it; and for
/// a reading run, the turn its stating run serves.
fn turn(b: &Browsing, call: &Call<'_>) -> Option<crate::Turn> {
    let scope = b.scope.get()?.clone();
    match b.settings.role {
        Role::Job => Some((scope, call.context.run.as_str().to_owned())),
        Role::Run => Some((scope, b.turn.get()?.clone())),
        _ => b.readings.turn(&scope),
    }
}

fn enters(operation: &Operation) -> bool {
    matches!(
        operation,
        Operation::Fill { .. } | Operation::Type { .. } | Operation::Select { .. }
    )
}

impl Proposed {
    /// What the consent checker judges of the action (rule 7).
    fn judged_text(&self) -> String {
        format!(
            "Proposed: {}\nGoal: {}\nSite: {}",
            describe(self),
            self.goal,
            self.site
        )
    }
}

/// The last four digits of the card number an operation enters, where it
/// enters one.
fn card_ending(operation: &Operation) -> Option<&str> {
    match operation {
        Operation::Fill {
            value: Value_::Card(ending),
            ..
        }
        | Operation::Type {
            value: Value_::Card(ending),
            ..
        } => Some(ending),
        _ => None,
    }
}

/// The digits of the one card number ending `ending` in the words of the
/// direct command whose capture is `capture` (R-card); None where none or
/// two do.
fn card_digits<'a>(
    commands: &'a [harness_loop::Command],
    capture: &str,
    ending: &str,
) -> Option<&'a str> {
    let mut held = commands
        .iter()
        .filter(|c| c.capture == capture)
        .flat_map(|c| &c.cards)
        .filter(|digits| digits.ends_with(ending));
    match (held.next(), held.next()) {
        (Some(digits), None) => Some(digits),
        _ => None,
    }
}

/// Whether a description is of a card-number field, one whose
/// `autocomplete` is `cc-number`, on a page that loaded over verified TLS.
fn card_entry(facts: &crate::message::Answer) -> bool {
    facts
        .element
        .as_ref()
        .is_some_and(|e| e.autocomplete.as_deref() == Some("cc-number"))
        && facts.page.as_ref().is_some_and(|page| page.tls)
}

fn describe(p: &Proposed) -> String {
    match &p.operation {
        Operation::Fill {
            value: Value_::Card(ending),
            ..
        }
        | Operation::Type {
            value: Value_::Card(ending),
            ..
        } => format!(
            "{} the payment card number the person wrote, ending {ending}, into the marked element",
            p.action
        ),
        Operation::Fill {
            value: Value_::Text(t),
            ..
        }
        | Operation::Type {
            value: Value_::Text(t),
            ..
        } => {
            format!("{} \"{t}\" into the marked element", p.action)
        }
        Operation::Open(Address::Url(url))
        | Operation::SessionOpen {
            address: Address::Url(url),
            ..
        } => {
            format!("{} {url}", p.action)
        }
        // Its holder sees a URL reference's site, and never its address.
        Operation::Open(_) | Operation::SessionOpen { .. } => {
            format!("{} an address on {}", p.action, p.site)
        }
        _ => format!("{} on the marked element", p.action),
    }
}

/// The site of an `https` address, as the host's site rule gives it for the
/// host an RFC 3986 parser reads; None for any other address, one with user
/// information, and one whose host has no site.
async fn site_of(channel: &crate::channel::Channel, url: &str) -> Option<String> {
    let uri = fluent_uri::Uri::parse(url).ok()?;
    let authority = uri.authority()?;
    if !uri.scheme().as_str().eq_ignore_ascii_case("https") || authority.userinfo().is_some() {
        return None;
    }
    let host = authority.host().to_ascii_lowercase();
    let answer = channel
        .perform(None, Operation::SiteOf(vec![host]), Sent::default())
        .await;
    answer.sites.first().cloned().flatten()
}

/// Whether what `label` labels holds what someone else wrote: a caveat.
fn influenced(label: &Label) -> bool {
    label
        .0
        .confidentiality
        .iter()
        .flatten()
        .any(|a| matches!(a, commonfabric_core_kernel::Atom::Caveat { .. }))
}

/// Whether `label` holds a value of the person's released to a site.
fn holds_released(label: &Label) -> bool {
    label.0.confidentiality.iter().flatten().any(|atom| {
        matches!(atom, commonfabric_core_kernel::Atom::Resource { class, .. } if class == "released-to-site")
    })
}

/// Opens a session in `scope`, which for a locked-down one must be bound to
/// `bound`, the site the checks were made for, and takes it up. Its first
/// load sends `sent` to its site, which the session keeps as any operation's
/// label (rule 9). Returns the outcome, and the session where it opened. A
/// fault where the host's answer does not fit the session.
async fn open(
    b: &Browsing,
    channel: &crate::channel::Channel,
    scope: &str,
    session: &str,
    opening: (Kind, Address),
    sent: &Label,
    bound: Option<&str>,
) -> Result<(ToolOutcome, Option<Known>), Fault> {
    let (kind, address) = opening;
    let locked = kind == Kind::LockedDown;
    let sending = b.sending(scope, bound.filter(|_| locked), Some(sent))?;
    let (holds, audience) = (sending.holds_account, sending.audience);
    let operation = Operation::SessionOpen { kind, address };
    let answer = channel.perform(Some(session), operation, sending).await;
    let site = answer.opened.as_ref().and_then(|(_, site)| site.clone());
    // The session is taken up as the host bound it, so that its answer is
    // read against what the host did.
    let identity = crate::session_identity(scope, session);
    b.readings.take_up(
        &identity,
        crate::Marks {
            bound: site.clone().filter(|_| locked),
            holds,
            turn: b.turn.get().cloned(),
            ..Default::default()
        },
    );
    let noted = b.noted(&identity, &answer, false, audience);
    // The host bound a locked-down session to a site the checks were not
    // made for.
    let opened = answer.status == Status::Ok
        && (!locked || site.as_deref() == bound)
        && matches!(noted, Ok(Some(_)));
    if !opened {
        b.readings.closed(&identity);
        if answer.status == Status::Ok {
            let close = Operation::SessionClose;
            channel.perform(Some(session), close, Sent::default()).await;
        }
    }
    let Some(label) = noted? else {
        return Ok((failed(), None));
    };
    if answer.status != Status::Ok {
        return Ok((refused_at("host", label), None));
    }
    if !opened {
        return Ok((refused_at("code-checks", label), None));
    }
    let page = answer.page.clone().unwrap_or_default();
    b.list_page(&page);
    if let (true, Some(site)) = (locked, &site) {
        b.list([account_data(&b.person, site), released(&b.person, site)]);
    }
    let fields = json!({"session": session, "kind": kind.word(), "site": site, "away": page.away});
    Ok((shown("", Some(fields), label), Some(Known { kind, site })))
}

/// Opens a session of the main agent's own scope, as [`open`] does, and
/// registers it with the provider, whose main agent then lists and names it.
/// That a session exists tells of the context it was opened from, which the
/// scope's label of which sessions there are joins first (rule 2).
async fn open_own(
    b: &Browsing,
    channel: &crate::channel::Channel,
    scope: &str,
    session: &str,
    opening: (Kind, Address),
    sent: &Label,
    bound: Option<&str>,
) -> Result<ToolOutcome, Fault> {
    if !b.note_scope(channel, sent).await {
        return Ok(failed());
    }
    let (outcome, known) = open(b, channel, scope, session, opening, sent, bound).await?;
    if let Some(known) = known {
        b.known.lock().unwrap().insert(session.to_owned(), known);
    }
    Ok(outcome)
}

async fn perform(
    b: &Browsing,
    call: &Call<'_>,
    channel: &crate::channel::Channel,
    scope: &str,
    proposed: Proposed,
    judged: &Judged,
) -> Result<ToolOutcome, Fault> {
    if let Operation::SessionOpen { kind, address } = &proposed.operation {
        let Some(session) = name() else {
            return Ok(failed());
        };
        let opening = (*kind, address.clone());
        let bound = Some(proposed.site.as_str());
        let outcome =
            open_own(b, channel, scope, &session, opening, &proposed.label, bound).await?;
        return Ok(receipted(b, call, &proposed, outcome, None, judged).await);
    }
    // The digits enter the operation only as it is sent, so no proposal,
    // receipt or digest holds them.
    let mut operation = proposed.operation.clone();
    if let Some(ending) = card_ending(&proposed.operation) {
        let capture = judged.consented.clone().flatten();
        let digits = capture
            .as_deref()
            .and_then(|capture| card_digits(call.commands, capture, ending));
        let (Operation::Fill { value, .. } | Operation::Type { value, .. }) = &mut operation else {
            return Ok(failed());
        };
        let Some(digits) = digits else {
            return Ok(failed());
        };
        *value = Value_::Card(digits.to_owned());
    }
    let Some((answer, shown_label)) = b
        .on_session(
            channel,
            scope,
            &proposed.session,
            operation,
            Some(&proposed.label),
            false,
        )
        .await?
    else {
        return Ok(failed());
    };
    if let Some(page) = &answer.page {
        b.list_page(page);
    }
    if answer.handoff == Some(Handoff::Declined)
        && let Some(request) = asks(&proposed.operation)
        && let Some(turn) = turn(b, call)
    {
        b.readings
            .decline(turn, request, &proposed.site, shown_label.clone());
    }
    let outcome = if answer.status == Status::Ok {
        shown(
            "",
            Some(json!({
                "performed": true,
                "away": answer.page.as_ref().is_some_and(|p| p.away),
                "handoff": answer.handoff.map(Handoff::word),
            })),
            shown_label,
        )
    } else {
        refused_at("host", shown_label)
    };
    Ok(receipted(b, call, &proposed, outcome, None, judged).await)
}

/// Makes the action's receipt (contract D), under the label of its outcome
/// and of what judged it.
async fn receipted(
    b: &Browsing,
    call: &Call<'_>,
    proposed: &Proposed,
    outcome: ToolOutcome,
    refused_at: Option<&str>,
    judged: &Judged,
) -> ToolOutcome {
    let id = call.context.call.as_str();
    let ok = outcome.disposition == Disposition::Ok;
    let result = match (refused_at, ok) {
        (Some(_), _) => "refused",
        (None, true) => "performed",
        (None, false) => "failed",
    };
    let (from, reason) = match &proposed.operation {
        Operation::SignIn(from) => (Some(from.word()), None),
        Operation::Handoff(reason) => (None, Some(reason.word())),
        _ => (None, None),
    };
    // What the consent checker judged, then that with what the checkers did.
    let proposal = judged.consented.is_some().then(|| {
        harness_records::Digest::of(format!("{id}\n{}", proposed.judged_text()).as_bytes())
    });
    let action = proposal
        .as_ref()
        .zip(judged.facts.as_ref())
        .map(|(p, facts)| harness_records::Digest::of(format!("{p}\n{facts}").as_bytes()));
    let mut verdicts: Vec<(&str, Option<bool>)> = Vec::new();
    if let Some(consented) = &judged.consented {
        verdicts.push(("consent", Some(consented.is_some())));
    }
    verdicts.extend(
        ["goal", "scam", "side-effect"]
            .into_iter()
            .zip(judged.verdicts.iter().copied()),
    );
    let handoff = outcome
        .view
        .as_ref()
        .and_then(|v| v.fields.as_ref())
        .and_then(|f| f["handoff"].as_str())
        .map(str::to_owned);
    let tier = if proposed.judged {
        "elevated"
    } else {
        "ordinary"
    };
    let verdicts = verdicts
        .into_iter()
        .map(|(by, verdict)| {
            Field::Record(vec![
                ("by", receipt::text(by)),
                ("verdict", verdict.map(Field::Verdict)),
            ])
        })
        .collect();
    let receipt = Receipt {
        kind: "action",
        fields: vec![
            ("id", receipt::text(id)),
            ("session", receipt::text(&proposed.session)),
            ("site", receipt::text(&proposed.site)),
            ("action", receipt::text(proposed.action)),
            ("from", from.and_then(receipt::text)),
            ("reason", reason.and_then(receipt::text)),
            ("goal", receipt::text(&proposed.goal)),
            ("tier", receipt::text(tier)),
            ("proposalDigest", proposal.map(Field::Digest)),
            ("actionDigest", action.map(Field::Digest)),
            ("verdicts", Some(Field::List(verdicts))),
            (
                "consent",
                judged.consented.clone().flatten().map(Field::Text),
            ),
            ("outcome", receipt::text(result)),
            ("handoff", handoff.map(Field::Text)),
            ("refusedAt", refused_at.and_then(receipt::text)),
        ],
        label: labels::join(&outcome.label.clone().unwrap_or_default(), &judged.label),
    };
    b.receipt(call, receipt).await;
    outcome
}
