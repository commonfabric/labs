//! Measures how the system's Home opens and answers a press, with its profiles
//! on this server and one of them on another.

use super::*;
use commonfabric_core_compiler::{
    CompileRequest, CompileResponse, CompiledPlan, LockMode, PlanLock, compile_in_process,
};
use commonfabric_core_ir::plan::{HandlerId, TypeDef, ViewId};
use commonfabric_core_server::{
    directory::system::{HOME_ROOT, PROFILE_SOURCE},
    protocol::{Disposition, Outcome},
};
use commonfabric_core_store::binding::ROWS_READ;
use std::sync::atomic::Ordering;
use std::time::Instant;

/// Lists a profile, in an instance that is not the root of its space.
const HELPER: &str = r#"
import {pattern, handler, type PatternState, type InstanceRef, type Default} from "@commonfabric/pattern-language";
type Entry = {profile: InstanceRef<{profile?: {displayName: string}}>};
type State = {profiles: Default<Entry[], []>};
const add = handler<Entry,State>(({profile},s)=>{s.profiles.push({profile});});
export const Page = pattern((s: PatternState<State>)=>({add: add(s), count: s.profiles.length}));
"#;

const TABS: [&str; 2] = ["spaces", "profile"];

/// The system's Home, which starts at `tab`.
fn home(tab: &str) -> (BTreeMap<String, String>, Box<CompiledPlan>) {
    let mut modules = HOME_ROOT.request.modules.clone();
    let model = modules.get_mut("model.ts").unwrap();
    let from = "tab: PerSession<Private<Default<string, \"spaces\">>>";
    assert!(model.contains(from));
    *model = model.replace(from, &from.replace("spaces", tab));
    let request = CompileRequest {
        entry: "main.tsx".into(),
        modules: modules.clone(),
        lock: Some(HOME_ROOT.compiled.updated_lock.clone()),
        edits: Default::default(),
        lock_mode: LockMode::Check,
        limits: Default::default(),
    };
    match compile_in_process(&request) {
        CompileResponse::Analyzed {
            executable: Some(plan),
            ..
        } => (modules, plan),
        other => panic!("{other:?}"),
    }
}

fn contains(render: &[u8], text: &str) -> usize {
    let text: Vec<_> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let parts = render.windows(text.len());
    parts.filter(|part| *part == text).count()
}

fn shown(times: &mut [Duration]) -> String {
    if times.is_empty() {
        return "never".into();
    }
    times.sort();
    let ms = |time: Duration| time.as_secs_f64() * 1000.0;
    let (middle, last) = (times[times.len() / 2], times[times.len() - 1]);
    format!("{:.1} (max {:.1})", ms(middle), ms(last))
}

struct Real {
    pair: Pair,
    lock: PlanLock,
    profiles: usize,
    presses: usize,
}

/// An open page.
struct Opened {
    session: Session,
    core: Core,
    received: u64,
    seen: BTreeSet<usize>,
    profiles: usize,
    /// The texts in place of a name in the first paint.
    instead: String,
    bytes: usize,
    /// The rows that the servers had read when the opening began, and until its
    /// first message.
    rows: [u64; 2],
}

impl Opened {
    /// Paints the next message. Returns it, and what it paints.
    async fn paint(&mut self, limit: Duration) -> Option<(ServerMessage, Vec<u8>)> {
        loop {
            let bytes = timeout(limit, self.session.receive()).await.ok()?;
            self.bytes += bytes.len();
            let message = ServerMessage::decode_positioned(&bytes).unwrap().0;
            if let Some(render) = self.deliver(message.clone()) {
                return Some((message, render));
            }
        }
    }

    fn deliver(&mut self, mut message: ServerMessage) -> Option<Vec<u8>> {
        self.received += 1;
        match &mut message {
            ServerMessage::First(first) => first.seq = self.received,
            ServerMessage::Frame(frame) => frame.seq = self.received,
            ServerMessage::Refusal(refusal) => panic!("No page: {:?}", refusal.reason),
            _ => {
                self.received -= 1;
                return None;
            }
        }
        let render = paint(&mut self.core, &message);
        for n in 0..self.profiles {
            if contains(&render, &format!("Person {n:02}")) > 0 {
                self.seen.insert(n);
            }
        }
        Some(render)
    }
}

impl Real {
    async fn new(tab: &str, near: usize, far: usize) -> Self {
        let (modules, compiled) = home(tab);
        let lock = compiled.updated_lock;
        let mut pair = Pair::start_with("source", HOME, PROFILE).await;
        let mut owner = pair.consumer.client(OWNER).await;
        let lineage: [u8; 32] = hex::decode(&lock.lineage).unwrap().try_into().unwrap();
        let created = owner.create(true, Some(lineage), [200; 32]).await.unwrap();
        let base = parse_lenient(created["space_instance"].as_str().unwrap(), None).unwrap();
        let save = Save {
            bundle: SourceBundle {
                entry: "main.tsx".into(),
                modules,
                lock: Some(lock.to_json().unwrap().into_bytes()),
            },
            condition: Condition::First,
            check: false,
            update_lock: false,
            edits: vec![],
            event_id: [201; 32],
        };
        let saved = owner.send_save(&base, save).await.unwrap();
        assert_eq!(saved["status"], "committed", "{saved}");
        let input = lock.principal_input("owner").unwrap();
        let args = json!({
            "lineage": lock.lineage,
            "bindings": {input.to_string(): did(&id(OWNER))},
            "root": true,
            "initial": hex::encode(b"[]"),
        });
        let reply = call(&mut owner, &format!("{base}/instantiate"), args, 202).await;
        pair.home = Installed {
            instance: parse_lenient(reply["instance"].as_str().unwrap(), None).unwrap(),
            base,
        };
        let plan = decode_executable(&compiled.plan_bytes).unwrap();
        pair.plan = (plan, PlanHash(compiled.plan_hash));

        for n in 0..near {
            let event = 60 + 4 * n as u8;
            let made = pair.consumer.install(&mut owner, event, PROFILE_SOURCE);
            let made = made.await;
            let name = json!({"displayName": format!("Person {n:02}")});
            let rename = format!("{}/rename", made.instance);
            call(&mut owner, &rename, name, event + 3).await;
            let target = made.instance.to_string();
            let args = json!({"root": target, "target": target});
            let add = format!("{}/addProfile", pair.home.instance);
            call(&mut owner, &add, args, 210 + n as u8).await;
        }
        let mut real = Self {
            pair,
            lock,
            profiles: near + far,
            presses: 0,
        };
        for n in near..near + far {
            let event = 60 + 4 * n as u8;
            let pair = &mut real.pair;
            let made = pair.source.install(&mut pair.owner, event, PROFILE_SOURCE);
            let made = made.await;
            let name = json!({"displayName": format!("Person {n:02}")});
            let rename = format!("{}/rename", made.instance);
            call(&mut pair.owner, &rename, name, event + 3).await;
            pair.cluster.serve(made.space(), "source", 1);
            let elsewhere = made.name().to_owned();
            pair.consumer.gate.seen.lock().unwrap().insert(elsewhere);
            // The root takes only an instance that the session has seen. An
            // instance that is not the root shows it first.
            let base = &pair.home.base;
            let helper = pair.consumer.instance(&mut owner, base, 240, HELPER).await;
            let evidence = pair.consumer.evidence(OWNER);
            let session = pair
                .consumer
                .session(&evidence, OWNER, &ClientKind::Row, &helper);
            let mut session = session.await;
            let target = Argument::ExternalInstance {
                space: made.space(),
                instance: made.row(),
            };
            let shown = vec![("profile", target.clone())];
            session.call("add", shown, 1).await;
            session.committed().await;
            session.act_on(&pair.home).await;
            let root = Argument::Text(made.instance.to_string().as_str().into());
            let fields = vec![("root", root), ("target", target)];
            session.call("addProfile", fields, 2).await;
            session.committed().await;
        }
        drop(owner);
        real
    }

    /// Sends an event of the page to its handler `name`.
    async fn event(
        &self,
        session: &mut Session,
        name: &str,
        arguments: BTreeMap<&str, Argument>,
        n: usize,
    ) {
        let (plan, _) = &self.pair.plan;
        let mut names = self.lock.handlers.active.iter();
        let handler = names.find(|(path, _)| path.ends_with(&format!("#{name}")));
        let (_, handler) = handler.unwrap_or_else(|| panic!("{:?}", self.lock.handlers.active));
        let definition = &plan.handlers[&HandlerId(*handler)];
        let TypeDef::Row { fields } = &plan.types[definition.argument_row_type.0 as usize] else {
            panic!("A handler takes a row")
        };
        // An instance goes to the field that takes one. The others have their
        // numbers in the order of their names.
        let takes_instance = |mut ty: commonfabric_core_ir::plan::TypeId| {
            loop {
                match &plan.types[ty.0 as usize] {
                    TypeDef::Optional { value } => ty = *value,
                    def => return matches!(def, TypeDef::Reference { .. }),
                }
            }
        };
        let mut sent = BTreeMap::new();
        for argument in arguments.into_values() {
            let instance = matches!(argument, Argument::ExternalInstance { .. });
            let mut free = fields.iter().filter(|(id, field)| {
                !sent.contains_key(&id.0) && takes_instance(field.ty) == instance
            });
            let (id, _) = free.next().unwrap_or_else(|| panic!("{fields:?}"));
            let id = id.0;
            sent.insert(id, argument);
        }
        let handler = definition.exported_verb.map_or(*handler, |id| id.0);
        session.send_event(handler, &sent, 100 + n as u8).await;
    }

    /// Closes the space of the Home, so that the next session opens it.
    async fn close(&self) {
        let name = self.pair.home.name();
        self.pair.consumer.gate.seal(name);
        self.pair.consumer.spaces.evict_space(name).await.unwrap();
        self.pair.consumer.gate.open(name, 1);
    }

    /// Opens the page. Returns the time to the first message and until it is
    /// painted.
    async fn open(&self) -> (Opened, [Duration; 2]) {
        let view = self.lock.views.active["entry#Home.[UI]"];
        let mut opened = Opened {
            session: self.pair.session_of(OWNER, &browser()).await,
            core: Core::default(),
            received: 0,
            seen: Default::default(),
            profiles: self.profiles,
            instead: String::new(),
            bytes: 0,
            rows: [0; 2],
        };
        let before = ROWS_READ.load(Ordering::Relaxed);
        let start = Instant::now();
        opened.session.open(ViewId(view).0).await;
        let bytes = opened.session.receive().await;
        let first = start.elapsed();
        opened.rows = [before, ROWS_READ.load(Ordering::Relaxed) - before];
        opened.bytes = bytes.len();
        let page = ServerMessage::decode_positioned(&bytes).unwrap().0;
        assert!(matches!(page, ServerMessage::First(_)), "No page: {page:?}");
        let render = opened.deliver(page).unwrap();
        let painted = start.elapsed();
        let texts = [
            "Loading…",
            "Profile unavailable",
            "Unnamed profile",
            "No spaces yet",
        ];
        opened.instead = format!("{:?}", texts.map(|text| contains(&render, text)));
        (opened, [first, painted])
    }

    /// Measures openings and presses, and prints them.
    async fn measure(&mut self, case: &str, tab: &str, cold: bool, rounds: usize) {
        let (mut firsts, mut paints, mut names) = (vec![], vec![], vec![]);
        let (mut outcomes, mut updates) = (vec![], vec![]);
        let (mut bytes, mut update_bytes, mut seen, mut instead) = (0, 0, 0, String::new());
        let (mut rows, mut all_rows) = (vec![], vec![]);
        for round in 0..rounds {
            if cold {
                self.close().await;
            }
            let start = Instant::now();
            let (mut page, [first, painted]) = self.open().await;
            firsts.push(first);
            paints.push(painted);
            (bytes, instead) = (page.bytes, page.instead.clone());
            if tab == "profile" && (round < 2 || seen == self.profiles) {
                while page.seen.len() < self.profiles
                    && page.paint(Duration::from_secs(3)).await.is_some()
                {}
                if page.seen.len() == self.profiles {
                    names.push(start.elapsed());
                }
                seen = page.seen.len();
            }
            rows.push(page.rows[1]);
            all_rows.push(ROWS_READ.load(Ordering::Relaxed) - page.rows[0]);
            let presses = if round == 0 { rounds } else { 0 };
            for _ in 0..presses {
                self.presses += 1;
                let name = format!("Space {:04}", self.presses);
                let text = |text: &str| Argument::Text(text.into());
                let fields = [("did", text("")), ("name", text(&name))].into();
                let before = page.bytes;
                let start = Instant::now();
                self.event(&mut page.session, "addSpace", fields, self.presses)
                    .await;
                let (mut outcome, mut update) = (None, None);
                while outcome.is_none() || (tab == "spaces" && update.is_none()) {
                    let next = page.paint(Duration::from_secs(5)).await;
                    let Some((message, render)) = next else {
                        eprintln!("HOME {case}: nothing follows the press");
                        break;
                    };
                    if contains(&render, &name) > 0 {
                        update = Some(start.elapsed());
                    }
                    let ServerMessage::Frame(frame) = message else {
                        continue;
                    };
                    let mut settled = frame.replies.into_iter().chain(frame.outcomes);
                    if let Some(event) = settled.next() {
                        let fine = match &event.kind {
                            Outcome::Committed { .. } => true,
                            Outcome::Receipt(receipt) => {
                                matches!(receipt.disposition, Disposition::Committed { .. })
                            }
                            _ => false,
                        };
                        assert!(fine, "{:?}", event.kind);
                        outcome = Some(start.elapsed());
                    }
                }
                outcomes.extend(outcome);
                updates.extend(update);
                update_bytes = page.bytes - before;
            }
        }
        rows.sort_unstable();
        all_rows.sort_unstable();
        let (rows, all_rows) = (rows[rounds / 2], all_rows[rounds / 2]);
        eprintln!(
            "HOME {case}, {} ({rounds}): rows {rows} first, {all_rows} with the names; first {} ms, painted {} ms, {bytes} bytes, [loading, \
             unavailable, unnamed, no spaces] {instead}, names {seen} of {} after {} ms; press: \
             outcome {} ms, painted {} ms, {update_bytes} bytes",
            if cold { "cold" } else { "warm" },
            shown(&mut firsts),
            shown(&mut paints),
            self.profiles,
            shown(&mut names),
            shown(&mut outcomes),
            shown(&mut updates),
        );
    }
}

async fn case(tab: &'static str, near: usize, far: usize) {
    let mut real = Real::new(tab, near, far).await;
    let case = format!("tab {tab}, {near} here and {far} elsewhere");
    eprintln!("HOME {case} starts");
    // One round before the measurement.
    drop(real.open().await);
    real.measure(&case, tab, false, 15).await;
    real.measure(&case, tab, true, 7).await;
    if far > 0 {
        real.pair.cluster.hold(true);
        // The values of the other server end with their lease.
        tokio::time::sleep(LEASE + Duration::from_secs(5)).await;
        let case = format!("{case}, which does not answer");
        real.measure(&case, tab, false, 7).await;
        real.measure(&case, tab, true, 7).await;
        real.pair.cluster.servers.lock().unwrap().remove("source");
        real.pair.cluster.hold(false);
        let case = format!("{case} and then refuses connections");
        real.measure(&case, tab, true, 7).await;
    }
    real.pair.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn home_paths() {
    for tab in TABS {
        for profiles in [1, 5, 20] {
            for far in [0, 1] {
                // The browser's core stays on one thread.
                let tasks = tokio::task::LocalSet::new();
                let done = tasks.spawn_local(case(tab, profiles - far, far));
                if let Err(error) = tasks.run_until(done).await {
                    eprintln!("HOME tab {tab}, {profiles}, {far} elsewhere, failed: {error}");
                }
            }
        }
    }
}

/// Whether a root and another instance take a profile of another server that the
/// session names without having seen it, and show its name.
#[tokio::test(flavor = "multi_thread")]
async fn a_far_profile_at_a_root() {
    let pair = Pair::start().await;
    let mut owner = pair.consumer.client(OWNER).await;
    let root = pair.install_root(&mut owner, 60, HOME, false).await;
    for (name, on) in [("not root", pair.home.clone()), ("root", root)] {
        let evidence = pair.consumer.evidence(OWNER);
        let session = pair
            .consumer
            .session(&evidence, OWNER, &ClientKind::Row, &on);
        let mut session = session.await;
        session
            .call("add", vec![("profile", pair.reference())], 1)
            .await;
        let outcome = session.outcome().await;
        eprintln!("RESULT note  far | {name} | unseen, add: {outcome:?}");
        if matches!(outcome, Outcome::Rejected { .. }) {
            let n = if name == "root" { 240 } else { 244 };
            let helper = pair.consumer.instance(&mut owner, &on.base, n, HOME).await;
            session.act_on(&helper).await;
            session
                .call("add", vec![("profile", pair.reference())], 2)
                .await;
            session.committed().await;
            session.act_on(&on).await;
            session
                .call("add", vec![("profile", pair.reference())], 3)
                .await;
            eprintln!(
                "RESULT note  far | {name} | seen, add: {:?}",
                session.outcome().await
            );
        }
        session.follow("names").await;
        let shown = timeout(Duration::from_secs(20), session.shows("Ada")).await;
        eprintln!("RESULT note  far | {name} | shows Ada after: {shown:?}");
    }
    drop(owner);
    pair.stop().await;
}
