//! A commit evaluates the calls of the instances that read the one it changed
//! (VIEW-72).

use super::*;
use commonfabric_core_exec::firing::HOP_LIMIT;
use commonfabric_core_protocol::argument::Argument;
use commonfabric_core_store::schema::Value;

/// Keeps one more than the count of each instance that it has a link to. The call
/// has that count as its key, so each new one sends an event.
const RELAY: &str = r#"
import {pattern,handler,once,type InstanceRef,type PatternState,type Default,type Verb} from "@commonfabric/pattern-language";
type Shown=InstanceRef<{count:number;next:Verb<void>}>;
interface State {from:Default<{relay:Shown}[],[]>; count:Default<number,0>}
const link=handler<{relay:Shown},State>(({relay},s)=>{s.from.push({relay});});
const next=handler<void,State>((_,s)=>{s.count+=1;});
const push=handler<void,State>((_,s)=>{for(const row of s.from) row.relay.next();});
const keep=handler<{count:number},State>(({count},s)=>{s.count=count;});
export const Relay=pattern((s:PatternState<State>)=>{
 const send=keep(s);
 return {link:link(s),next:next(s),push:push(s),send,count:s.count,
 sent:s.from.map(row=>({pending:once(send,{count:row.relay.count+1},row.relay.count).pending}))};
});"#;

/// Counts up in each instance that it has a link to, once for each count that it
/// reads there.
const ECHO: &str = r#"
import {pattern,handler,once,type InstanceRef,type PatternState,type Default,type Verb} from "@commonfabric/pattern-language";
type Shown=InstanceRef<{count:number;next:Verb<void>}>;
interface State {from:Default<{relay:Shown}[],[]>; count:Default<number,0>}
const link=handler<{relay:Shown},State>(({relay},s)=>{s.from.push({relay});});
const next=handler<void,State>((_,s)=>{s.count+=1;});
const push=handler<{},State>((_,s)=>{for(const row of s.from) row.relay.next();});
export const Relay=pattern((s:PatternState<State>)=>{
 const send=push(s);
 return {link:link(s),next:next(s),send,count:s.count,
 sent:s.from.map(row=>({pending:once(send,{},row.relay.count).pending}))};
});"#;

/// Instances of one pattern in one space.
struct Relays {
    _dir: tempfile::TempDir,
    directory: super::super::super::Directory,
    peer: Arc<Peer>,
    instances: Vec<RuleSpace>,
    events: std::cell::Cell<u8>,
}

impl Relays {
    async fn new(
        peer: &Arc<Peer>,
        code: &str,
        count: u8,
        effects: Option<u32>,
    ) -> HostResult<Self> {
        let dir = tempfile::tempdir()?;
        let policy = super::super::super::CreationPolicy {
            default: Some(1),
            ..Default::default()
        };
        let directory = super::super::super::Directory::open(dir.path(), policy)?;
        let first = RuleSpace::install(&directory, peer, code, |plan| {
            for rule in plan.rules.values_mut() {
                rule.budget.effects = effects.unwrap_or(rule.budget.effects);
            }
        })
        .await?;
        let mut this = Self {
            _dir: dir,
            directory,
            peer: peer.clone(),
            instances: vec![],
            events: Default::default(),
        };
        let mut turn = this.turn(&first).await?;
        let others = (1..count).map(|n| first.another(&mut turn, peer, 40 + n));
        let others = others.collect::<HostResult<Vec<_>>>()?;
        this.instances.push(first);
        this.instances.extend(others);
        drop(turn);
        // The space starts again with all of its instances.
        this.directory.park_idle(std::time::Duration::ZERO)?;
        Ok(this)
    }

    async fn turn(&self, space: &RuleSpace) -> HostResult<Turn> {
        let shared = &self.directory.shared;
        let mut turn = shared.turn(space.id).await.unwrap();
        turn.slot.wake(shared, space.id)?;
        Ok(turn)
    }

    async fn send(&self, to: usize, verb: &str, argument: Option<Argument>) -> HostResult<()> {
        let to = &self.instances[to];
        let mut turn = self.turn(to).await?;
        self.events.set(self.events.get() + 1);
        let event = (self.events.get(), &self.peer);
        to.submit_with(&self.directory.shared, &mut turn, event, verb, argument)
    }

    async fn link(&self, reader: usize, read: usize) -> HostResult<()> {
        let RuleSpace { id, instance, .. } = self.instances[read];
        // A session can name an instance only after the server sent it.
        self.peer.ids.lock().unwrap().sent(id, instance);
        let read = Argument::Handle(instance);
        self.send(reader, "link", Some(read)).await
    }

    /// The count of each instance.
    async fn counts(&self) -> HostResult<Vec<i64>> {
        let first = &self.instances[0];
        let turn = self.turn(first).await?;
        let store = turn.slot.live.as_ref().unwrap().core.store();
        let count = first.relation("count");
        let field = first.lock.fields[&count.relation.0].active["count"];
        let rows = store.read(|s| s.scan_relation(count))?;
        let value = |instance: &RuleSpace| {
            let row = rows.iter().find(|row| row.owner == instance.instance);
            match row.and_then(|row| row.fields.get(&field)) {
                Some(Value::Int(n)) => *n,
                Some(Value::Number(bits)) => f64::from_bits(*bits) as i64,
                None => 0,
                other => panic!("{other:?}"),
            }
        };
        Ok(self.instances.iter().map(value).collect())
    }

    /// The events that calls sent, also the refused ones.
    async fn sent(&self) -> HostResult<usize> {
        let first = &self.instances[0];
        let turn = self.turn(first).await?;
        let store = turn.slot.live.as_ref().unwrap().core.store();
        let marker = first.key(first.plan.rules.keys().next().unwrap().0);
        Ok(store.read(|s| s.scan_relation(marker))?.len())
    }
}

#[test]
fn a_change_reaches_the_calls_that_read_it_through_other_instances() {
    crate::directory::on_directory_stack(async || {
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_a, peer, _out) = connect(&host);
        let relays = Relays::new(&peer, RELAY, 4, None).await?;
        // The third reads the second, and the second reads the first.
        relays.link(1, 0).await?;
        relays.link(2, 1).await?;
        relays.send(0, "next", None).await?;
        assert_eq!(relays.counts().await?, [1, 2, 3, 0]);
        // Nothing is known of what a call reads after a restart.
        relays.directory.park_idle(std::time::Duration::ZERO)?;
        relays.send(0, "next", None).await?;
        assert_eq!(relays.counts().await?, [2, 3, 4, 0]);
        // A change of an instance that nobody reads causes no event.
        let sent = relays.sent().await?;
        relays.send(3, "next", None).await?;
        assert_eq!(relays.sent().await?, sent);
        Ok(())
    });
}

#[test]
fn independent_readers_do_not_add_hops_to_each_other_after_a_restart() {
    crate::directory::on_directory_stack(async || {
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_a, peer, _out) = connect(&host);
        let count = HOP_LIMIT as u8 + 3;
        let relays = Relays::new(&peer, RELAY, count, Some(1000)).await?;
        for reader in 1..count {
            relays.link(reader.into(), 0).await?;
        }
        relays.directory.park_idle(std::time::Duration::ZERO)?;
        relays.send(0, "next", None).await?;
        let mut expected = vec![2; count.into()];
        expected[0] = 1;
        assert_eq!(relays.counts().await?, expected);
        Ok(())
    });
}

/// An event that a handler passes on to another instance changes that one.
#[test]
fn a_change_that_another_instance_makes_reaches_the_calls() {
    crate::directory::on_directory_stack(async || {
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_a, peer, _out) = connect(&host);
        let relays = Relays::new(&peer, RELAY, 3, None).await?;
        relays.link(1, 0).await?;
        relays.link(2, 0).await?;
        relays.send(2, "push", None).await?;
        assert_eq!(relays.counts().await?, [1, 2, 2]);
        Ok(())
    });
}

#[test]
fn an_instance_that_reads_several_changed_ones_is_evaluated_after_them() {
    crate::directory::on_directory_stack(async || {
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_a, peer, _out) = connect(&host);
        let relays = Relays::new(&peer, RELAY, 6, None).await?;
        for n in 1..5 {
            relays.link(n, 0).await?;
            relays.link(5, n).await?;
        }
        let sent = relays.sent().await?;
        relays.send(0, "next", None).await?;
        assert_eq!(relays.counts().await?, [1, 2, 2, 2, 2, 3]);
        // The four rows of the last instance each send their event once.
        assert_eq!(relays.sent().await?, sent + 8);
        Ok(())
    });
}

/// The key comes from the first link. A stale count from the second link
/// cannot be repaired by sending another event for the same key.
#[test]
fn after_a_restart_a_reader_waits_for_both_inputs_before_using_its_key() {
    crate::directory::on_directory_stack(async || {
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_a, peer, _out) = connect(&host);
        let code = RELAY
            .replace("sent:s.from.map", "sent:s.from.slice(0,1).map")
            .replace(
                "row.relay.count+1",
                "row.relay.count+1+s.from.filter(r=>r.relay.count>1).length",
            );
        let relays = Relays::new(&peer, &code, 3, None).await?;
        // Put the dependent first in the order of instance IDs.
        let [last, middle] = if relays.instances[1].instance < relays.instances[2].instance {
            [1, 2]
        } else {
            [2, 1]
        };
        relays.link(middle, 0).await?;
        relays.link(last, 0).await?;
        relays.link(last, middle).await?;
        relays.directory.park_idle(std::time::Duration::ZERO)?;
        relays.send(0, "next", None).await?;
        let counts = relays.counts().await?;
        assert_eq!(counts[middle], 2);
        assert_eq!(counts[last], 3);
        Ok(())
    });
}

/// The forwarded event changes the middle instance's tick. Its call
/// sets the count that the sender must store under that tick.
#[test]
fn the_first_scans_after_a_restart_wait_for_a_forwarded_event() {
    crate::directory::on_directory_stack(async || {
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_a, peer, _out) = connect(&host);
        let code = r#"
import {pattern,handler,once,type InstanceRef,type PatternState,type Default,type Verb} from "@commonfabric/pattern-language";
type Shown=InstanceRef<{count:number;tick:number;next:Verb<void>}>;
interface State {from:Default<{relay:Shown}[],[]>; count:Default<number,0>; tick:Default<number,0>}
const link=handler<{relay:Shown},State>(({relay},s)=>{s.from.push({relay});});
const next=handler<void,State>((_,s)=>{s.tick+=1;});
const push=handler<void,State>((_,s)=>{for(const row of s.from) row.relay.next();});
const keep=handler<{count:number},State>(({count},s)=>{s.count=count;});
export const Relay=pattern((s:PatternState<State>)=>{
 const send=keep(s);
 return {link:link(s),next:next(s),push:push(s),send,count:s.count,tick:s.tick,
 sent:s.from.map(row=>({pending:once(send,{count:row.relay.count+1+s.tick},s.tick+row.relay.tick).pending}))};
});"#;
        let relays = Relays::new(&peer, code, 3, None).await?;
        relays.link(1, 0).await?;
        relays.link(2, 1).await?;
        assert_eq!(relays.counts().await?, [0, 1, 2]);
        relays.directory.park_idle(std::time::Duration::ZERO)?;
        relays.send(2, "push", None).await?;
        assert_eq!(relays.counts().await?, [0, 2, 3]);

        let last = &relays.instances[2];
        let turn = relays.turn(last).await?;
        let store = turn.slot.live.as_ref().unwrap().core.store();
        let markers = last.key(last.plan.rules.keys().next().unwrap().0);
        let rows = store.read(|s| s.scan_relation(markers))?;
        let mut depths = Vec::new();
        for row in rows {
            if row.fields[&0] == Value::Bytes(last.instance.to_vec()) {
                let Value::Int(depth) = row.fields[&4] else {
                    panic!("Missing depth");
                };
                depths.push(depth);
            }
        }
        depths.sort_unstable();
        assert_eq!(depths, [1, 2]);
        Ok(())
    });
}

#[test]
fn a_call_that_changes_the_instance_it_reads_stops_at_the_hop_limit() {
    crate::directory::on_directory_stack(async || {
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_a, peer, _out) = connect(&host);
        let relays = Relays::new(&peer, ECHO, 2, Some(100)).await?;
        relays.link(1, 0).await?;
        // The event past the limit is refused and recorded.
        assert_eq!(relays.sent().await?, HOP_LIMIT as usize + 1);
        assert_eq!(relays.counts().await?, [i64::from(HOP_LIMIT), 0]);
        Ok(())
    });
}

/// A reader over its allowance sends the event with a retry, and the instance
/// that reads the reader follows.
#[test]
fn a_reader_over_its_allowance_goes_on_later() {
    crate::directory::on_directory_stack(async || {
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_a, peer, _out) = connect(&host);
        let relays = Relays::new(&peer, RELAY, 3, Some(1)).await?;
        relays.link(1, 0).await?;
        let start = crate::lifecycle::now() + 60_000;
        let at = |time| {
            let relays = &relays;
            async move {
                let mut turn = relays.turn(&relays.instances[0]).await?;
                turn.slot.live.as_mut().unwrap().application.issue_time = Some(time);
                HostResult::Ok(())
            }
        };
        at(start).await?;
        relays.send(0, "next", None).await?;
        relays.link(2, 1).await?;
        relays.send(0, "next", None).await?;
        assert_eq!(relays.counts().await?, [2, 2, 3]);
        let shared = &relays.directory.shared;
        for _ in 0..4 {
            let mut turn = relays.turn(&relays.instances[0]).await?;
            let live = turn.slot.live.as_ref().unwrap();
            let next = live.application.issue_deadlines.first_key_value();
            let Some((&ingress, &at)) = next else {
                break;
            };
            turn.slot.update(|mut live| {
                live.application.issue_time = Some(at);
                Ok(live
                    .drain_issue_scan(Some(ingress), None, &shared.policy)?
                    .0)
            })?;
        }
        assert_eq!(relays.counts().await?, [2, 3, 4]);
        Ok(())
    });
}
