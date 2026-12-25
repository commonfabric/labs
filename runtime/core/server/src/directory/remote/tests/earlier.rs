//! Presses on a row that an earlier press of the same person creates, sent
//! before the page has the answer to that press.

use commonfabric_core_store::{log::EventOutcome, schema::projection};

use super::*;
use crate::protocol::EarlierEvent;

/// The page engine runs the events of `mark` on a server without others. The
/// directory runs those of `make`, which creates an instance, and of `tell`,
/// which calls the instance that the state names.
const LEDGER: &str = r#"
import {pattern, handler, UI, type PatternState, type InstanceRef, type Default, type Verb}
    from "@commonfabric/pattern-language";
interface Counter {n:number; put:Verb<{by:number}>}
type CountState = {n:Default<number,0>};
const put = handler<{by:number},CountState>(({by},s)=>{s.n=s.n+by;});
export const Count = pattern<CountState,Counter>((s:PatternState<CountState>)=>({
    n:s.n, put:put(s), [UI]:<p>{s.n}</p>
}));
interface Line {text:string; struck?:string}
type Entry = {profile:InstanceRef<{name:string}>};
type State = {lines:Default<Line[],[]>; counter?:InstanceRef<Counter>;
    profile?:InstanceRef<{name:string}>};
const follow = handler<Entry,State>(({profile},s)=>{s.profile=profile;});
const add = handler<void,State>((_,s)=>{s.lines.push({text:"new"});});
const fail = handler<void,State>((_,s)=>{
    s.lines.push({text:"new"});
    if (s.counter===undefined) throw new Error("There is no counter.");
});
const copy = handler<void,State>((_,s)=>{s.lines.push({text:s.profile?.name ?? "nobody"});});
const mark = handler<{line:Line},State>(({line})=>{line.struck="struck";});
const make = handler<{line:Line},State>(({line},s)=>{
    line.struck="struck";
    const counter: InstanceRef<Counter> = Count({n:0});
    s.counter=counter;
});
const tell = handler<{line:Line},State>(({line},s)=>{
    line.struck="struck";
    if (s.counter===undefined) throw new Error("There is no counter.");
    s.counter.put({by:1});
});
export default pattern((s:PatternState<State>)=>({
    follow:follow(s),
    [UI]:<main><button onClick={add(s)}>Add</button><button onClick={fail(s)}>Fail</button>
        <button onClick={copy(s)}>Copy</button>
        {s.lines.map((line)=><div><p>{line.text}</p><i>{line.struck}</i>
            <button onClick={()=>mark(s)({line})}>Mark</button>
            <button onClick={()=>make(s)({line})}>Make</button>
            <button onClick={()=>tell(s)({line})}>Tell</button></div>)}
    </main>
}));
"#;

/// Where a handler creates its one row.
struct Creation {
    relation: u32,
    site: [u8; 32],
    number: u64,
}

impl Creation {
    /// The name of the row that `event` creates here.
    fn name(&self, event: &EventMessage) -> Vec<u8> {
        let id = &event.client_event_id;
        let length = (id.len() as u32).to_le_bytes();
        let number = self.number.to_le_bytes();
        [&length[..], id, &self.site, &number].concat()
    }
}

impl Host {
    async fn read<T>(
        &self,
        read: impl FnOnce(
            &commonfabric_core_store::binding::Snapshot<'_>,
        ) -> commonfabric_core_store::binding::Result<T>,
    ) -> HostResult<T> {
        let shared = &self.directory.shared;
        let mut turn = shared.turn(self.home).await?;
        turn.slot.wake(shared, self.home)?;
        let live = turn.slot.live.as_ref().ok_or("No space")?;
        Ok(live.core.store().read(read)?)
    }

    /// Where the handler of the committed `event` created its row.
    async fn creation(&self, client: &Client, event: &EventMessage) -> HostResult<Creation> {
        let person = client.peer.session.principal;
        self.read(|s| {
            let found = s.named_event(person, &self.people, &event.client_event_id)?;
            let Some((_, EventOutcome::Invocation { receipt, .. })) = found else {
                panic!("the event has no outcome")
            };
            let Disposition::Committed { minted, .. } = receipt.disposition else {
                panic!("the event did not commit")
            };
            let [row] = minted.as_slice() else {
                panic!("{minted:?}")
            };
            let mut relation = None;
            for key in s.relations() {
                if s.get(key, &row.id)?.is_some() {
                    relation = Some(key.relation.0);
                }
            }
            Ok(Creation {
                relation: relation.expect("a stored row"),
                site: row.site,
                number: projection::Place::join(row.place, row.ordinal),
            })
        })
        .await
    }

    /// A press on a button beside the row that `earlier` creates. As a page
    /// does, it names the row as its argument and as the owner of the button.
    fn press_on(
        &self,
        handler: &str,
        creation: &Creation,
        earlier: &EventMessage,
        id: u8,
    ) -> EventMessage {
        const ROW: [u8; 32] = [0xee; 32];
        let mut event = self.action(handler, id);
        let plan = self.plan.verified();
        let definition = &plan.handlers[&HandlerId(event.handler)];
        let TypeDef::Row { fields } = &plan.types[definition.argument_row_type.0 as usize] else {
            panic!("{handler} takes no argument")
        };
        let field = fields.keys().next().unwrap().0;
        let row = Argument::Row(creation.relation, ROW);
        let mut bytes = encode_arguments(&[(field, row)].into()).unwrap();
        let at = bytes.windows(32).position(|part| part == ROW).unwrap();
        let name = creation.name(earlier);
        bytes.splice(at..at + 32, name.iter().copied());
        // The tag stands before the relation. A stored row has another one.
        assert_eq!(std::mem::replace(&mut bytes[at - 5], 20), 10);
        event.arguments = bytes;
        event.owning_row = Some(name);
        event.dependencies = vec![earlier.into()];
        event
    }

    /// Creates another instance of the pattern in the same space.
    async fn beside(&self, client: &Client) -> HostResult<[u8; 32]> {
        let lineage = self.plan.verified().header.lineage;
        let shared = &self.directory.shared;
        let mut turn = shared.turn(self.home).await?;
        turn.slot.wake(shared, self.home)?;
        let live = turn.slot.live.as_mut().ok_or("No space")?;
        let created = live.core.instantiate_event(
            client.peer.session,
            lineage,
            &Default::default(),
            false,
            crate::lifecycle::now() as i64,
            Some((&[34; 32], live.position + 1)),
        );
        live.position += 1;
        Ok(*created.unwrap().instance_id.as_bytes())
    }

    /// The number of rows that a press has struck.
    async fn struck(&self) -> HostResult<usize> {
        let struck = |value: &Stored| matches!(value, Stored::Text(text) if text == b"struck");
        self.read(|s| {
            let mut count = 0;
            for key in s.relations() {
                let rows = s.scan_relation(key)?;
                count += rows
                    .iter()
                    .filter(|row| row.fields.values().any(struck))
                    .count();
            }
            Ok(count)
        })
        .await
    }
}

/// The class of a refusal, whether or not the space recorded it.
fn refused(outcome: &Outcome) -> ReasonClass {
    match outcome {
        Outcome::Rejected { reason } | Outcome::Refused { reason } => reason.class(),
        Outcome::Receipt(receipt) => match &receipt.disposition {
            Disposition::Refused { reason } => reason.class(),
            other => panic!("the event was not refused: {other:?}"),
        },
        other => panic!("the event was not refused: {other:?}"),
    }
}

/// CLIENT-46.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_press_reaches_the_row_of_an_earlier_one_whichever_way_it_runs() -> HostResult<()> {
    for alone in [true, false] {
        let host = Host::with(LEDGER, RemoteLookup::Refused).await?;
        host.peers.alone.store(alone, Ordering::Relaxed);
        let mut browser = host.open_page().await?;
        let mut id = 0;
        let mut next = || {
            id += 1;
            id
        };
        let first = host.action("add", next());
        let outcome = host.settle(&mut browser, first.clone()).await?;
        assert!(saved(&outcome), "{outcome:?}");
        let creation = host.creation(&browser, &first).await?;
        for (count, handler) in (1..).zip(["mark", "make", "tell"]) {
            let case = format!("{handler}, alone: {alone}");
            let add = host.action("add", next());
            let press = host.press_on(handler, &creation, &add, next());
            // The page sends the press twice when an answer is lost.
            for event in [&add, &press, &press] {
                let outcome = host.settle(&mut browser, event.clone()).await?;
                assert!(saved(&outcome), "{case}: {outcome:?}");
            }
            assert_eq!(host.struck().await?, count, "{case}");
            let person = browser.peer.session.principal;
            let recorded = |instance: [u8; 32]| {
                let id = press.client_event_id.clone();
                host.read(move |s| s.named_event(person, &instance, &id))
            };
            assert!(recorded(host.people).await?.is_some(), "{case}");
            // The rows of an event count at its own instance only.
            assert!(recorded([9; 32]).await?.is_none(), "{case}");
        }
    }
    Ok(())
}

/// CLIENT-46. A press ends with a reason that says it depends on another one.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_press_is_refused_with_the_earlier_one_or_without_it() -> HostResult<()> {
    for alone in [true, false] {
        let host = Host::with(LEDGER, RemoteLookup::Refused).await?;
        host.peers.alone.store(alone, Ordering::Relaxed);
        let mut browser = host.open_page().await?;
        let add = host.action("add", 1);
        assert!(saved(&host.settle(&mut browser, add.clone()).await?));
        let creation = host.creation(&browser, &add).await?;
        let failed = host.action("fail", 2);
        let outcome = host.settle(&mut browser, failed.clone()).await?;
        assert_eq!(refused(&outcome), ReasonClass::Handler);
        let unknown = host.action("add", 3);
        let mut id = 10;
        for handler in ["mark", "make"] {
            for earlier in [&failed, &unknown] {
                id += 1;
                let press = host.press_on(handler, &creation, earlier, id);
                let outcome = host.settle(&mut browser, press).await?;
                assert_eq!(refused(&outcome), ReasonClass::Dependency, "{handler}");
            }
        }
        assert_eq!(host.struck().await?, 0);
    }
    Ok(())
}

/// CLIENT-46. The instance and the identifier together name an earlier event. An
/// older page names it by the identifier alone, which means the instance of the
/// later event.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_press_depends_on_the_event_of_the_instance_that_it_names() -> HostResult<()> {
    for alone in [true, false] {
        let host = Host::with(LEDGER, RemoteLookup::Refused).await?;
        host.peers.alone.store(alone, Ordering::Relaxed);
        let other = host.beside(&host.connect()).await?;
        let mut browser = host.open_page().await?;
        browser.peer.ids.lock().unwrap().sent(host.home, other);
        let add = host.action("add", 1);
        assert!(saved(&host.settle(&mut browser, add.clone()).await?));
        let creation = host.creation(&browser, &add).await?;

        // The two events have one identifier.
        let failed = host.action("fail", 2);
        let outcome = host.settle(&mut browser, failed.clone()).await?;
        assert_eq!(refused(&outcome), ReasonClass::Handler);
        let mut elsewhere = host.action("add", 2);
        elsewhere.instance = other.to_vec();
        let outcome = host.settle(&mut browser, elsewhere.clone()).await?;
        assert!(saved(&outcome), "{outcome:?}");

        for (id, handler) in (10..).step_by(2).zip(["mark", "make"]) {
            let case = format!("{handler}, alone: {alone}");
            let mut press = host.press_on(handler, &creation, &add, id);
            press.dependencies.push((&failed).into());
            let outcome = host.settle(&mut browser, press).await?;
            assert_eq!(refused(&outcome), ReasonClass::Dependency, "{case}");
            let mut press = host.press_on(handler, &creation, &add, id + 1);
            press.dependencies.push((&elsewhere).into());
            let outcome = host.settle(&mut browser, press).await?;
            assert!(saved(&outcome), "{case}: {outcome:?}");
        }
    }
    Ok(())
}

/// SERVER-21. While the first press waits for another space, the second one
/// waits too, also after the page has connected again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_press_waits_as_long_as_the_earlier_one() -> HostResult<()> {
    for handler in ["mark", "make"] {
        let mut host = Host::with(LEDGER, RemoteLookup::Refused).await?;
        host.peers.alone.store(true, Ordering::Relaxed);
        let mut client = host.connect();
        let ledger = host.open(&client, 4, PROFILE).await?;
        let profile = std::mem::replace(&mut host.place, ledger);
        host.publish(profile.home)?;
        let follow = host.link("follow", profile.home, profile.people, 1);
        committed(host.settle(&mut client, follow).await?);

        let mut browser = host.open_page().await?;
        let done = host.action("copy", 2);
        let outcome = host.settle(&mut browser, done.clone()).await?;
        assert!(saved(&outcome), "{outcome:?}");
        let creation = host.creation(&browser, &done).await?;

        let copy = host.action("copy", 3);
        let press = host.press_on(handler, &creation, &copy, 4);
        let held = host.directory.shared.turn(profile.home).await?;
        for connection in 0..2 {
            if connection == 1 {
                browser = host.open_page().await?;
            }
            for event in [&copy, &press] {
                let outcome = host.settle(&mut browser, event.clone()).await?;
                let busy = matches!(outcome, Outcome::Busy { .. });
                assert!(busy, "{handler}, connection {connection}: {outcome:?}");
            }
        }
        drop(held);
        for event in [copy, press] {
            let outcome = host.settle(&mut browser, event).await?;
            assert!(saved(&outcome), "{handler}: {outcome:?}");
        }
        assert_eq!(host.struck().await?, 1, "{handler}");
    }
    Ok(())
}

/// Only the owner may read what `add` branches on, so only the owner may know
/// that such an event committed.
const SECRET: &str = r#"
import {pattern, handler, UI, type PatternState, type Default, type Confidential,
    type AllowListingSkip} from "@commonfabric/pattern-language";
type Owner = readonly [{type:"https://commonfabric.org/cfc/atom/User"; subject:"OWNER"}];
type State = {secret:Confidential<Default<boolean,false>,Owner>;
    lines:AllowListingSkip<Confidential<Default<{text:string}[],[]>,Owner>>;
    presses:Default<number,0>};
const add = handler<void,State>((_,s)=>{
    const put = ()=>{s.lines.push({text:"new"});};
    if (s.secret) put(); else put();
});
const count = handler<void,Pick<State,"presses">>((_,s)=>{s.presses+=1;});
export default pattern((s:PatternState<State>)=>({
    add:add(s), count:count(s), presses:s.presses, [UI]:<p>{s.presses}</p>
}));
"#;

/// An agent whose session reads only public data gets the same answer whether
/// or not the person's earlier event is there.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_dependency_tells_a_limited_session_nothing_about_the_earlier_event() -> HostResult<()> {
    let owner = commonfabric_core_identity::SigningKey::from_seed(&[2; 32]);
    let source = SECRET.replace("OWNER", owner.did().as_str());
    let host = Host::with(&source, RemoteLookup::Refused).await?;
    host.publish(host.home)?;
    let mut client = host.connect();
    let add = host.void("add", 1);
    committed(host.settle(&mut client, add.clone()).await?);

    let mut agent = host.open_session(AuthorityCase::DelegatePublic);
    let mut id = 1;
    let mut count = |earlier: Option<EarlierEvent>| {
        id += 1;
        let mut event = host.void("count", id);
        event.dependencies = earlier.into_iter().collect();
        event
    };
    committed(host.settle(&mut agent, count(None)).await?);
    let mut unknown = EarlierEvent::from(&add);
    unknown.client_event_id = vec![99; 32];
    for earlier in [(&add).into(), unknown] {
        let outcome = host.settle(&mut agent, count(Some(earlier))).await?;
        assert_eq!(rejected(outcome), ReasonClass::Dependency);
    }
    let event = count(Some((&add).into()));
    committed(host.settle(&mut client, event).await?);
    Ok(())
}
