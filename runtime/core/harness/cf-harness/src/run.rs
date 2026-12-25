//! `cf-harness run`: a client of the control protocol that runs one turn
//! (RUN-1).
//!
//! Where a harness serves the home's socket, the command is a connection of
//! that harness. Otherwise it opens the store itself and speaks the same
//! protocol over a pipe inside its own process, to the code `serve` runs.

use std::{path::Path, sync::Arc, time::Duration};

use harness_records::{
    Call, ConnectParams, ConnectionSecret, EventFrame, EventsFollowParams, EventsFollowResult,
    Message, ProfileChoice, PromptPart, PromptRole, ProtocolError, Request, RequestId, RunId,
    SentEvent, SentEventBody, SentReport, SentRunOutcome, SessionId, SessionOpenParams,
    SessionParams, SessionResult, SessionState, TurnResult, TurnStartParams,
};
use serde::{Serialize, de::DeserializeOwned};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader, Lines};
use tokio::signal::unix::{Signal, SignalKind, signal};

use crate::{
    configuration::{CommandLine, Configuration},
    connection::{self, Access, Admission},
    home::Home,
    service::{Grant, Injected, Service, child_session},
    socket, surfaces,
};

/// What the command line of `run` states.
#[derive(Debug, Default)]
pub(crate) struct Options {
    pub(crate) declaration: Option<harness_records::PromptDeclaration>,
    pub(crate) profile: Option<ProfileChoice>,
    pub(crate) session: Option<SessionId>,
    pub(crate) prompt: Option<String>,
    pub(crate) keep_open: bool,
    pub(crate) json: bool,
    pub(crate) injected: Injected,
}

/// How `run` ends without a terminal report.
#[derive(Debug)]
pub(crate) enum Stopped {
    /// The harness refused a request, so no run was started, or none that
    /// the command may see.
    Refused(ProtocolError),
    /// The command could not go on.
    Failed(String),
    /// The terminal interrupted the command before its run had started, or a
    /// second time while the run was being canceled.
    Interrupted,
}

/// How `run` ends with a terminal report.
#[derive(Debug)]
pub(crate) struct Ended {
    pub(crate) report: SentReport,
    /// What went wrong once the turn had ended, while the command closed its
    /// session or stopped the harness.
    pub(crate) problem: Option<String>,
}

impl From<String> for Stopped {
    fn from(problem: String) -> Self {
        Self::Failed(problem)
    }
}

trait Stream: AsyncRead + AsyncWrite + Unpin + Send {}

impl<T: AsyncRead + AsyncWrite + Unpin + Send> Stream for T {}

/// A client of the control protocol.
struct Client {
    lines: Lines<BufReader<tokio::io::ReadHalf<Box<dyn Stream>>>>,
    writer: tokio::io::WriteHalf<Box<dyn Stream>>,
    requests: u64,
    /// The events that arrived while the client waited for a response.
    events: std::collections::VecDeque<EventFrame>,
}

impl Client {
    fn new(stream: Box<dyn Stream>) -> Self {
        let (reader, writer) = tokio::io::split(stream);
        Self {
            lines: BufReader::new(reader).lines(),
            writer,
            requests: 0,
            events: std::collections::VecDeque::new(),
        }
    }

    async fn send(&mut self, call: &Call) -> Result<RequestId, String> {
        self.requests += 1;
        let id = RequestId(format!("run-{}", self.requests));
        let request = Request::new(id.clone(), call).map_err(|error| error.to_string())?;
        let mut line = serde_json::to_vec(&request).map_err(|error| error.to_string())?;
        line.push(b'\n');
        self.writer
            .write_all(&line)
            .await
            .map_err(|error| format!("The harness cannot be reached: {error}."))?;
        Ok(id)
    }

    async fn read(&mut self) -> Result<Message, String> {
        let line = self
            .lines
            .next_line()
            .await
            .map_err(|error| format!("The harness cannot be read: {error}."))?
            .ok_or("The harness closed the connection.")?;
        serde_json::from_str(&line)
            .map_err(|error| format!("The harness sent a message that cannot be read: {error}."))
    }

    async fn request<T: DeserializeOwned>(&mut self, call: &Call) -> Result<T, Stopped> {
        let id = self.send(call).await?;
        loop {
            match self.read().await? {
                Message::Response(response) if response.id == id => {
                    return response
                        .result
                        .map_err(Stopped::Refused)?
                        .decode()
                        .map_err(|error| Stopped::Failed(error.to_string()));
                }
                Message::Event(frame) => self.events.push_back(*frame),
                _ => {}
            }
        }
    }

    /// The terminal report of `run`, from the follow of its session. An
    /// interrupt of the terminal cancels the run and goes on waiting for its
    /// terminal state (AGENT-18), and a second one ends the wait.
    /// `interrupts` holds those since the command started, so one that
    /// arrived while the run was being started cancels it too.
    async fn report(
        &mut self,
        session: &SessionId,
        run: &RunId,
        interrupts: &mut Signal,
    ) -> Result<SentReport, Stopped> {
        let mut canceled = false;
        loop {
            while let Some(frame) = self.events.pop_front() {
                if let Some(report) = ended(&frame, run) {
                    return Ok(report);
                }
            }
            let message = tokio::select! {
                message = self.read() => message?,
                _ = interrupts.recv() => {
                    if canceled {
                        return Err(Stopped::Interrupted);
                    }
                    canceled = true;
                    let cancel = Call::TurnCancel(SessionParams { resume:None, session: session.clone() });
                    self.send(&cancel).await?;
                    continue;
                }
            };
            if let Message::Event(frame) = message {
                self.events.push_back(*frame);
            }
        }
    }
}

/// The report the event in `frame` holds, where it is the terminal event of
/// `run`.
fn ended(frame: &EventFrame, run: &RunId) -> Option<SentReport> {
    let SentEvent::Shown(event) = &frame.event else {
        return None;
    };
    match &event.body {
        SentEventBody::RunCompleted(ended)
        | SentEventBody::RunFailed(ended)
        | SentEventBody::RunCancelled(ended) => {
            (ended.report.run == *run).then(|| ended.report.clone())
        }
        _ => None,
    }
}

/// How many events before the end of a session's log a follow of a run in
/// flight starts, so that the run's terminal event is not missed where it is
/// stored while the session's state is read.
const BEFORE: u64 = 64;

/// How long the command waits for the harness to open a session it was
/// interrupted during, and how long to close one.
const CLOSE_WAIT: Duration = Duration::from_secs(10);

/// Waits for `work`, and gives it up when the terminal interrupts the
/// command.
async fn unless_interrupted<T>(
    interrupts: &mut Signal,
    work: impl Future<Output = Result<T, Stopped>>,
) -> Result<T, Stopped> {
    tokio::select! {
        done = work => done,
        _ = interrupts.recv() => Err(Stopped::Interrupted),
    }
}

/// A client of the harness that serves the home, or of one in this process.
async fn connected(
    home: &Home,
    configuration: &Configuration,
    options: &Options,
) -> Result<(Client, Option<Arc<Service>>), Stopped> {
    if let Some((stream, secret)) = socket::connect(&home.socket()).await? {
        let mut client = Client::new(Box::new(stream));
        let connect = Call::Connect(ConnectParams {
            secret: Some(ConnectionSecret(secret)),
            keys: Vec::new(),
        });
        let _: harness_records::ConnectResult = client.request(&connect).await?;
        return Ok((client, None));
    }
    let service = Service::open(home, configuration, &options.injected)?;
    service.retain().await?;
    if let Some(session) = &options.session
        && (options.prompt.is_some() || options.declaration.is_some())
    {
        service
            .check_prompt(session, &options.prompt_label())
            .map_err(Stopped::Refused)?;
    }
    let (near, far) = tokio::io::duplex(64 * 1024);
    let (reader, writer) = tokio::io::split(far);
    let access = Access {
        admission: Admission::Trusted(Grant::operator(configuration)),
        #[cfg(feature = "faults")]
        faults: options.injected,
    };
    tokio::spawn(connection::serve(service.clone(), reader, writer, access));
    Ok((Client::new(Box::new(near)), Some(service)))
}

/// Runs one turn and returns how it ended. Where the store of a harness
/// in this process fails, the run stays in flight and a later process resumes
/// it (AGENT-47).
pub(crate) async fn run(
    home: &Home,
    configuration: &Configuration,
    options: Options,
) -> Result<Ended, Stopped> {
    // Until the process listens, an interrupt ends it and leaves the run in
    // flight.
    let mut interrupts = signal(SignalKind::interrupt())
        .map_err(|error| format!("The interrupt cannot be listened for: {error}."))?;
    let connected = connected(home, configuration, &options);
    let (mut client, service) = unless_interrupted(&mut interrupts, connected).await?;
    let line = configuration.command_line.as_ref();
    let turn = one_turn(&mut client, &options, line, &mut interrupts);
    let Some(service) = service else {
        return turn.await;
    };
    let turn = tokio::select! {
        // A run whose store has failed has no terminal event to wait for,
        // and its session cannot be closed.
        reason = service.failure() => Err(Stopped::Failed(format!(
            "The run has no terminal state and stays in flight: {reason}."
        ))),
        turn = turn => turn,
    };
    let stopped = service.stop().await;
    // What became of the turn is said first.
    let mut ended = turn?;
    ended.problem = ended.problem.or(stopped.err());
    Ok(ended)
}

/// Opens or finds the session, runs its turn, and closes it where the
/// command opened it, however the turn came out.
async fn one_turn(
    client: &mut Client,
    options: &Options,
    line: Option<&CommandLine>,
    interrupts: &mut Signal,
) -> Result<Ended, Stopped> {
    let closes = options.session.is_none() && !options.keep_open;
    let (opened, interrupted) = {
        let opening = session(client, options);
        tokio::pin!(opening);
        tokio::select! {
            opened = &mut opening => (Some(opened?), false),
            _ = interrupts.recv() => {
                // Nothing is to be closed of a session the command names.
                if options.session.is_some() {
                    return Err(Stopped::Interrupted);
                }
                // The harness may be opening the session, and only its
                // response names it. A harness that has not responded by the
                // bound, or a second interrupt, ends the wait.
                let opened = tokio::select! {
                    opened = tokio::time::timeout(CLOSE_WAIT, &mut opening) => opened.ok(),
                    _ = interrupts.recv() => None,
                };
                (opened.and_then(Result::ok), true)
            }
        }
    };
    let state = match opened {
        Some(state) if !interrupted => state,
        opened => {
            if let Some(state) = opened
                && closes
            {
                close(client, state.session).await?;
            }
            return Err(Stopped::Interrupted);
        }
    };
    let turn = turn(client, &state, options, line, interrupts).await;
    let closed = if closes {
        close(client, state.session).await
    } else {
        Ok(())
    };
    // What became of the turn is said first.
    Ok(Ended {
        report: turn?,
        problem: closed.err(),
    })
}

/// Closes the session the command opened. A harness that does not respond
/// within the bound is not waited for.
async fn close(client: &mut Client, session: SessionId) -> Result<(), String> {
    let close = Call::SessionClose(SessionParams {
        resume: None,
        session,
    });
    let closed = client.request::<SessionResult>(&close);
    match tokio::time::timeout(CLOSE_WAIT, closed).await {
        Ok(Ok(_)) => Ok(()),
        Ok(Err(Stopped::Refused(refused))) => Err(format!(
            "The session could not be closed: {}",
            refused.message
        )),
        Ok(Err(Stopped::Failed(problem))) => Err(problem),
        Ok(Err(Stopped::Interrupted)) => Err("The session's close was interrupted.".into()),
        Err(_) => Err("The harness did not close the session in time.".into()),
    }
}

impl Options {
    fn prompt_label(&self) -> Option<harness_records::Confidentiality> {
        self.declaration
            .as_ref()
            .and_then(|cfc| cfc.prompt_confidentiality.clone())
    }
}

async fn session(client: &mut Client, options: &Options) -> Result<SessionState, Stopped> {
    if let Some(session) = &options.session {
        let get = Call::SessionGet(SessionParams {
            resume: options.declaration.clone(),
            session: session.clone(),
        });
        return Ok(client.request::<SessionResult>(&get).await?.session);
    }
    let profile = options
        .profile
        .clone()
        .ok_or_else(|| "A session needs a profile.".to_owned())?;
    let open = Call::SessionOpen(SessionOpenParams {
        prompt_confidentiality: options.prompt_label(),
        profile,
        child_profiles: Default::default(),
        idempotency_key: None,
        credential_owner: None,
        attribution: None,
        caller: None,
    });
    Ok(client.request::<SessionResult>(&open).await?.session)
}

async fn turn(
    client: &mut Client,
    state: &SessionState,
    options: &Options,
    line: Option<&CommandLine>,
    interrupts: &mut Signal,
) -> Result<SentReport, Stopped> {
    let session = state.session.clone();
    if state.parent.is_some() {
        return Err(Stopped::Refused(child_session()));
    }
    let follow = Call::EventsFollow(EventsFollowParams {
        session: session.clone(),
        from: state.next_position.saturating_sub(BEFORE),
        ceiling: None,
    });
    let followed = client.request::<EventsFollowResult>(&follow);
    unless_interrupted(interrupts, followed).await?;

    let run = match (in_flight(state), options.prompt.as_deref()) {
        // The harness resumed this run, or ended it, after it read the
        // state (RUN-25).
        (Some(run), None) => run,
        (_, Some(prompt)) => {
            let part = match line {
                Some(stated) => surfaces::command(stated, prompt)?,
                // The configuration names nobody whose command the prompt
                // is, so it authorizes nothing (RUN-26).
                None => PromptPart {
                    role: PromptRole::Context,
                    content: prompt.into(),
                    label: None,
                    evidence: None,
                    data: None,
                },
            };
            let prompt_confidentiality = match (&options.declaration, &options.profile) {
                (None, Some(ProfileChoice::Inline(profile))) => {
                    profile.prompt_confidentiality.clone()
                }
                _ => options.prompt_label(),
            };
            let start = Call::TurnStart(TurnStartParams {
                prompt_confidentiality,
                session: session.clone(),
                parts: vec![part],
                idempotency_key: None,
            });
            // The run may have started by the time of an interrupt, so the
            // response is waited for, and the interrupt cancels the run.
            client.request::<TurnResult>(&start).await?.run
        }
        (None, None) => {
            return Err(Stopped::Failed(
                "The session has no run in flight, and the command states no prompt.".into(),
            ));
        }
    };
    client.report(&session, &run, interrupts).await
}

fn in_flight(state: &SessionState) -> Option<RunId> {
    use harness_records::RunStatus;
    state
        .run
        .as_ref()
        .filter(|run| {
            matches!(
                run.status,
                RunStatus::Created | RunStatus::Running | RunStatus::Awaiting { .. }
            )
        })
        .map(|run| run.run.clone())
}

/// The status `run` exits with where it was interrupted and has no report:
/// that of a canceled run (RUN-23).
pub(crate) const INTERRUPTED: u8 = 3;

/// The status `run` exits with (RUN-23).
pub(crate) fn status(outcome: &SentRunOutcome) -> u8 {
    match outcome {
        SentRunOutcome::Completed { .. } => 0,
        SentRunOutcome::Failed { .. } => 1,
        SentRunOutcome::Cancelled => INTERRUPTED,
    }
}

fn line<T: Serialize>(value: &T) -> String {
    serde_json::to_string(value).unwrap_or_else(|error| format!("{:?}", error.to_string()))
}

/// Prints how the run ended: its result or its last message on standard
/// output, or the whole report where `json` asks for it, and a failure as one
/// JSON object on standard error (RUN-23).
pub(crate) fn print(report: &SentReport, json: bool) {
    if json {
        println!("{}", line(report));
    }
    match &report.outcome {
        SentRunOutcome::Completed {
            result, message, ..
        } if !json => match (result, message) {
            (Some(result), _) => println!("{result}"),
            (None, Some(message)) => println!("{message}"),
            (None, None) => {}
        },
        SentRunOutcome::Failed { failure } => eprintln!("{}", line(failure)),
        _ => {}
    }
}

/// The path a `--profile-file` names, read as a profile.
pub(crate) fn profile_file(path: &Path) -> Result<ProfileChoice, String> {
    let bytes = crate::private::read(path, crate::private::Exposure::Read)?
        .ok_or_else(|| format!("There is no file {}.", path.display()))?;
    Ok(ProfileChoice::Inline(Box::new(crate::home::parse(
        path, &bytes,
    )?)))
}

#[cfg(test)]
mod tests {
    use harness_kit::{
        binary,
        driver::Setup,
        gateway::{Gateway, Script},
        names::NameTable,
        scenario::{Tier, kit_base_profile},
        temp::TempDir,
        wire::WireFormat,
    };
    use serde_json::json;

    use super::*;

    const LIMIT: Duration = Duration::from_secs(60);

    /// A home whose gateway follows `steps`, and the profile of its sessions.
    struct Place {
        gateway: Gateway,
        profile: harness_records::Profile,
        home: Home,
        configuration: Configuration,
        _root: TempDir,
    }

    impl Place {
        fn new(steps: serde_json::Value) -> Self {
            let script: Script =
                serde_json::from_value(json!({ "format": WireFormat::Responses, "steps": steps }))
                    .unwrap();
            let gateway = Gateway::start(script, NameTable::same()).unwrap();
            let root = TempDir::new("run").unwrap();
            let workspace = root.path().join("workspace");
            std::fs::create_dir(&workspace).unwrap();
            let profile = binary::placed(&kit_base_profile().unwrap(), &workspace);
            let place = binary::prepare(&Setup {
                tier: Tier::First,
                profile: &profile,
                profiles: &Default::default(),
                gateway: gateway.url().trim_end_matches('/'),
                format: WireFormat::Responses,
                gateways: json!({ &profile.model.gateway: { "credential": { "kind": "none" } } })
                    .as_object()
                    .unwrap(),
                workspace: &workspace,
                state: root.path(),
                halt_after_events: None,
            })
            .unwrap();
            let home = Home::open(Some(place.home().to_owned())).unwrap();
            let configuration = home.configuration().unwrap();
            Self {
                gateway,
                profile,
                home,
                configuration,
                _root: root,
            }
        }

        /// The options of a command that opens a session and says hello.
        fn hello(&self) -> Options {
            Options {
                profile: Some(ProfileChoice::Inline(Box::new(self.profile.clone()))),
                prompt: Some("Say hello.".into()),
                ..Options::default()
            }
        }

        /// Runs the command in a runtime of its own, whose end lets go of the
        /// store, and fails where the command does not end.
        fn run(&self, options: Options) -> Result<Ended, Stopped> {
            let runtime = tokio::runtime::Runtime::new().unwrap();
            runtime.block_on(async {
                tokio::time::timeout(LIMIT, run(&self.home, &self.configuration, options))
                    .await
                    .expect("the command ends")
            })
        }
    }

    #[test]
    fn run_25_the_run_in_flight_of_a_session_is_resumed_and_reported() {
        let hello = json!({ "message": { "text": "Hello." } });
        let place = Place::new(json!([{ "respond": hello, "hold": true }, { "respond": hello }]));
        let (gateway, home, configuration) = (&place.gateway, &place.home, &place.configuration);

        // The end of the first runtime ends every task that holds the store,
        // with the run in flight.
        let options = place.hello();
        let first = tokio::runtime::Runtime::new().unwrap();
        let (session, started) = first.block_on(async {
            let (mut client, service) = connected(home, configuration, &options).await.unwrap();
            let session = session(&mut client, &options).await.unwrap().session;
            let start = Call::TurnStart(TurnStartParams {
                prompt_confidentiality: None,
                session: session.clone(),
                parts: vec![PromptPart {
                    role: PromptRole::Context,
                    content: "Say hello.".into(),
                    label: None,
                    evidence: None,
                    data: None,
                }],
                idempotency_key: None,
            });
            let started: TurnResult = client.request(&start).await.unwrap();
            assert!(gateway.wait_for_requests(1, LIMIT));
            service.unwrap().stop().await.unwrap();
            (session, started.run)
        });
        drop(first);

        let options = Options {
            session: Some(session.clone()),
            ..Options::default()
        };
        let next = tokio::runtime::Runtime::new().unwrap();
        next.block_on(async {
            let (mut client, service) = connected(home, configuration, &options).await.unwrap();
            let mut interrupts = signal(SignalKind::interrupt()).unwrap();
            let ended = one_turn(&mut client, &options, None, &mut interrupts)
                .await
                .unwrap();
            assert_eq!(ended.report.run, started);
            assert!(matches!(
                ended.report.outcome,
                SentRunOutcome::Completed { message: Some(message), .. } if message == "Hello."
            ));
            service.unwrap().stop().await.unwrap();
        });
    }

    #[test]
    fn run_23_a_store_that_fails_ends_the_command_and_leaves_the_run_in_flight() {
        let hello = json!({ "respond": { "message": { "text": "Hello." } } });
        let place = Place::new(json!([hello, hello]));
        place.run(place.hello()).unwrap();
        let root = place.home.work_root(&place.configuration);
        rusqlite::Connection::open(root.join(harness_store::STORE_FILE))
            .unwrap()
            .execute_batch(
                "CREATE TRIGGER refuse_response BEFORE INSERT ON event
                 WHEN NEW.kind = 'model-message' BEGIN
                     SELECT RAISE(ABORT, 'refused response');
                 END;",
            )
            .unwrap();

        let stopped = place.run(place.hello()).unwrap_err();
        let Stopped::Failed(reason) = stopped else {
            panic!("{stopped:?}");
        };
        assert!(reason.contains("stays in flight"), "{reason}");
        assert!(reason.contains("refused response"), "{reason}");
        assert_eq!(place.gateway.recorded().len(), 2);
        let store = harness_store::Store::open(&root, Default::default()).unwrap();
        assert_eq!(store.sessions_in_flight().unwrap().len(), 1);
    }
}
