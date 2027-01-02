//! Repeats the pattern tests in browser cores on a real server, and compares
//! what each press shows before the server's answer with what it shows after.

use super::{
    compare::{Class, compare},
    page::{self, Caller, Element, Page, Result, debug, now_ms},
};
use commonfabric_core_client::random;
use commonfabric_core_compiler::compile_test_file;
use commonfabric_core_exec::client::Unpredicted;
use commonfabric_core_identity::SigningKey;
use commonfabric_core_ir::{bundle::content_hash, pattern_test::*};
use commonfabric_core_server::{
    auth::Auth,
    compile::{CompileConfig, CompileMode},
    http::serve_directory,
};
use commonfabric_core_store::schema::outcome::Minted;
use commonfabric_core_workloads::pattern_test::{Fixture, create_spaces, role_of};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashMap},
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};
use tokio::{net::TcpListener, sync::oneshot};

/// One press, or one step that this program cannot repeat.
#[derive(serde::Serialize)]
pub struct Record {
    pub file: String,
    pub test: String,
    pub line: usize,
    pub step: String,
    pub class: Class,
    pub outcome: Option<String>,
    /// What the browser lacked to show the whole result itself.
    pub lacks: Option<&'static str>,
    pub detail: Vec<String>,
}

async fn serve(root: &Path) -> Result<(SocketAddr, oneshot::Sender<()>)> {
    std::fs::create_dir_all(root.join("public")).map_err(debug)?;
    let auth = Auth::new(SigningKey::from_seed(&[99; 32]), Default::default()).map_err(debug)?;
    let listener = TcpListener::bind("127.0.0.1:0").await.map_err(debug)?;
    let addr = listener.local_addr().map_err(debug)?;
    let (stop, done) = oneshot::channel::<()>();
    let served = serve_directory(
        listener,
        root.join("public"),
        auth,
        root.join("spaces"),
        Default::default(),
        CompileConfig {
            mode: CompileMode::InProcess,
            ..Default::default()
        },
        async {
            let _ = done.await;
        },
    );
    tokio::spawn(async {
        if let Err(error) = served.await {
            eprintln!("The server stopped: {error:?}");
        }
    });
    Ok((addr, stop))
}

fn role(element: &Element) -> &str {
    if let Some(role) = element.attributes.get("role") {
        return role;
    }
    let interactive = element.properties.get("interactive") == Some(&json!(true));
    role_of(&element.tag, interactive)
}

fn name(element: &Element) -> String {
    let label = element.attributes.get("aria-label").map(String::as_str);
    let shown = element.properties.get("label").and_then(Value::as_str);
    let text = Some(element.text.as_str()).filter(|text| !text.trim().is_empty());
    let name = label.filter(|label| !label.trim().is_empty());
    let name = name.or(text).or(shown).unwrap_or_default();
    name.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn find(page: &Page, wanted_role: &str, wanted: &str) -> Result<usize> {
    let elements = page.view.elements.iter().enumerate();
    let mut found = elements.filter(|(_, element)| {
        role(element) == wanted_role && name(element) == wanted
            || wanted.is_empty() && element.tag == wanted_role
    });
    let Some((index, _)) = found.next() else {
        let shown = page.view.elements.iter();
        let shown = shown.filter(|element| !element.events.is_empty());
        let shown: Vec<_> = shown.map(|e| format!("{} {}", role(e), name(e))).collect();
        return Err(format!("control not found among {shown:?}"));
    };
    match found.next() {
        Some(_) => Err("ambiguous control".into()),
        None => Ok(index),
    }
}

/// Names what the browser lacked for a press.
fn lacks(unpredicted: Option<Unpredicted>) -> &'static str {
    match unpredicted {
        Some(Unpredicted::Part) => "a part that the server draws",
        Some(Unpredicted::Inputs) => "rows behind inputs of the handler",
        Some(Unpredicted::Verb) => "a verb of an instance",
        Some(Unpredicted::Server) => "work of the server",
        Some(Unpredicted::Rows) => "rows or labels",
        None => "a view that the server finishes",
    }
}

struct Run<'a> {
    fixture: Fixture<'a>,
    addr: SocketAddr,
    pages: BTreeMap<(usize, usize), Page>,
    callers: BTreeMap<usize, Caller>,
    typed: HashMap<(usize, usize, String), Value>,
    /// What the event of the last step created on the server.
    created: Vec<Minted>,
}

/// A press and what the page showed for it.
struct Press {
    class: Class,
    outcome: Option<String>,
    lacks: Option<&'static str>,
    detail: Vec<String>,
}

/// What a step gave.
enum Step {
    Pressed(Press),
    Silent,
}

/// Why a step gave nothing.
enum Stop {
    /// The program cannot repeat the step, or does not find what it needs.
    LeftOut(String),
    /// The server, the page or the connection failed.
    Failed(String),
}

impl From<String> for Stop {
    fn from(error: String) -> Self {
        Self::Failed(error)
    }
}

fn left_out<T>(reason: impl Into<String>) -> std::result::Result<T, Stop> {
    Err(Stop::LeftOut(reason.into()))
}

impl Run<'_> {
    /// The page of a person, unless the pattern has no view.
    async fn page(&mut self, session: usize, instance: usize) -> Result<Option<&mut Page>> {
        if !self.pages.contains_key(&(session, instance)) {
            let Some((id, view)) = self.fixture.page(instance) else {
                return Ok(None);
            };
            let key = self.fixture.signer(session);
            let page = Page::open(self.addr, key, self.fixture.space(), (id, view.0)).await?;
            self.pages.insert((session, instance), page);
        }
        Ok(self.pages.get_mut(&(session, instance)))
    }

    async fn caller(&mut self, session: usize) -> Result<&mut Caller> {
        if !self.callers.contains_key(&session) {
            let caller = Caller::open(self.addr, self.fixture.signer(session)).await?;
            self.callers.insert(session, caller);
        }
        Ok(self.callers.get_mut(&session).expect("a connection"))
    }

    /// Lets every open page see what the last step changed, and closes the pages
    /// of a person who left the space.
    async fn sync(&mut self) -> Result<()> {
        let mut closed = vec![];
        for (key, page) in &mut self.pages {
            if !page.sync().await? {
                closed.push(*key);
            }
        }
        self.pages.retain(|key, _| !closed.contains(key));
        Ok(())
    }

    async fn press(
        &mut self,
        session: usize,
        control: &Control,
        value: Option<Value>,
        at: Option<[f64; 2]>,
    ) -> std::result::Result<Step, Stop> {
        let key = (session, control.instance, control.name.clone());
        if let Some(value) = &value {
            self.typed.insert(key.clone(), value.clone());
        }
        let typed = self.typed.get(&key).cloned();
        if self.page(session, control.instance).await?.is_none() {
            return left_out("the pattern has no view");
        }
        let signer = self.fixture.signer(session);
        let page = self.pages.get_mut(&(session, control.instance));
        let page = page.expect("a page");
        let index = find(page, &control.role, &control.name).map_err(Stop::LeftOut)?;
        let element = &page.view.elements[index];
        let listens = |event: &&str| element.events.iter().any(|it| it == event);
        let expected: &[&str] = match &value {
            Some(_) => &["cf-input", "input", "change", "cf-change"],
            None => &[
                "cf-expand",
                "cf-click",
                "cf-send",
                "click",
                "submit",
                "cf-submit",
            ],
        };
        let events: Vec<_> = expected.iter().copied().filter(listens).collect();
        if events.is_empty() {
            return match value {
                Some(_) => Ok(Step::Silent),
                None => left_out("the control has no event"),
            };
        };
        let sent = value.as_ref().or(typed.as_ref());
        let mut detail = json!({"value": sent, "text": sent, "message": sent});
        if let Some([x, y]) = at {
            detail["fractionX"] = json!(x);
            detail["fractionY"] = json!(y);
        }
        let before = page.view.clone();
        let second = || (now_ms() / 1000.0) as u64;
        let pressed = second();
        let message = page.dispatch(index, &events, value.as_ref(), detail, signer);
        let message = message.await?;
        let predicted = page.view.clone();
        if predicted.wait.is_some() {
            return left_out("the press waits");
        }
        let Some(message) = message else {
            if predicted.refused {
                return left_out("the browser refused the press");
            }
            let (class, detail) =
                compare(&before.elements, &predicted.elements, &predicted.elements);
            return Ok(Step::Pressed(Press {
                class,
                outcome: None,
                lacks: None,
                detail,
            }));
        };
        let unpredicted = page.unpredicted();
        let answer = page.settle(message).await?;
        // The test would have failed at a refusal that it does not expect.
        if let page::Outcome::Refused { reason, .. } = &answer.reply.outcome {
            return left_out(format!("the server refused the press: {reason:?}"));
        }
        self.created = answer.reply.minted;
        let outcome = debug(&answer.reply.outcome);
        let outcome = outcome.split([' ', '{', '(']).next().unwrap_or_default();
        let (class, detail) = compare(
            &before.elements,
            &predicted.elements,
            &answer.settled.elements,
        );
        // The page and the server each read their own clock, so a time in the page
        // can differ.
        if class == Class::Different && second() != pressed && self.fixture.reads_time() {
            return left_out("the second changed before the answer");
        }
        let lacks = matches!(class, Class::Waited | Class::Partly | Class::Different)
            .then(|| lacks(unpredicted));
        Ok(Step::Pressed(Press {
            class,
            outcome: Some(outcome.into()),
            lacks,
            detail,
        }))
    }

    async fn repeat(&mut self, action: &Action) -> std::result::Result<Step, Stop> {
        match action {
            Action::Wait(_) => left_out("the server has its own clock"),
            Action::Mock(..) => left_out("the server has no mocks"),
            Action::See(..) => Ok(Step::Silent),
            Action::Activate(session, control, activation) => {
                let (value, at) = match activation {
                    Activation::Lacks => return Ok(Step::Silent),
                    Activation::Fill(value) => {
                        let value = self.fixture.value(*session, value);
                        (Some(value.map_err(Stop::LeftOut)?), None)
                    }
                    Activation::Press(at) => (None, *at),
                };
                self.press(*session, control, value, at).await
            }
            Action::Send(session, target, event, expected, review) => {
                if review.is_some() {
                    return left_out("a reviewed action");
                }
                if target.name == "[UI]" {
                    return left_out("a press with an expected refusal");
                }
                let id: [u8; 16] = random().map_err(debug)?;
                let call = self
                    .fixture
                    .call(*session, target, event, id.to_vec(), now_ms());
                let (bytes, names) = call.map_err(Stop::LeftOut)?;
                let space = self.fixture.address();
                // Values of the session belong to the page. Without a view, or
                // for a person who may only call, there is no page. A page
                // reads the number of a verb as that of a handler if both exist.
                let shared = self.fixture.is_handler(target)?;
                let reply = match self.page(*session, target.instance).await {
                    Ok(Some(page)) if !shared => {
                        page.look_up(&space, &names).await?;
                        page.settle(bytes).await?.reply
                    }
                    _ => {
                        let caller = self.caller(*session).await?;
                        caller.call(bytes, &space, &names).await?
                    }
                };
                let committed = matches!(reply.outcome, page::Outcome::Committed { .. });
                self.created = reply.minted;
                if committed == matches!(expected, Outcome::Commit) {
                    Ok(Step::Silent)
                } else {
                    let outcome = reply.outcome;
                    left_out(format!("the server answered a call with {outcome:?}"))
                }
            }
        }
    }
}

/// A test with the seed of its keys and of its space.
struct Job<'a> {
    plan: &'a TestPlan,
    test: &'a Test,
    seed: [u8; 32],
}

impl<'a> Job<'a> {
    fn new(plan: &'a TestPlan, test: &'a Test) -> Self {
        let seed = content_hash(format!("{} {}", plan.file, test.name).as_bytes());
        Self { plan, test, seed }
    }

    /// Whether a step of the test uses a control of a page.
    fn presses(&self) -> bool {
        let uses = |action: &Action| {
            matches!(
                action,
                Action::Activate(_, _, Activation::Fill(_) | Activation::Press(_))
            )
        };
        self.test.steps.iter().any(|step| uses(&step.action))
    }

    fn record(
        &self,
        step: Option<&commonfabric_core_ir::pattern_test::Step>,
        class: Class,
    ) -> Record {
        Record {
            file: self.plan.file.clone(),
            test: self.test.name.clone(),
            line: step.map_or(1, |step| step.line),
            step: step.map_or(String::new(), |step| step.source.clone()),
            class,
            outcome: None,
            lacks: None,
            detail: vec![],
        }
    }

    async fn run(&self, store: Result<[u8; 32]>, addr: SocketAddr) -> Vec<Record> {
        let fixture = store.and_then(|id| Fixture::open(self.plan, self.test, self.seed, id));
        let fixture = match fixture {
            Ok(fixture) => fixture,
            Err(error) => {
                return vec![Record {
                    detail: vec![error],
                    ..self.record(None, Class::Failed)
                }];
            }
        };
        let mut run = Run {
            fixture,
            addr,
            pages: BTreeMap::new(),
            callers: BTreeMap::new(),
            typed: HashMap::new(),
            created: vec![],
        };
        let mut records = vec![];
        for step in &self.test.steps {
            let mut failure = None;
            match run.repeat(&step.action).await {
                Ok(Step::Silent) => {}
                Ok(Step::Pressed(press)) => records.push(Record {
                    outcome: press.outcome,
                    lacks: press.lacks,
                    detail: press.detail,
                    ..self.record(Some(step), press.class)
                }),
                Err(Stop::LeftOut(reason)) => records.push(Record {
                    detail: vec![reason],
                    ..self.record(Some(step), Class::LeftOut)
                }),
                Err(Stop::Failed(error)) => failure = Some(error),
            }
            if failure.is_none() {
                failure = run.sync().await.err();
            }
            if let Some(error) = failure {
                records.push(Record {
                    detail: vec![error],
                    ..self.record(Some(step), Class::Failed)
                });
                break;
            }
            let created = std::mem::take(&mut run.created);
            if run.fixture.step(&step.action, &created).is_err() {
                break;
            }
        }
        records
    }
}

/// Applies `work` to each item, on `workers` threads, and keeps the order.
fn parallel<T: Sync, R: Send>(
    items: &[T],
    workers: usize,
    work: impl Fn(&T) -> R + Sync,
) -> Vec<R> {
    let next = AtomicUsize::new(0);
    let done = Mutex::new(Vec::with_capacity(items.len()));
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                loop {
                    let index = next.fetch_add(1, Ordering::Relaxed);
                    let Some(item) = items.get(index) else { break };
                    let result = work(item);
                    done.lock().expect("the results").push((index, result));
                }
            });
        }
    });
    let mut done = done.into_inner().expect("the results");
    done.sort_by_key(|(index, _)| *index);
    done.into_iter().map(|(_, result)| result).collect()
}

/// The number of presses of each class, and what the browser lacked for those
/// that it did not show whole.
pub fn table(records: &[Record]) -> String {
    let mut classes = BTreeMap::new();
    let mut lacks = BTreeMap::new();
    for record in records {
        *classes.entry(record.class).or_insert(0) += 1;
        if let Some(name) = record.lacks {
            *lacks.entry(name).or_insert(0) += 1;
        }
    }
    let mut lacks: Vec<_> = lacks.into_iter().collect();
    lacks.sort_by_key(|&(_, count)| std::cmp::Reverse(count));
    let classes = classes.iter().map(|(class, count)| {
        let class = serde_json::to_value(class).expect("a name");
        format!("{count:6} {}\n", class.as_str().expect("a name"))
    });
    let lacks = lacks
        .iter()
        .map(|(name, count)| format!("{count:6} lacked {name}\n"));
    classes.chain(lacks).collect()
}

/// Repeats the tests of these files, `workers` at a time, and returns what each
/// press showed.
pub fn repeat(files: &[PathBuf], workers: usize) -> Result<Vec<Record>> {
    let compile = |file: &PathBuf| match compile_test_file(file) {
        Ok(plan) => Ok(TestPlan {
            file: file.display().to_string(),
            ..plan
        }),
        Err(errors) => Err(format!("{}: {errors:?}", file.display())),
    };
    let plans = parallel(files, workers, compile);
    let plans = plans.into_iter().collect::<Result<Vec<_>>>()?;
    let jobs: Vec<Job> = plans
        .iter()
        .flat_map(|plan| plan.tests.iter().map(|test| Job::new(plan, test)))
        .filter(Job::presses)
        .collect();
    let dir = tempfile::tempdir().map_err(debug)?;
    let spaces = dir.path().join("spaces");
    let tests: Vec<_> = jobs.iter().map(|job| (job.test, job.seed)).collect();
    create_spaces(&spaces, &tests)?;
    // The steps before the first press wait for the disk most of the time.
    let stores = parallel(&jobs, 16, |job| {
        Fixture::install(job.plan, job.test, job.seed, &spaces)
    });
    let jobs: Vec<_> = jobs.into_iter().zip(stores).collect();
    let host = tokio::runtime::Runtime::new().map_err(debug)?;
    let (addr, stop) = host.block_on(serve(dir.path()))?;
    let records = parallel(&jobs, workers, |(job, store)| {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("a runtime");
        runtime.block_on(job.run(store.clone(), addr))
    });
    let _ = stop.send(());
    host.shutdown_background();
    Ok(records.into_iter().flatten().collect())
}
