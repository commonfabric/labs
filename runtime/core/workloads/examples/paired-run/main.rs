//! Repeats the pattern tests in browser cores on a real server, and compares
//! what each press shows before the server's answer with what it shows after.

mod compare;
mod page;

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
use commonfabric_core_workloads::pattern_test::{Fixture, create_spaces, role_of};
use compare::{Class, compare};
use page::{Caller, Element, Page, Result, debug, now_ms};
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
struct Record {
    file: String,
    test: String,
    line: usize,
    step: String,
    class: String,
    outcome: Option<String>,
    /// What the browser lacked to show the whole result itself.
    lacks: Option<String>,
    detail: Vec<String>,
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

struct Run<'a> {
    fixture: Fixture<'a>,
    addr: SocketAddr,
    pages: BTreeMap<(usize, usize), Page>,
    callers: BTreeMap<usize, Caller>,
    typed: HashMap<(usize, usize, String), Value>,
}

/// A press and what the page showed for it.
struct Press {
    class: Class,
    outcome: Option<String>,
    lacks: Option<String>,
    detail: Vec<String>,
}

/// What a step gave.
enum Step {
    Pressed(Press),
    Silent,
}

impl Run<'_> {
    async fn page(&mut self, session: usize, instance: usize) -> Result<&mut Page> {
        if !self.pages.contains_key(&(session, instance)) {
            let (id, view) = self
                .fixture
                .page(instance)
                .ok_or("the pattern has no view")?;
            let key = self.fixture.signer(session);
            let page = Page::open(self.addr, key, self.fixture.space(), (id, view.0)).await?;
            self.pages.insert((session, instance), page);
        }
        Ok(self.pages.get_mut(&(session, instance)).expect("a page"))
    }

    async fn caller(&mut self, session: usize) -> Result<&mut Caller> {
        if !self.callers.contains_key(&session) {
            let caller = Caller::open(self.addr, self.fixture.signer(session)).await?;
            self.callers.insert(session, caller);
        }
        Ok(self.callers.get_mut(&session).expect("a connection"))
    }

    /// Lets every open page see what the last step changed.
    async fn sync(&mut self) -> Result<()> {
        for page in self.pages.values_mut() {
            page.sync().await?;
        }
        Ok(())
    }

    /// Names what the browser lacked for a press.
    fn lacks(&self, instance: usize, unpredicted: Option<Unpredicted>) -> String {
        match unpredicted {
            Some(Unpredicted::Part) => "a part that the server draws".into(),
            Some(Unpredicted::Inputs(ids)) => {
                let name = |id| self.fixture.input(instance, id).unwrap_or("another plan's");
                let names: Vec<_> = ids.into_iter().map(name).collect();
                format!("inputs: {}", names.join(", "))
            }
            Some(Unpredicted::Verb) => "a verb of an instance".into(),
            Some(Unpredicted::Server) => "work of the server".into(),
            Some(Unpredicted::Rows) => "rows or labels".into(),
            None => "a view that the server finishes".into(),
        }
    }

    async fn press(
        &mut self,
        session: usize,
        control: &Control,
        value: Option<Value>,
        at: Option<[f64; 2]>,
    ) -> Result<Step> {
        let key = (session, control.instance, control.name.clone());
        if let Some(value) = &value {
            self.typed.insert(key.clone(), value.clone());
        }
        let typed = self.typed.get(&key).cloned();
        let page = self.page(session, control.instance).await?;
        let index = find(page, &control.role, &control.name)?;
        let element = &page.view.elements[index];
        let has = |event: &&str| element.events.iter().any(|it| it == event);
        let events: &[&str] = match &value {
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
        let Some(event) = events.iter().find(|event| has(event)).copied() else {
            return match value {
                Some(_) => Ok(Step::Silent),
                None => Err("the control has no event".into()),
            };
        };
        let sent = value.as_ref().or(typed.as_ref());
        let mut detail = json!({"value": sent, "text": sent, "message": sent});
        if let Some([x, y]) = at {
            detail["fractionX"] = json!(x);
            detail["fractionY"] = json!(y);
        }
        let before = page.view.clone();
        let message = page.dispatch(index, event, value.as_ref(), detail)?;
        let predicted = page.view.clone();
        if predicted.wait.is_some() {
            return Err("the press waits".into());
        }
        let Some(message) = message else {
            if predicted.refused {
                return Err("the browser refused the press".into());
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
        let unpredicted = page.unpredicted().cloned();
        let answer = page.settle(message).await?;
        // The test would have failed at a refusal that it does not expect.
        if let page::Outcome::Refused { reason, .. } = &answer.outcome {
            return Err(format!("the server refused the press: {reason:?}"));
        }
        let outcome = debug(&answer.outcome);
        let outcome = outcome.split([' ', '{', '(']).next().unwrap_or_default();
        let (class, detail) = compare(
            &before.elements,
            &predicted.elements,
            &answer.settled.elements,
        );
        let lacks = matches!(class, Class::Waited | Class::Partly | Class::Different)
            .then(|| self.lacks(control.instance, unpredicted));
        Ok(Step::Pressed(Press {
            class,
            outcome: Some(outcome.into()),
            lacks,
            detail,
        }))
    }

    async fn repeat(&mut self, action: &Action) -> Result<Step> {
        match action {
            Action::Wait(_) => Err("the server has its own clock".into()),
            Action::Mock(..) => Err("the server has no mocks".into()),
            Action::See(..) => Ok(Step::Silent),
            Action::Activate(session, control, activation) => {
                let (value, at) = match activation {
                    Activation::Lacks => return Ok(Step::Silent),
                    Activation::Fill(value) => (Some(self.fixture.value(*session, value)?), None),
                    Activation::Press(at) => (None, *at),
                };
                self.press(*session, control, value, at).await
            }
            Action::Send(session, target, event, expected, review) => {
                if review.is_some() {
                    return Err("a reviewed action".into());
                }
                if target.name == "[UI]" {
                    return Err("a press with an expected refusal".into());
                }
                let id: [u8; 16] = random().map_err(debug)?;
                let bytes = self
                    .fixture
                    .call(*session, target, event, id.to_vec(), now_ms())?;
                // Values of the session belong to the page. Without a view, or
                // for a person who may only call, there is no page. A page
                // reads the number of a verb as that of a handler if both exist.
                let shared = self.fixture.is_handler(target)?;
                let answer = match self.page(*session, target.instance).await {
                    Ok(page) if !shared => page.settle(bytes).await?.outcome,
                    _ => self.caller(*session).await?.call(bytes).await?,
                };
                let committed = matches!(answer, page::Outcome::Committed { .. });
                if committed == matches!(expected, Outcome::Commit) {
                    Ok(Step::Silent)
                } else {
                    Err(format!("the server answered a call with {answer:?}"))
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

    fn record(
        &self,
        step: Option<&commonfabric_core_ir::pattern_test::Step>,
        class: &str,
    ) -> Record {
        Record {
            file: self.plan.file.clone(),
            test: self.test.name.clone(),
            line: step.map_or(1, |step| step.line),
            step: step.map_or(String::new(), |step| step.source.clone()),
            class: class.into(),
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
                let mut failed = self.record(None, "not-opened");
                failed.detail.push(error);
                return vec![failed];
            }
        };
        let mut run = Run {
            fixture,
            addr,
            pages: BTreeMap::new(),
            callers: BTreeMap::new(),
            typed: HashMap::new(),
        };
        let mut records = vec![];
        for step in &self.test.steps {
            let result = run.repeat(&step.action).await;
            records.extend(match result {
                Ok(Step::Silent) => None,
                Ok(Step::Pressed(press)) => {
                    let name = serde_json::to_value(press.class).expect("a name");
                    Some(Record {
                        outcome: press.outcome,
                        lacks: press.lacks,
                        detail: press.detail,
                        ..self.record(Some(step), name.as_str().expect("a name"))
                    })
                }
                Err(error) => {
                    let mut missed = self.record(Some(step), "not-reached");
                    missed.detail.push(error);
                    Some(missed)
                }
            });
            if let Err(error) = run.sync().await {
                let mut lost = self.record(Some(step), "lost");
                lost.detail.push(error);
                records.push(lost);
                break;
            }
            if run.fixture.step(&step.action).is_err() {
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

fn main() -> Result<()> {
    let files: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    let cores = std::thread::available_parallelism().map_or(4, |n| n.get());
    let started = std::time::Instant::now();
    let phase = |name: &str| eprintln!("{:6.1} s {name}", started.elapsed().as_secs_f32());
    let plans: Vec<TestPlan> = parallel(&files, cores, |file| match compile_test_file(file) {
        Ok(plan) => Some(TestPlan {
            file: file.display().to_string(),
            ..plan
        }),
        Err(errors) => {
            eprintln!("{}: {errors:?}", file.display());
            None
        }
    })
    .into_iter()
    .flatten()
    .collect();
    phase("compiled");
    let jobs: Vec<Job> = plans
        .iter()
        .flat_map(|plan| plan.tests.iter().map(|test| Job::new(plan, test)))
        .collect();
    let dir = tempfile::tempdir().map_err(debug)?;
    let spaces = dir.path().join("spaces");
    let tests: Vec<_> = jobs.iter().map(|job| (job.test, job.seed)).collect();
    create_spaces(&spaces, &tests)?;
    phase("created");
    let stores = parallel(&jobs, 16, |job| {
        Fixture::install(job.plan, job.test, job.seed, &spaces)
    });
    phase("installed");
    let jobs: Vec<_> = jobs.into_iter().zip(stores).collect();
    let host = tokio::runtime::Runtime::new().map_err(debug)?;
    let (addr, stop) = host.block_on(serve(dir.path()))?;
    parallel(&jobs, cores, |(job, store)| {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("a runtime");
        let records = runtime.block_on(job.run(store.clone(), addr));
        for record in records {
            println!("{}", serde_json::to_string(&record).expect("a line"));
        }
    });
    phase("repeated");
    let _ = stop.send(());
    host.shutdown_background();
    Ok(())
}
