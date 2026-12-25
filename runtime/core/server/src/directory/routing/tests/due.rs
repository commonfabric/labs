//! Events that are sent at a time (LANG-145, VIEW-71).

use super::*;
use crate::directory::restore;
use commonfabric_core_exec::firing;
use commonfabric_core_ir::plan::{ExecutablePlan, PlanHash, RuleDef, RulePrincipal};
use commonfabric_core_store::{binding::DueEvent, members::Subject, schema::Value};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// The time that `add` sets, in the year 2096.
const AT: u64 = 4_000_000_000_000;

const REMINDERS: &str = r#"
import {pattern,handler,once,type PatternState,type Default} from "@commonfabric/pattern-language";
interface Task {text:string; list:string; due?:number}
interface State {tasks:Default<Task[],[]>; told:Default<{note:string}[],[]>}
const add=handler<void,State>((_,s)=>{s.tasks.push({text:"a",list:"garden",due:4000000000000});});
const past=handler<void,State>((_,s)=>{s.tasks.push({text:"past",list:"garden",due:1000});});
const rename=handler<void,State>((_,s)=>{for(const task of s.tasks) task.text="b";});
const move=handler<void,State>((_,s)=>{for(const task of s.tasks) task.list="work";});
const later=handler<void,State>((_,s)=>{for(const task of s.tasks) task.due=4000000001000;});
const clear=handler<void,State>((_,s)=>{for(const task of s.tasks) task.due=undefined;});
const remove=handler<void,State>((_,s)=>{for(const task of s.tasks) s.tasks.remove(task);});
const remind=handler<{task:Task;list:string},State>(({task,list},s)=>{s.told.push({note:list+" "+task.text});});
export const Tasks=pattern((s:PatternState<State>)=>{
 const send=remind(s);
 return {add:add(s),past:past(s),rename:rename(s),move:move(s),later:later(s),clear:clear(s),remove:remove(s),send,
 tasks:s.tasks.map(task=>({pending:once(send,{task,list:task.list},{at:task.due}).pending}))};
});"#;

/// The same with a call in the user scope.
fn personal() -> String {
    let mut code = REMINDERS.to_string();
    for (from, to) in [
        ("import {pattern,", "import {type PerUser,pattern,"),
        ("once(send,", "once<PerUser<string>>(send,"),
        ("+task.text});});", "+task.text}); return \"told\";});"),
    ] {
        assert_eq!(code.matches(from).count(), 1, "{from}");
        code = code.replace(from, to);
    }
    code
}

/// `check` runs once in each hour while `on` is true.
const CHECKS: &str = r#"
import {pattern,handler,every,type PatternState,type Default} from "@commonfabric/pattern-language";
interface State {on:Default<boolean,true>; told:Default<{note:string}[],[]>}
const turn=handler<void,State>((_,s)=>{s.on=!s.on;});
const check=handler<{},State>((_,s)=>{s.told.push({note:"checked"});});
export const Tasks=pattern((s:PatternState<State>)=>{
 const send=check(s);
 return {turn:turn(s),send,last:every({hours:1},send,s.on?{}:undefined).pending};
});"#;
const HOUR: u64 = 3_600_000;

/// The handler sets the time of the next event.
const DAILY: &str = r#"
import {pattern,handler,once,type PatternState,type Default} from "@commonfabric/pattern-language";
interface Task {day:number; due:number}
interface State {tasks:Default<Task[],[]>; told:Default<{note:string}[],[]>}
const add=handler<void,State>((_,s)=>{s.tasks.push({day:0,due:4000000000000});});
const remind=handler<{task:Task},State>(({task},s)=>{
 s.told.push({note:"reminded"}); task.day+=1; task.due+=86400000;
});
export const Tasks=pattern((s:PatternState<State>)=>{
 const send=remind(s);
 return {add:add(s),send,
 tasks:s.tasks.map(task=>({pending:once(send,{task},{key:task.day,at:task.due}).pending}))};
});"#;

/// Each check adds a row, and so does whoever may send. A row asks an agent.
const RUNS: &str = r#"
import {agent,every,handler,pattern,type AdmitsSender,type PatternState,type Default} from "@commonfabric/pattern-language";
interface State {rows:Default<{topic:string}[],[]>}
const offer=handler<AdmitsSender<void>,State>((_,s)=>{s.rows.push({topic:"offered"});});
const check=handler<{},State>((_,s)=>{s.rows.push({topic:"now"});});
export const Tasks=pattern((s:PatternState<State>)=>{
 const send=check(s);
 return {offer:offer(s),send,last:every({hours:1},send,{}).pending,
 runs:s.rows.map(row=>({pending:agent<string>({prompt:row.topic}).pending}))};
});"#;

fn time(ms: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_millis(ms)
}

struct Reminders {
    _dir: tempfile::TempDir,
    _host: Deployment,
    /// None only while a test starts the server again.
    directory: Option<super::super::super::Directory>,
    space: RuleSpace,
    first: Arc<Peer>,
    second: Arc<Peer>,
    submitted: std::cell::Cell<u8>,
}

impl Reminders {
    async fn new() -> HostResult<Self> {
        Self::with(REMINDERS).await
    }

    async fn with(code: &str) -> HostResult<Self> {
        Self::with_plan(code, |_| ()).await
    }

    async fn with_plan(code: &str, edit: impl FnOnce(&mut ExecutablePlan)) -> HostResult<Self> {
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (lease, first, out) = connect(&host);
        let (other, second, other_out) = connect_as(&host, AuthorityCase::Direct, 5);
        // The sessions stay open only so that their verbs can be called. The
        // space is parked before each wake.
        std::mem::forget((lease, out, other, other_out));
        let dir = tempfile::tempdir()?;
        let directory = Self::open(dir.path())?;
        let space = RuleSpace::install(&directory, &first, code, edit).await?;
        let this = Self {
            _dir: dir,
            _host: host,
            directory: Some(directory),
            space,
            first,
            second,
            submitted: Default::default(),
        };
        this.set_role(&this.second, Some(Role::Writer))?;
        // The space was parked before the calls of its instance were evaluated.
        this.wake(crate::lifecycle::now()).await?;
        Ok(this)
    }

    fn policy() -> super::super::super::CreationPolicy {
        super::super::super::CreationPolicy {
            default: Some(2),
            sender_role: true,
            stopped_timer: true,
            ..Default::default()
        }
    }

    fn open(path: &std::path::Path) -> HostResult<super::super::super::Directory> {
        super::super::super::Directory::open(path, Self::policy())
    }

    fn directory(&self) -> &super::super::super::Directory {
        self.directory.as_ref().unwrap()
    }

    fn path(&self) -> std::path::PathBuf {
        super::super::super::sharded_path(&self._dir.path().join("data"), self.space.id)
            .join("space.sqlite")
    }

    /// Changes the role of a person while the space is parked.
    fn set_role(&self, peer: &Peer, role: Option<Role>) -> HostResult<()> {
        self.directory().park_idle(Duration::ZERO)?;
        let mut store = Store::open(self.path())?;
        store.set_member(Subject::Principal(peer.session.principal), role)?;
        store.park()?;
        Ok(())
    }

    /// Calls a verb as `peer` and parks the space.
    async fn call(&self, peer: &Arc<Peer>, verb: &str) -> HostResult<()> {
        let shared = &self.directory().shared;
        self.submitted.set(self.submitted.get() + 1);
        let mut turn = shared.turn(self.space.id).await.unwrap();
        turn.slot.wake(shared, self.space.id)?;
        self.space
            .submit(shared, &mut turn, self.submitted.get(), peer, verb)?;
        drop(turn);
        self.settle().await
    }

    /// Installs a space that everybody can read, and stores a reference to its
    /// instance here.
    async fn connect(&self, code: &str) -> HostResult<RuleSpace> {
        use commonfabric_core_protocol::argument::Argument;
        let to = RuleSpace::install_seeded(self.directory(), &self.first, 9, code, |_| ()).await?;
        self.settle().await?;
        let data = self._dir.path().join("data");
        let path = super::super::super::sharded_path(&data, to.id).join("space.sqlite");
        let mut store = Store::open(path)?;
        store.set_member(Subject::Everyone, Some(Role::Reader))?;
        store.park()?;
        // A session can pass on only what the server has shown to it.
        self.first.ids.lock().unwrap().sent(to.id, to.instance);
        let reference = Argument::ExternalInstance {
            space: to.id,
            instance: to.instance,
        };
        let shared = &self.directory().shared;
        self.submitted.set(self.submitted.get() + 1);
        let event = (self.submitted.get(), &self.first);
        let mut turn = shared.turn(self.space.id).await.unwrap();
        turn.slot.wake(shared, self.space.id)?;
        self.space
            .submit_with(shared, &mut turn, event, "connect", Some(reference))?;
        drop(turn);
        self.settle().await?;
        Ok(to)
    }

    /// Calls a verb of the space as the first person, as a request does.
    async fn request(
        &self,
        verb: SpaceVerbId,
        arguments: BTreeMap<u32, crate::protocol::call::Value>,
    ) -> HostResult<()> {
        let shared = &self.directory().shared;
        self.submitted.set(self.submitted.get() + 1);
        let mut turn = shared.turn(self.space.id).await.unwrap();
        turn.slot.wake(shared, self.space.id)?;
        let message = crate::protocol::EventMessage {
            space: self.space.id.to_vec(),
            instance: turn.slot.live.as_ref().unwrap().instance.to_vec(),
            handler: verb as u32,
            arguments: commonfabric_core_abi::space::arguments(&arguments).unwrap(),
            ..setter_message(self.submitted.get(), "")
        };
        shared.dispatch(
            Some(turn),
            Default::default(),
            &self.first,
            Request::View(ClientMessage::Event(message), Default::default()),
            Default::default(),
            Default::default(),
        )?;
        self.settle().await
    }

    fn earliest(&self) -> HostResult<Option<SystemTime>> {
        self.directory().shared.catalog.earliest()
    }

    /// Sets the timer as a server does that opens the directory.
    fn arm(&self, ms: u64) -> HostResult<()> {
        self.directory().shared.wake_by(self.space.id, ms as i64)
    }

    /// Moves the timer to `ms` and parks the space again.
    async fn wake(&self, ms: u64) -> HostResult<()> {
        self.directory().wake_due(time(ms))?;
        self.settle().await
    }

    /// Opens the space.
    async fn open_space(&self) -> HostResult<()> {
        let shared = &self.directory().shared;
        let mut turn = shared.turn(self.space.id).await.unwrap();
        turn.slot.wake(shared, self.space.id)?;
        drop(turn);
        self.settle().await
    }

    /// Waits for the evaluations that follow a turn, and parks the space.
    async fn settle(&self) -> HostResult<()> {
        let tasks = &self.directory().shared.tasks;
        tasks.close();
        tasks.wait().await;
        self.directory().park_idle(Duration::ZERO)?;
        Ok(())
    }

    /// Changes the time of the only call while the space is parked.
    fn move_time(&self, edit: impl FnOnce(&mut DueEvent)) -> HostResult<()> {
        let mut store = Store::open(self.path())?;
        let rule = self.space.plan.rules.keys().next().unwrap().0;
        let [due] = &store.due_events(self.space.instance, rule)?[..] else {
            panic!("one event waits")
        };
        let mut due = due.clone();
        let target = due.target;
        edit(&mut due);
        store.set_due_events(&[due], &[target])?;
        store.park()?;
        Ok(())
    }

    /// Lets `ms` pass for the only event, whose time moves back instead.
    async fn pass(&self, ms: u64) -> HostResult<()> {
        self.move_time(|due| due.at -= ms as i64)?;
        let now = crate::lifecycle::now();
        self.arm(now)?;
        self.wake(now).await
    }

    /// What the handler was sent.
    fn told(&self) -> HostResult<Vec<String>> {
        let store = Store::open(self.path())?;
        let rows = store.read(|s| s.scan_relation(self.space.relation("note")))?;
        let note = self.space.lock.fields[&self.space.relation("note").relation.0].active["note"];
        let mut told: Vec<_> = rows
            .iter()
            .map(|row| match &row.fields[&note] {
                Value::Text(text) => String::from_utf8(text.clone()).unwrap(),
                other => panic!("{other:?}"),
            })
            .collect();
        told.sort();
        Ok(told)
    }

    /// The people for whom an agent works.
    fn runs(&self) -> HostResult<Vec<Vec<u8>>> {
        let store = Store::open(self.path())?;
        let mut rules = self.space.plan.rules.iter();
        let agent = rules
            .find(|(_, r)| matches!(r.principal, RulePrincipal::Writer { agent, .. } if agent));
        let markers = self.space.key(agent.unwrap().0.0);
        let rows = store.read(|s| s.scan_relation(markers))?;
        let actors = rows.iter().map(|row| match &row.fields[&7] {
            Value::Bytes(actor) => actor.to_vec(),
            other => panic!("{other:?}"),
        });
        Ok(actors.collect())
    }

    /// The people whose events have a marker, and whether each was refused.
    fn sent_by(&self) -> HostResult<Vec<(Vec<u8>, bool)>> {
        let store = Store::open(self.path())?;
        let markers = self
            .space
            .key(self.space.plan.rules.keys().next().unwrap().0);
        let rows = store.read(|s| s.scan_relation(markers))?;
        Ok(rows
            .iter()
            .map(|row| {
                let Value::Bytes(actor) = &row.fields[&7] else {
                    panic!("{row:?}")
                };
                let Value::Record(output) = &row.fields[&11] else {
                    panic!("{row:?}")
                };
                (actor.to_vec(), output.contains_key(&0))
            })
            .collect())
    }
}

#[test]
fn a_parked_space_sends_an_event_at_its_time_with_the_data_as_it_then_is() {
    on_worker_stack(|| async {
        let r = Reminders::new().await?;
        r.call(&r.first, "add").await?;
        assert_eq!(r.earliest()?, Some(time(AT)));
        r.call(&r.second, "rename").await?;
        r.wake(AT - 1).await?;
        assert!(r.told()?.is_empty());
        assert_eq!(r.directory().open_spaces(), 0);
        r.wake(AT).await?;
        assert_eq!(r.told()?, ["garden b"]);
        let first = r.first.session.principal.0.to_vec();
        assert_eq!(r.sent_by()?, [(first, false)]);
        assert_eq!(r.earliest()?, None);
        r.wake(AT + 1).await?;
        r.call(&r.second, "rename").await?;
        assert_eq!(r.told()?.len(), 1);
        Ok(())
    });
}

#[test]
fn a_changed_event_is_sent_as_the_creator_whoever_changed_it() {
    on_worker_stack(|| async {
        for (verb, at, text) in [("later", AT + 1_000, "garden a"), ("move", AT, "work a")] {
            let r = Reminders::new().await?;
            r.call(&r.first, "add").await?;
            r.call(&r.second, verb).await?;
            r.wake(at - 1).await?;
            assert!(r.told()?.is_empty(), "{verb}");
            r.wake(at).await?;
            assert_eq!(r.told()?, [text]);
            let first = r.first.session.principal.0.to_vec();
            assert_eq!(r.sent_by()?, [(first, false)], "{verb}");
        }
        Ok(())
    });
}

#[test]
fn a_removed_time_or_row_sends_nothing_and_a_past_time_sends_at_once() {
    on_worker_stack(|| async {
        for verb in ["clear", "remove"] {
            let r = Reminders::new().await?;
            r.call(&r.first, "add").await?;
            r.call(&r.second, verb).await?;
            r.wake(AT).await?;
            assert!(r.told()?.is_empty(), "{verb}");
            let store = Store::open(r.path())?;
            assert_eq!(store.next_due_event(i64::MIN)?, None, "{verb}");
        }
        let r = Reminders::new().await?;
        r.call(&r.first, "past").await?;
        assert_eq!(r.told()?, ["garden past"]);
        Ok(())
    });
}

#[test]
fn an_event_missed_while_no_server_ran_is_sent_once() {
    on_worker_stack(|| async {
        let mut r = Reminders::new().await?;
        r.call(&r.first, "add").await?;
        let path = r._dir.path().to_owned();
        for _ in 0..2 {
            r.directory().shutdown().await;
            r.directory = None;
            r.directory = Some(Reminders::open(&path)?);
            r.wake(AT + 86_400_000).await?;
            assert_eq!(r.told()?, ["garden a"]);
        }
        Ok(())
    });
}

/// A build that refuses a plan keeps its times and the instances that still have
/// to be evaluated. The next build finds them when the server starts (LIFE-98).
#[test]
fn what_is_due_waits_for_a_build_that_runs_the_plan() {
    on_worker_stack(|| async {
        // The other tests run the plan of `REMINDERS`.
        let mut r = Reminders::with(&REMINDERS.replace(r#"text:"a""#, r#"text:"kept""#)).await?;
        r.call(&r.first, "add").await?;
        let hash = PlanHash(r.space.hash);
        let refused = &commonfabric_core_verify::REFUSED;
        let unevaluated =
            |r: &Reminders| -> HostResult<bool> { Ok(Store::open(r.path())?.has_unevaluated()?) };
        for due in [false, true] {
            refused.lock().unwrap().insert(hash);
            if due {
                r.wake(AT).await?;
                assert_eq!(r.earliest()?, None);
            } else {
                r.set_role(&r.second, Some(Role::Reader))?;
                r.open_space().await?;
                assert!(unevaluated(&r)?);
            }
            assert!(r.told()?.is_empty());
            let catalog = &r.directory().shared.catalog;
            assert!(catalog.active(r.space.id)?.is_some());

            refused.lock().unwrap().remove(&hash);
            r.directory().shutdown().await;
            r.directory = None;
            r.directory = Some(Reminders::open(r._dir.path())?);
            assert!(!unevaluated(&r)?);
            assert_eq!(r.earliest()?, Some(time(AT)));
            let catalog = &r.directory().shared.catalog;
            assert!(catalog.active(r.space.id)?.is_none());
        }
        r.wake(AT).await?;
        assert_eq!(r.told()?, ["garden kept"]);
        Ok(())
    });
}

#[test]
fn a_creator_who_lost_access_sends_nothing() {
    on_worker_stack(|| async {
        let r = Reminders::new().await?;
        r.set_role(&r.second, Some(Role::Owner))?;
        r.call(&r.second, "add").await?;
        r.set_role(&r.first, None)?;
        r.wake(AT).await?;
        assert!(r.told()?.is_empty());
        assert_eq!(r.sent_by()?, []);
        // The next commit refuses only the event whose time has come.
        r.call(&r.second, "past").await?;
        assert!(r.told()?.is_empty());
        let second = r.second.session.principal.0.to_vec();
        assert_eq!(r.sent_by()?, [(second, true)]);
        let store = Store::open(r.path())?;
        assert_eq!(store.next_due_event(i64::MIN)?, Some(AT as i64));
        Ok(())
    });
}

#[test]
fn the_time_of_a_call_that_the_pattern_no_longer_has_is_removed() {
    on_worker_stack(|| async {
        let r = Reminders::new().await?;
        r.call(&r.first, "add").await?;
        let mut store = Store::open(r.path())?;
        let rule = r.space.plan.rules.keys().next().unwrap().0;
        let [known] = &store.due_events(r.space.instance, rule)?[..] else {
            panic!("one event waits")
        };
        let mut removed = known.clone();
        removed.target.owning_row = Some([7; 32]);
        removed.rule = rule + 1_000;
        let mut elsewhere = known.clone();
        elsewhere.target.instance = [7; 32];
        store.set_due_events(&[removed, elsewhere], &[])?;
        store.park()?;
        r.wake(AT).await?;
        assert_eq!(r.told()?, ["garden a"]);
        let store = Store::open(r.path())?;
        assert_eq!(store.next_due_event(i64::MIN)?, None);
        Ok(())
    });
}

#[test]
fn a_time_that_changed_while_the_creator_had_no_access_is_kept() {
    on_worker_stack(|| async {
        let r = Reminders::new().await?;
        r.set_role(&r.second, Some(Role::Owner))?;
        r.call(&r.first, "add").await?;
        r.set_role(&r.first, None)?;
        r.call(&r.second, "later").await?;
        r.set_role(&r.first, Some(Role::Writer))?;
        r.wake(AT).await?;
        assert!(r.told()?.is_empty());
        r.wake(AT + 1_000).await?;
        assert_eq!(r.told()?, ["garden a"]);
        Ok(())
    });
}

/// Returns the space, parked after its installation, and the time at which its
/// first check is due.
async fn checks() -> HostResult<(Reminders, u64)> {
    let before = crate::lifecycle::now();
    let r = Reminders::with(CHECKS).await?;
    let at = r.earliest()?.expect("a period starts with its instance");
    let at = at.duration_since(UNIX_EPOCH)?.as_millis() as u64;
    assert!((before + HOUR..=crate::lifecycle::now() + HOUR).contains(&at));
    Ok((r, at))
}

#[test]
fn a_parked_space_sends_the_event_of_a_period_at_each_of_its_times() {
    on_worker_stack(|| async {
        let (r, at) = checks().await?;
        r.wake(at - 1).await?;
        assert!(r.told()?.is_empty());
        // Each time differs from those before, as it does on a clock.
        r.pass(HOUR + 1).await?;
        assert_eq!(r.told()?.len(), 1);
        assert_eq!(r.earliest()?, Some(time(at - 1)));
        // The times that passed while no server ran send one event.
        r.pass(5 * HOUR + 1).await?;
        assert_eq!(r.told()?.len(), 2);
        assert_eq!(r.earliest()?, Some(time(at - 2)));
        // Without an event the times go on.
        r.call(&r.second, "turn").await?;
        r.pass(HOUR + 1).await?;
        assert_eq!(r.told()?.len(), 2);
        assert_eq!(r.earliest()?, Some(time(at - 3)));
        r.call(&r.second, "turn").await?;
        r.pass(HOUR + 1).await?;
        assert_eq!(r.told()?.len(), 3);
        let first = r.first.session.principal.0.to_vec();
        assert_eq!(r.sent_by()?, [(first, false)]);
        Ok(())
    });
}

/// VIEW-70: a chain without a person stops after 32 steps. A step that waits for a
/// time starts the count again.
#[test]
fn an_event_that_sets_its_next_time_goes_on_after_32_steps() {
    on_worker_stack(|| async {
        let r = Reminders::with(DAILY).await?;
        r.call(&r.first, "add").await?;
        for day in 0..40 {
            let at = AT + day * 24 * HOUR;
            assert_eq!(r.earliest()?, Some(time(at)), "{day}");
            r.wake(at).await?;
            assert_eq!(r.told()?.len() as u64, day + 1);
        }
        assert!(r.sent_by()?.iter().all(|(_, refused)| !refused));
        Ok(())
    });
}

#[test]
fn a_period_goes_on_after_32_events() {
    on_worker_stack(|| async {
        let (r, _) = checks().await?;
        for n in 0..40 {
            r.pass(HOUR + 1).await?;
            assert_eq!(r.told()?.len() as u64, n + 1);
        }
        Ok(())
    });
}

/// The server can stop after it sent the event and before it moved the time.
#[test]
fn an_event_of_a_period_is_sent_once_for_each_of_its_times() {
    on_worker_stack(|| async {
        let (r, at) = checks().await?;
        r.pass(HOUR + 1).await?;
        assert_eq!(r.earliest()?, Some(time(at - 1)));
        // The same time again.
        r.pass(HOUR).await?;
        assert_eq!(r.told()?.len(), 1);
        assert_eq!(r.earliest()?, Some(time(at - 1)));
        r.pass(HOUR + 1).await?;
        assert_eq!(r.told()?.len(), 2);
        Ok(())
    });
}

#[test]
fn a_period_waits_for_the_access_of_the_creator() {
    on_worker_stack(|| async {
        let (r, at) = checks().await?;
        r.set_role(&r.second, Some(Role::Owner))?;
        r.set_role(&r.first, None)?;
        r.wake(at).await?;
        assert!(r.told()?.is_empty());
        r.set_role(&r.first, Some(Role::Writer))?;
        r.arm(at)?;
        r.wake(at + HOUR).await?;
        assert_eq!(r.told()?.len(), 1);
        Ok(())
    });
}

/// The run of the sender's row waits for a person who may write.
#[test]
fn a_time_starts_only_the_agents_that_it_makes_due() {
    on_worker_stack(|| async {
        let r = Reminders::with(RUNS).await?;
        r.set_role(&r.second, Some(Role::Sender))?;
        r.call(&r.second, "offer").await?;
        assert!(r.runs()?.is_empty());
        let at = r.earliest()?.expect("a period starts with its instance");
        let at = at.duration_since(UNIX_EPOCH)?.as_millis() as u64;
        r.wake(at).await?;
        let first = r.first.session.principal.0.to_vec();
        assert_eq!(r.runs()?, std::slice::from_ref(&first));
        r.call(&r.first, "offer").await?;
        assert_eq!(r.runs()?, [first.clone(), first.clone(), first]);
        Ok(())
    });
}

/// A check makes three runs due, and the call may start one in `interval`
/// seconds. The run of the sender's row is due before.
async fn over_the_allowance(interval: u64) -> HostResult<(Reminders, u64)> {
    let rows = r#"for(const topic of ["a","b","c"]) s.rows.push({topic});"#;
    let code = RUNS.replace(r#"s.rows.push({topic:"now"});"#, rows);
    assert!(code.contains(rows));
    let r = Reminders::with_plan(&code, |plan| {
        let mut rules = plan.rules.values_mut();
        let agent = |r: &&mut RuleDef| firing::personal(&r.principal);
        let budget = &mut rules.find(agent).unwrap().budget;
        budget.effects = 1;
        budget.interval_seconds = interval;
    })
    .await?;
    r.set_role(&r.second, Some(Role::Sender))?;
    r.call(&r.second, "offer").await?;
    let at = r.earliest()?.expect("a period starts with its instance");
    Ok((r, at.duration_since(UNIX_EPOCH)?.as_millis() as u64))
}

/// The runs over the allowance start when it renews, without a person.
#[test]
fn a_time_starts_the_runs_over_its_allowance_later() {
    on_worker_stack(|| async {
        let (r, at) = over_the_allowance(1).await?;
        r.wake(at).await?;
        let first = r.first.session.principal.0.to_vec();
        assert_eq!(r.runs()?, [first.clone(), first.clone(), first]);
        Ok(())
    });
}

/// The server stops after the commit of the event of a period, before the chain
/// goes on. The next server starts the runs that the event made due, and leaves
/// the sender's to a person.
#[test]
fn a_chain_of_a_time_goes_on_after_a_stop() {
    on_worker_stack(|| async {
        let (mut r, at) = over_the_allowance(86_400_000).await?;
        r.directory().wake_due(time(at))?;
        r.directory().shutdown().await;
        r.directory = None;
        let first = r.first.session.principal.0.to_vec();
        assert_eq!(r.runs()?, std::slice::from_ref(&first));
        // The record as it was before the chain first went on.
        let db = rusqlite::Connection::open(r.path())?;
        let sql = "SELECT ingress FROM deferred_issue_scans";
        let ingress: u64 = db.query_row(sql, [], |row| row.get(0))?;
        let mut scan = restore::deferred_scan(&r.path(), ingress)?.unwrap();
        assert_eq!((scan.before.len(), scan.targets.len()), (1, 2));
        scan.deadline = 0;
        scan.targets.clear();
        restore::defer_scan(&r.path(), ingress, &scan)?;
        for table in ["issue_writers", "issue_sources"] {
            db.execute(&format!("DELETE FROM {table}"), [])?;
        }
        drop(db);
        r.directory = Some(Reminders::open(r._dir.path())?);
        let recovered = restore::deferred_scan(&r.path(), ingress)?.unwrap();
        assert_ne!(recovered.deadline, 0);
        assert_eq!(
            (recovered.before, recovered.targets.len()),
            (scan.before, 2)
        );
        r.directory().shutdown().await;
        Ok(())
    });
}

/// A person's change can be the first evaluation after the time.
#[test]
fn a_change_after_the_time_of_a_period_sends_its_event() {
    on_worker_stack(|| async {
        let (r, _) = checks().await?;
        for sent in 1..3 {
            r.call(&r.second, "turn").await?;
            r.move_time(|due| due.at = sent as i64)?;
            let before = crate::lifecycle::now();
            r.call(&r.second, "turn").await?;
            assert_eq!(r.told()?.len(), sent);
            // The times stay whole hours apart.
            let next = Store::open(r.path())?.next_due_event(i64::MIN)?.unwrap() as u64;
            assert!((before..=crate::lifecycle::now() + HOUR).contains(&next));
            assert_eq!(next % HOUR, sent as u64);
            // Nothing holds the event any more.
            let db = rusqlite::Connection::open(r.path())?;
            for table in ["issue_writers", "issue_sources", "queued_issues"] {
                let count = format!("SELECT count(*) FROM {table}");
                let rows: u32 = db.query_row(&count, [], |r| r.get(0))?;
                assert_eq!(rows, 0, "{table}");
            }
        }
        Ok(())
    });
}

#[test]
fn an_overdue_event_is_sent_once_its_creator_has_access_again() {
    on_worker_stack(|| async {
        let (r, _) = checks().await?;
        r.set_role(&r.second, Some(Role::Owner))?;
        r.set_role(&r.first, None)?;
        r.move_time(|due| due.at = 1)?;
        r.open_space().await?;
        assert!(r.told()?.is_empty());
        r.set_role(&r.first, Some(Role::Writer))?;
        r.open_space().await?;
        assert_eq!(r.told()?.len(), 1);
        Ok(())
    });
}

/// The same for an event of a person, which waits for that person's access. The
/// change that another person makes in between does not send it.
#[test]
fn an_overdue_event_of_a_person_is_sent_once_they_have_access_again() {
    on_worker_stack(|| async {
        let r = Reminders::with(&personal().replace("4000000001000", "1000")).await?;
        r.call(&r.second, "add").await?;
        r.set_role(&r.second, None)?;
        // This person has an event of their own, which their change sends.
        r.call(&r.first, "later").await?;
        let first = (r.first.session.principal.0.to_vec(), false);
        let second = (r.second.session.principal.0.to_vec(), false);
        r.move_time(|due| due.at = 1_000)?;
        r.open_space().await?;
        r.wake(crate::lifecycle::now()).await?;
        assert_eq!(r.told()?, ["garden a"]);
        assert_eq!(r.sent_by()?, std::slice::from_ref(&first));
        r.set_role(&r.second, Some(Role::Writer))?;
        r.open_space().await?;
        r.wake(crate::lifecycle::now()).await?;
        assert_eq!(r.told()?, ["garden a"; 2]);
        let sent = r.sent_by()?;
        assert_eq!(sent.len(), 2);
        assert!(sent.contains(&first) && sent.contains(&second), "{sent:?}");
        Ok(())
    });
}

#[test]
fn an_upgrade_keeps_the_time_and_sends_to_the_handler_of_the_new_plan() {
    on_worker_stack(|| async {
        let (r, at) = checks().await?;
        let mut handler = 0;
        r.move_time(|due| {
            handler = due.target.handler;
            due.target.handler += 1_000;
        })?;
        r.call(&r.second, "turn").await?;
        r.call(&r.second, "turn").await?;
        r.move_time(|due| assert_eq!((due.at as u64, due.target.handler), (at, handler)))?;
        r.wake(at).await?;
        assert_eq!(r.told()?.len(), 1);
        // A period of another length starts again.
        r.move_time(|due| due.period = Some(1))?;
        r.call(&r.second, "turn").await?;
        r.move_time(|due| assert_eq!(due.period, Some(HOUR as i64)))?;

        let r = Reminders::new().await?;
        r.call(&r.first, "add").await?;
        let mut handler = 0;
        r.move_time(|due| {
            handler = due.target.handler;
            due.target.handler += 1_000;
        })?;
        r.call(&r.second, "rename").await?;
        r.move_time(|due| assert_eq!((due.at as u64, due.target.handler), (AT, handler)))?;
        r.wake(AT).await?;
        assert_eq!(r.told()?, ["garden b"]);
        Ok(())
    });
}

const GREETS: &str = r#"
import {pattern,handler,once,type PatternState,type Default} from "@commonfabric/pattern-language";
interface State {told:Default<{note:string}[],[]>}
const greet=handler<{},State>((_,s)=>{s.told.push({note:"hello"});});
export const Tasks=pattern((s:PatternState<State>)=>{
 const send=greet(s);
 return {send,sent:once(send,{}).pending};
});"#;

/// The calls of a new instance are evaluated without a commit of a person.
#[test]
fn an_event_that_an_instance_has_from_the_start_is_sent_once() {
    on_worker_stack(|| async {
        let r = Reminders::with(GREETS).await?;
        assert_eq!(r.told()?, ["hello"]);
        let first = r.first.session.principal.0.to_vec();
        assert_eq!(r.sent_by()?, [(first, false)]);
        r.open_space().await?;
        assert_eq!(r.told()?.len(), 1);
        Ok(())
    });
}

/// A request can make an instance in a space that stays open.
#[test]
fn an_event_of_an_instance_that_a_request_made_is_sent_at_once() {
    on_worker_stack(|| async {
        use crate::protocol::call::Value;
        let r = Reminders::with(GREETS).await?;
        let lineage = r.space.plan.header.lineage.0.to_vec();
        let arguments = [
            (1, Value::Bytes(lineage)),
            (2, Value::Record(Default::default())),
            (3, Value::Bool(false)),
        ];
        r.request(SpaceVerbId::Instantiate, arguments.into())
            .await?;
        // Nothing woke the space in between.
        assert_eq!(r.earliest()?, None);
        assert_eq!(r.told()?, ["hello", "hello"]);
        Ok(())
    });
}

#[test]
fn a_space_that_was_deleted_before_the_evaluation_is_left_alone() {
    on_worker_stack(|| async {
        use crate::protocol::call::Value;
        let r = Reminders::with(GREETS).await?;
        let space = Value::Bytes(r.space.id.to_vec());
        r.request(SpaceVerbId::Delete, [(1, space)].into()).await?;
        let shared = &r.directory().shared;
        let mut turn = shared.available(r.space.id).unwrap();
        let retry = shared.send_held(&mut turn, r.space.id, HeldBy::Instances, &Weak::new(), 0)?;
        assert!(matches!(retry, HeldRetry::Done));
        assert!(!turn.slot.fenced());
        Ok(())
    });
}

/// A failed handler reads as an error, and nothing sends its event again.
#[test]
fn an_event_that_is_refused_at_its_time_is_not_sent_again() {
    on_worker_stack(|| async {
        let code = REMINDERS.replace(
            r#"s.told.push({note:list+" "+task.text});"#,
            r#"if(list==="garden") throw new Error("no"); s.told.push({note:list+" "+task.text});"#,
        );
        let r = Reminders::with(&code).await?;
        r.call(&r.first, "add").await?;
        r.wake(AT).await?;
        assert!(r.told()?.is_empty());
        let first = r.first.session.principal.0.to_vec();
        assert_eq!(r.sent_by()?, [(first, true)]);
        let store = Store::open(r.path())?;
        assert_eq!(store.next_due_event(i64::MIN)?, None);
        drop(store);
        assert_eq!(r.earliest()?, None);
        Ok(())
    });
}

#[test]
fn a_change_that_is_undone_gives_the_event_its_time_again() {
    on_worker_stack(|| async {
        let r = Reminders::new().await?;
        r.call(&r.first, "add").await?;
        r.call(&r.first, "clear").await?;
        let store = Store::open(r.path())?;
        assert_eq!(store.next_due_event(i64::MIN)?, None);
        drop(store);
        let shared = &r.directory().shared;
        let mut turn = shared.turn(r.space.id).await.unwrap();
        turn.slot.wake(shared, r.space.id)?;
        turn.slot.update(|mut live| {
            let (session, sender) = (r.first.session, r.first.session.principal);
            let event = [r.submitted.get(); 32];
            let now = crate::lifecycle::now() as i64;
            let report = live.core.undo(session, sender, &event, now, None);
            assert!(report.is_ok_and(|report| !report.restored.is_empty()));
            Ok(live)
        })?;
        drop(turn);
        r.settle().await?;
        r.wake(AT).await?;
        assert_eq!(r.told()?, ["garden a"]);
        Ok(())
    });
}

/// A host that receives a space wakes it for the times in the space's store.
#[test]
fn a_space_that_moves_to_another_host_keeps_its_times() {
    on_worker_stack(|| async {
        let r = Reminders::new().await?;
        r.call(&r.first, "add").await?;
        let there = tempfile::tempdir()?;
        let root = tempfile::tempdir()?;
        for tree in ["records", "data", "restore"] {
            let (from, to) = (r._dir.path().join(tree), root.path().join(tree));
            copy(&from, &to)?;
        }
        let other = Reminders::open(there.path())?;
        assert_eq!(other.shared.catalog.earliest()?, None);
        other.shared.mount(r.space.id, root.path()).await?;
        assert_eq!(other.shared.catalog.earliest()?, Some(time(AT)));
        Ok(())
    });
}

/// The times are in the files of the spaces, so a lost catalog loses none.
#[test]
fn a_catalog_that_is_made_again_has_the_times_of_the_spaces() {
    on_worker_stack(|| async {
        let mut r = Reminders::new().await?;
        r.call(&r.first, "add").await?;
        r.directory().shutdown().await;
        r.directory = None;
        std::fs::remove_file(r._dir.path().join("catalog.sqlite"))?;
        r.directory = Some(Reminders::open(r._dir.path())?);
        assert_eq!(r.earliest()?, Some(time(AT)));
        Ok(())
    });
}

/// A space can leave a host and return without a mount. Another host can store
/// an earlier time in between.
#[test]
fn a_space_that_returns_to_its_host_is_opened_for_its_times() {
    on_worker_stack(|| async {
        let (mut r, _) = checks().await?;
        r.directory().shutdown().await;
        r.directory = None;
        let gate = Arc::new(LocationGate::default());
        let name = crate::auth::did(&r.space.id);
        gate.table.open(&name, 1);
        let path = r._dir.path();
        let gated =
            super::super::super::Directory::gated(path, Reminders::policy(), Some(gate.clone()))?;
        r.directory = Some(gated);
        r.open_space().await?;
        gate.table.seal(&name);
        gate.table.forget(&name);
        r.directory().shared.evict(r.space.id).await?;
        // The host looks again after a minute.
        let now = crate::lifecycle::now();
        r.wake(now).await?;
        assert_eq!(r.earliest()?, Some(time(now + 60_000)));
        r.move_time(|due| due.at = 1)?;
        gate.table.open(&name, 2);
        r.wake(now + 60_000).await?;
        assert_eq!(r.told()?, ["checked"]);
        Ok(())
    });
}

/// The clock was ahead when the time was stored.
#[test]
fn a_time_that_is_more_than_a_period_away_is_moved_back() {
    on_worker_stack(|| async {
        let (r, _) = checks().await?;
        let ahead = crate::lifecycle::now() + 240 * HOUR;
        r.move_time(|due| due.at = ahead as i64)?;
        r.call(&r.second, "turn").await?;
        r.call(&r.second, "turn").await?;
        let latest = crate::lifecycle::now() + HOUR;
        r.move_time(|due| assert!(due.at as u64 <= latest))?;
        Ok(())
    });
}

/// The call in the user scope belongs to the person whose act set its time.
#[test]
fn an_event_of_a_person_is_sent_at_its_time_as_that_person() {
    on_worker_stack(|| async {
        let r = Reminders::with(&personal()).await?;
        r.call(&r.second, "add").await?;
        r.wake(AT).await?;
        assert_eq!(r.told()?, ["garden a"]);
        let second = r.second.session.principal.0.to_vec();
        assert_eq!(r.sent_by()?, [(second, false)]);
        Ok(())
    });
}

const BOARD: &str = r#"
import {pattern,handler,type PatternState,type Default} from "@commonfabric/pattern-language";
interface State {n:Default<number,0>}
const add=handler<void,State>((_,s)=>{s.n+=1;});
export const Board=pattern((s:PatternState<State>)=>({n:s.n,add:add(s)}));"#;

/// EVENT and AT stand for the event and the time, and READ for what the handler
/// reads.
const ABROAD: &str = r#"
import {pattern,handler,once,every,type PatternState,type Default,type InstanceRef} from "@commonfabric/pattern-language";
type Board=InstanceRef<{n:number}>;
interface State {board?:Board; told:Default<{note:string}[],[]>}
const connect=handler<{board:Board},State>(({board},s)=>{s.board=board;});
const remind=handler<{n:number},State>((_,s)=>{if(READ) s.told.push({note:"reminded"});});
export const Tasks=pattern((s:PatternState<State>)=>{
 const {board}=s;
 const send=remind(s);
 return {connect:connect(s),send,sent:CALL.pending};
});"#;

/// Other work has the turn of the space that the call or its handler reads.
#[test]
fn an_event_waits_for_a_space_that_is_occupied_at_its_time() {
    on_worker_stack(|| async {
        let once = "once(send,EVENT,{at:4000000000000})";
        let every = "every({hours:1},send,EVENT)";
        let reads = ("board!==undefined&&board.n>=0?{n:1}:undefined", "true");
        let stored = (
            "board!==undefined?{n:1}:undefined",
            "s.board!==undefined&&s.board.n>=0",
        );
        for (call, (event, read)) in [
            (once, reads),
            (once, stored),
            (every, reads),
            (every, stored),
        ] {
            let code = ABROAD
                .replace("CALL", call)
                .replace("EVENT", event)
                .replace("READ", read);
            let r = Reminders::with(&code).await?;
            let board = r.connect(BOARD).await?;
            let at = r.earliest()?.expect("the event waits for its time");
            let mut at = at.duration_since(UNIX_EPOCH)?.as_millis() as u64;
            if call == every {
                at -= HOUR;
                r.move_time(|due| due.at = at as i64)?;
                r.arm(at)?;
                at = crate::lifecycle::now();
            }
            let occupied = r.directory().shared.turn(board.id).await.unwrap();
            r.wake(at).await?;
            assert!(r.told()?.is_empty(), "{call} {event}");
            assert_eq!(r.sent_by()?, [], "{call} {event}");
            // The server tries again in a moment.
            let next = r.earliest()?.expect("the event still waits");
            assert!(next <= time(crate::lifecycle::now() + 1_000));
            drop(occupied);
            r.wake(at + 2_000).await?;
            assert_eq!(r.told()?, ["reminded"], "{call} {event}");
            assert_eq!(r.earliest()?.is_some(), call == every);
        }
        Ok(())
    });
}

fn copy(from: &std::path::Path, to: &std::path::Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let to = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy(&entry.path(), &to)?;
        } else {
            std::fs::copy(entry.path(), to)?;
        }
    }
    Ok(())
}
