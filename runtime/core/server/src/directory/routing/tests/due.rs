//! Events that are sent at a time (LANG-145, VIEW-71).

use super::*;
use commonfabric_core_store::{members::Subject, schema::Value};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// The time that `add` sets, in the year 2096.
const AT: u64 = 4_000_000_000_000;

const REMINDERS: &str = r#"
import {pattern,handler,once,type PatternState,type Default} from "@commonfabric/pattern-language";
interface Task {text:string; list:string; due?:number}
interface State {tasks:Default<Task[],[]>; told:Default<{note:string}[],[]>}
const add=handler<void,State>((_,s)=>{s.tasks.push({text:"a",list:"home",due:4000000000000});});
const past=handler<void,State>((_,s)=>{s.tasks.push({text:"past",list:"home",due:1000});});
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
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (lease, first, out) = connect(&host);
        let (other, second, other_out) = connect_as(&host, AuthorityCase::Direct, 5);
        // The sessions stay open only so that their verbs can be called. The
        // space is parked before each wake.
        std::mem::forget((lease, out, other, other_out));
        let dir = tempfile::tempdir()?;
        let directory = Self::open(dir.path())?;
        let space = RuleSpace::install(&directory, &first, code, |_| ()).await?;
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
        Ok(this)
    }

    fn open(path: &std::path::Path) -> HostResult<super::super::super::Directory> {
        let policy = super::super::super::CreationPolicy {
            default: Some(1),
            ..Default::default()
        };
        super::super::super::Directory::open(path, policy)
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
        self.directory().park_idle(Duration::ZERO)?;
        Ok(())
    }

    fn earliest(&self) -> HostResult<Option<SystemTime>> {
        self.directory().shared.catalog.earliest()
    }

    /// Moves the timer to `ms` and parks the space again.
    fn wake(&self, ms: u64) -> HostResult<()> {
        self.directory().wake_due(time(ms))?;
        self.directory().park_idle(Duration::ZERO)?;
        Ok(())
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

#[tokio::test]
async fn a_parked_space_sends_an_event_at_its_time_with_the_data_as_it_then_is() -> HostResult<()> {
    let r = Reminders::new().await?;
    r.call(&r.first, "add").await?;
    assert_eq!(r.earliest()?, Some(time(AT)));
    r.call(&r.second, "rename").await?;
    r.wake(AT - 1)?;
    assert!(r.told()?.is_empty());
    assert_eq!(r.directory().open_spaces(), 0);
    r.wake(AT)?;
    assert_eq!(r.told()?, ["home b"]);
    let first = r.first.session.principal.0.to_vec();
    assert_eq!(r.sent_by()?, [(first, false)]);
    assert_eq!(r.earliest()?, None);
    r.wake(AT + 1)?;
    r.call(&r.second, "rename").await?;
    assert_eq!(r.told()?.len(), 1);
    Ok(())
}

#[tokio::test]
async fn a_changed_event_is_sent_as_the_creator_whoever_changed_it() -> HostResult<()> {
    for (verb, at, text) in [("later", AT + 1_000, "home a"), ("move", AT, "work a")] {
        let r = Reminders::new().await?;
        r.call(&r.first, "add").await?;
        r.call(&r.second, verb).await?;
        r.wake(at - 1)?;
        assert!(r.told()?.is_empty(), "{verb}");
        r.wake(at)?;
        assert_eq!(r.told()?, [text]);
        let first = r.first.session.principal.0.to_vec();
        assert_eq!(r.sent_by()?, [(first, false)], "{verb}");
    }
    Ok(())
}

#[tokio::test]
async fn a_removed_time_or_row_sends_nothing_and_a_past_time_sends_at_once() -> HostResult<()> {
    for verb in ["clear", "remove"] {
        let r = Reminders::new().await?;
        r.call(&r.first, "add").await?;
        r.call(&r.second, verb).await?;
        r.wake(AT)?;
        assert!(r.told()?.is_empty(), "{verb}");
        let store = Store::open(r.path())?;
        assert_eq!(store.next_due_event(i64::MIN)?, None, "{verb}");
    }
    let r = Reminders::new().await?;
    r.call(&r.first, "past").await?;
    assert_eq!(r.told()?, ["home past"]);
    Ok(())
}

#[tokio::test]
async fn an_event_missed_while_no_server_ran_is_sent_once() -> HostResult<()> {
    let mut r = Reminders::new().await?;
    r.call(&r.first, "add").await?;
    let path = r._dir.path().to_owned();
    for _ in 0..2 {
        r.directory().shutdown().await;
        r.directory = None;
        r.directory = Some(Reminders::open(&path)?);
        r.wake(AT + 86_400_000)?;
        assert_eq!(r.told()?, ["home a"]);
    }
    Ok(())
}

#[tokio::test]
async fn a_creator_who_lost_access_sends_nothing() -> HostResult<()> {
    let r = Reminders::new().await?;
    r.set_role(&r.second, Some(Role::Owner))?;
    r.call(&r.second, "add").await?;
    r.set_role(&r.first, None)?;
    r.wake(AT)?;
    assert!(r.told()?.is_empty());
    assert_eq!(r.sent_by()?, []);
    // The next commit refuses the event, so its time is not kept.
    r.call(&r.second, "past").await?;
    assert!(r.told()?.is_empty());
    let first = r.first.session.principal.0.to_vec();
    assert_eq!(r.sent_by()?, [(first.clone(), true), (first, true)]);
    let store = Store::open(r.path())?;
    assert_eq!(store.next_due_event(i64::MIN)?, None);
    Ok(())
}

#[tokio::test]
async fn the_time_of_a_call_that_the_pattern_no_longer_has_is_removed() -> HostResult<()> {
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
    r.wake(AT)?;
    assert_eq!(r.told()?, ["home a"]);
    let store = Store::open(r.path())?;
    assert_eq!(store.next_due_event(i64::MIN)?, None);
    Ok(())
}

#[tokio::test]
async fn a_time_that_changed_while_the_creator_had_no_access_is_kept() -> HostResult<()> {
    let r = Reminders::new().await?;
    r.set_role(&r.second, Some(Role::Owner))?;
    r.call(&r.first, "add").await?;
    r.set_role(&r.first, None)?;
    r.call(&r.second, "later").await?;
    r.set_role(&r.first, Some(Role::Writer))?;
    r.wake(AT)?;
    assert!(r.told()?.is_empty());
    r.wake(AT + 1_000)?;
    assert_eq!(r.told()?, ["home a"]);
    Ok(())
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

#[tokio::test]
async fn a_parked_space_sends_the_event_of_a_period_at_each_of_its_times() -> HostResult<()> {
    let (r, at) = checks().await?;
    r.wake(at - 1)?;
    assert!(r.told()?.is_empty());
    r.wake(at)?;
    assert_eq!(r.told()?.len(), 1);
    assert_eq!(r.earliest()?, Some(time(at + HOUR)));
    // The times that passed while no server ran send one event.
    r.wake(at + 5 * HOUR + 10)?;
    assert_eq!(r.told()?.len(), 2);
    assert_eq!(r.earliest()?, Some(time(at + 6 * HOUR)));
    // Without an event the times go on.
    r.call(&r.second, "turn").await?;
    r.wake(at + 6 * HOUR)?;
    assert_eq!(r.told()?.len(), 2);
    assert_eq!(r.earliest()?, Some(time(at + 7 * HOUR)));
    r.call(&r.second, "turn").await?;
    r.wake(at + 7 * HOUR)?;
    assert_eq!(r.told()?.len(), 3);
    let first = r.first.session.principal.0.to_vec();
    assert_eq!(r.sent_by()?, [(first, false)]);
    Ok(())
}

/// The server can stop after it sent the event and before it moved the time.
#[tokio::test]
async fn an_event_of_a_period_is_sent_once_for_each_of_its_times() -> HostResult<()> {
    let (r, at) = checks().await?;
    r.wake(at)?;
    let mut store = Store::open(r.path())?;
    let rule = r.space.plan.rules.keys().next().unwrap().0;
    let [due] = &store.due_events(r.space.instance, rule)?[..] else {
        panic!("one period")
    };
    let mut due = due.clone();
    assert_eq!(due.at as u64, at + HOUR);
    due.at = at as i64;
    store.set_due_events(&[due], &[])?;
    store.park()?;
    r.wake(at + 1)?;
    assert_eq!(r.told()?.len(), 1);
    assert_eq!(r.earliest()?, Some(time(at + HOUR)));
    r.wake(at + HOUR)?;
    assert_eq!(r.told()?.len(), 2);
    Ok(())
}

#[tokio::test]
async fn a_period_waits_for_the_access_of_the_creator() -> HostResult<()> {
    let (r, at) = checks().await?;
    r.set_role(&r.second, Some(Role::Owner))?;
    r.set_role(&r.first, None)?;
    r.wake(at)?;
    assert!(r.told()?.is_empty());
    r.set_role(&r.first, Some(Role::Writer))?;
    r.wake(at + HOUR)?;
    assert_eq!(r.told()?.len(), 1);
    Ok(())
}
