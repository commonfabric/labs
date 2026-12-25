//! What the server's own session for the creator of an instance keeps and loses
//! (VIEW-90).

use super::*;
use commonfabric_core_protocol::argument::Argument;
use commonfabric_core_store::{
    members::Subject,
    schema::{Value, admin::SpaceVerb},
};
use std::time::Duration;

fn open(path: &std::path::Path) -> HostResult<super::super::super::Directory> {
    let policy = super::super::super::CreationPolicy {
        default: Some(16),
        ..Default::default()
    };
    super::super::super::Directory::open(path, policy)
}

const SHELF: &str = r#"
import {pattern,handler,type PatternState,type Default} from "@commonfabric/pattern-language";
interface State {items:Default<{name:string}[],[]>}
const add=handler<void,State>((_,s)=>{s.items.push({name:"item"});});
export const Shelf=pattern((s:PatternState<State>)=>({add:add(s),items:s.items.map(item=>({name:item.name}))}));"#;

/// The same outputs, and a call of its own.
const CALLING_SHELF: &str = r#"
import {pattern,handler,once,type PatternState,type Default} from "@commonfabric/pattern-language";
interface State {items:Default<{name:string}[],[]>; full:Default<{note:string}[],[]>}
const add=handler<void,State>((_,s)=>{s.items.push({name:"item"});});
const tell=handler<{note:string},State>(({note},s)=>{s.full.push({note});});
export const Shelf=pattern((s:PatternState<State>)=>{
 const send=tell(s);
 return {add:add(s),send,items:s.items.map(item=>({name:item.name})),
 full:once(send,s.items.length>1000?{note:"full"}:undefined).pending};
});"#;

const READER: &str = r#"
import {pattern,handler,once,type InstanceRef,type PatternState,type Default} from "@commonfabric/pattern-language";
interface Entry {shelf:InstanceRef<{items:{name:string}[]}>}
interface State {shelves:Default<Entry[],[]>; count:Default<number,0>; told:Default<{note:string}[],[]>}
const link=handler<Entry,State>(({shelf},s)=>{s.shelves.push({shelf});});
const unlink=handler<void,State>((_,s)=>{for(const row of s.shelves) s.shelves.remove(row);});
const next=handler<void,State>((_,s)=>{s.count+=1;});
const tell=handler<{note:string},State>(({note},s)=>{s.told.push({note});});
export const Reader=pattern((s:PatternState<State>)=>{
 const send=tell(s);
 return {link:link(s),unlink:unlink(s),next:next(s),send,
 shelves:s.shelves.map(row=>({
  sent:once(send,s.count>0?{note:`${row.shelf.items.length} items`}:undefined,row.shelf.items.length).pending}))};
});"#;

const TASKS: &str = r#"
import {pattern,handler,once,type PatternState,type Default} from "@commonfabric/pattern-language";
interface State {tasks:Default<{text:string}[],[]>; saved:Default<{note:string}[],[]>}
const add=handler<void,State>((_,s)=>{s.tasks.push({text:"task"});});
const save=handler<{text:string},State>(({text},s)=>{s.saved.push({note:text});});
export const Tasks=pattern((s:PatternState<State>)=>{
 const send=save(s);
 return {add:add(s),send,tasks:s.tasks.map(task=>({pending:once(send,{text:task.text}).pending}))};
});"#;

/// An instance whose call reads `size` rows of another space.
struct Shelves {
    _dir: tempfile::TempDir,
    directory: super::super::super::Directory,
    shelf: RuleSpace,
    reader: RuleSpace,
}

impl Shelves {
    /// `shelf` is the pattern in the other space.
    async fn new(creator: &Arc<Peer>, shelf: &str, size: u64) -> HostResult<Self> {
        Self::with(creator, shelf, READER, size).await
    }

    async fn with(creator: &Arc<Peer>, shelf: &str, reader: &str, size: u64) -> HostResult<Self> {
        let dir = tempfile::tempdir()?;
        let directory = open(dir.path())?;
        let shelf = RuleSpace::install(&directory, creator, shelf, |_| {}).await?;
        let reader = RuleSpace::install_seeded(&directory, creator, 4, reader, |_| {}).await?;
        let this = Self {
            _dir: dir,
            directory,
            shelf,
            reader,
        };
        this.add(creator, 1).await?;
        this.link(creator, 9, (&this.reader, &this.shelf)).await?;
        let shared = &this.directory.shared;
        let names = this.shelf.relation("name");
        // One transaction can hold only so many rows.
        for from in (1..size).step_by(500) {
            let mut turn = this.turn(&this.shelf).await?;
            let rows = from..size.min(from + 500);
            this.shelf.copies(shared, &mut turn, names, rows, true)?;
            drop(turn);
            this.directory.park_idle(std::time::Duration::ZERO)?;
        }
        Ok(this)
    }

    /// The space of `space`, loaded.
    async fn turn(&self, space: &RuleSpace) -> HostResult<Turn> {
        let shared = &self.directory.shared;
        let mut turn = shared.turn(space.id).await.unwrap();
        turn.slot.wake(shared, space.id)?;
        Ok(turn)
    }

    /// Gives `reader` a reference to `shelf`.
    async fn link(
        &self,
        peer: &Arc<Peer>,
        n: u8,
        (reader, shelf): (&RuleSpace, &RuleSpace),
    ) -> HostResult<()> {
        let mut turn = self.turn(reader).await?;
        let (space, instance) = (shelf.id, shelf.instance);
        // A session can name an instance only after the server sent it.
        peer.ids.lock().unwrap().sent(space, instance);
        let shelf = Argument::ExternalInstance { space, instance };
        let shared = &self.directory.shared;
        reader.submit_with(shared, &mut turn, (n, peer), "link", Some(shelf))?;
        finish(shared, &mut turn)
    }

    async fn set_role(&self, space: &RuleSpace, member: &Peer, role: Role) -> HostResult<()> {
        let mut turn = self.turn(space).await?;
        let member = Subject::Principal(member.session.principal);
        space.edit(&self.directory.shared, &mut turn, |store| {
            Ok(store.set_member(member, Some(role))?)
        })
    }

    /// Lets `member` write in the space of the call. They do not belong to the
    /// other one, so an event of theirs loads nothing of it.
    async fn admit(&self, member: &Peer) -> HostResult<()> {
        self.set_role(&self.reader, member, Role::Writer).await
    }

    /// `peer` leaves the other space by a request of their own.
    async fn leave(&self, peer: &Arc<Peer>) -> HostResult<()> {
        let turn = self.turn(&self.shelf).await?;
        let live = turn.slot.live.as_ref().unwrap();
        let verb = SpaceVerb::Leave;
        let event = crate::protocol::EventMessage {
            space: self.shelf.id.to_vec(),
            instance: live.instance.to_vec(),
            handler: verb.id() as u32,
            client_event_id: vec![99; 32],
            plan: None,
            created_at_ms: crate::lifecycle::now() as f64,
            arguments: verb.arguments(),
            evidence: None,
            session_values: vec![],
            owning_row: None,
            dependencies: vec![],
        };
        let shared = &self.directory.shared;
        shared.dispatch(
            Some(turn),
            Default::default(),
            peer,
            Request::View(ClientMessage::Event(event), Default::default()),
            Default::default(),
            Default::default(),
        )?;
        let turn = self.turn(&self.shelf).await?;
        let role = turn
            .slot
            .live
            .as_ref()
            .unwrap()
            .core
            .role(peer.session.principal);
        assert_eq!(role, None);
        Ok(())
    }

    /// The events that the call has sent. Its key is the number of rows.
    async fn sent(&self) -> HostResult<usize> {
        let turn = self.turn(&self.reader).await?;
        let store = turn.slot.live.as_ref().unwrap().core.store();
        let marker = self
            .reader
            .key(self.reader.plan.rules.keys().next().unwrap().0);
        Ok(store.read(|s| s.scan_relation(marker))?.len())
    }

    /// Adds a row to the other space.
    async fn add(&self, peer: &Arc<Peer>, n: u8) -> HostResult<()> {
        let mut turn = self.turn(&self.shelf).await?;
        self.shelf
            .submit(&self.directory.shared, &mut turn, n, peer, "add")
    }

    /// Commits a change that the call depends on. Returns the rows that it loads.
    async fn next(&self, peer: &Arc<Peer>, n: u8) -> HostResult<usize> {
        self.change(&self.reader, peer, n).await
    }

    async fn change(&self, reader: &RuleSpace, peer: &Arc<Peer>, n: u8) -> HostResult<usize> {
        let shared = &self.directory.shared;
        let mut turn = self.turn(reader).await?;
        rows_loaded(|| {
            reader.submit(shared, &mut turn, n, peer, "next")?;
            finish(shared, &mut turn)
        })
    }

    /// The number of instances of other spaces whose rows are kept.
    async fn kept(&self) -> HostResult<usize> {
        let mut turn = self.turn(&self.reader).await?;
        finish(&self.directory.shared, &mut turn)?;
        let live = turn.slot.live.as_ref().unwrap();
        Ok(live.application.foreign.borrow().len())
    }

    /// Makes `owner` the only member of the space of `space`.
    async fn hand_over(&self, space: &RuleSpace, from: &Peer, owner: &Peer) -> HostResult<()> {
        let mut turn = self.turn(space).await?;
        space.edit(&self.directory.shared, &mut turn, |store| {
            let [first, second] = [owner, from].map(|p| Subject::Principal(p.session.principal));
            store.set_member(first, Some(Role::Owner))?;
            Ok(store.set_member(second, None)?)
        })
    }
}

/// Ends a request, as the directory does after each.
fn finish(shared: &Arc<Shared>, turn: &mut Turn) -> HostResult<()> {
    turn.slot.update(|mut live| {
        shared.finish_sources(&mut live)?;
        Ok(live)
    })
}

/// Nobody has a subscription. The first evaluation loads the rows, and the next
/// one after a change in the other space.
#[test]
fn a_call_keeps_the_rows_of_another_space_until_they_change() {
    on_worker_stack(|| async {
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_a, creator, _out_a) = connect(&host);
        let (_b, member, _out_b) = connect_as(&host, AuthorityCase::Direct, 5);
        let mut loads = vec![];
        for size in [20, 200] {
            let shelves = Shelves::new(&creator, SHELF, size).await?;
            shelves.admit(&member).await?;
            let mut rows = vec![];
            for n in 1..=5 {
                if n == 4 {
                    shelves.add(&creator, 2).await?;
                }
                rows.push(shelves.next(&member, n).await?);
            }
            let changed = [rows.remove(0), rows.remove(2)];
            assert!(changed.iter().all(|&rows| rows >= size as usize));
            loads.push(rows);
            assert_eq!(shelves.sent().await?, 2);
        }
        assert_eq!(loads[0], loads[1]);
        Ok(())
    });
}

/// The values of a list are not kept where the other pattern has calls itself.
#[test]
fn a_list_of_a_pattern_with_calls_is_loaded_each_time() {
    on_worker_stack(|| async {
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_a, creator, _out_a) = connect(&host);
        let (_b, member, _out_b) = connect_as(&host, AuthorityCase::Direct, 5);
        let shelves = Shelves::new(&creator, CALLING_SHELF, 20).await?;
        shelves.admit(&member).await?;
        for n in 1..=2 {
            assert!(shelves.next(&member, n).await? >= 20);
            assert_eq!(shelves.kept().await?, 0);
        }
        Ok(())
    });
}

/// The creator leaves the other space while its rows are kept for the call.
#[test]
fn a_call_does_not_read_kept_rows_after_its_creator_left() {
    on_worker_stack(|| async {
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_a, creator, _out_a) = connect(&host);
        let (_b, other, _out_b) = connect_as(&host, AuthorityCase::Direct, 5);
        let shelves = Shelves::new(&creator, SHELF, 3).await?;
        let shelf = &shelves.shelf;
        shelves.set_role(shelf, &other, Role::Owner).await?;
        shelves.next(&creator, 1).await?;
        assert_eq!((shelves.kept().await?, shelves.sent().await?), (1, 1));
        shelves.leave(&creator).await?;
        assert_eq!(shelves.kept().await?, 0);
        shelves.add(&other, 2).await?;
        shelves.next(&creator, 2).await?;
        assert_eq!((shelves.kept().await?, shelves.sent().await?), (0, 1));
        Ok(())
    });
}

/// What a call makes of the rows of another space can be stored in a field that
/// declares no readers where everyone may read that space.
#[test]
fn a_call_stores_what_it_read_in_another_space() {
    on_worker_stack(|| async {
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_a, creator, _out_a) = connect(&host);
        let shelves = Shelves::new(&creator, SHELF, 3).await?;
        let shared = &shelves.directory.shared;
        let mut turn = shelves.turn(&shelves.shelf).await?;
        shelves.shelf.edit(shared, &mut turn, |store| {
            Ok(store.set_member(Subject::Everyone, Some(Role::Reader))?)
        })?;
        drop(turn);
        // The third evaluation loads the rows again.
        for n in 1..=3 {
            if n == 3 {
                shelves.add(&creator, 2).await?;
            }
            shelves.next(&creator, n).await?;
        }
        let mut turn = shelves.turn(&shelves.reader).await?;
        finish(shared, &mut turn)?;
        let store = turn.slot.live.as_ref().unwrap().core.store();
        let told = store.read(|s| s.scan_relation(shelves.reader.relation("note")))?;
        let notes = told.iter().flat_map(|row| row.fields.values().cloned());
        let notes = BTreeSet::from_iter(notes.map(|note| format!("{note:?}")));
        let expected = ["3 items", "4 items"];
        let expected = expected.map(|note| format!("{:?}", Value::text(&note.into())));
        assert_eq!(notes, expected.into());
        Ok(())
    });
}

#[test]
fn two_instances_of_a_creator_keep_the_rows_that_each_reads() {
    on_worker_stack(|| async {
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_a, creator, _out_a) = connect(&host);
        let (_b, member, _out_b) = connect_as(&host, AuthorityCase::Direct, 5);
        let shelves = Shelves::new(&creator, SHELF, 20).await?;
        shelves.admit(&member).await?;
        let shared = &shelves.directory.shared;
        let other = {
            let mut turn = shelves.turn(&shelves.shelf).await?;
            let other = shelves.shelf.another(&mut turn, &creator, 34)?;
            other.submit(shared, &mut turn, 2, &creator, "add")?;
            other
        };
        let mut turn = shelves.turn(&shelves.reader).await?;
        let second = shelves.reader.another(&mut turn, &creator, 35)?;
        drop(turn);
        shelves.link(&creator, 10, (&second, &other)).await?;
        let first = &shelves.reader;
        let mut rows = vec![];
        for n in 1..=3 {
            for (reader, n) in [(first, n), (&second, n + 10)] {
                rows.push(shelves.change(reader, &member, n).await?);
            }
            assert_eq!(shelves.kept().await?, 2);
        }
        assert_eq!(rows[2..4], rows[4..6]);
        assert!(rows[4] < 20, "{rows:?}");
        Ok(())
    });
}

#[test]
fn nothing_of_another_space_is_kept_without_a_call_that_may_read_it() {
    on_worker_stack(|| async {
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_a, creator, _out_a) = connect(&host);
        let (_b, other, _out_b) = connect_as(&host, AuthorityCase::Direct, 5);
        // The creator leaves the space of the call.
        let shelves = Shelves::new(&creator, SHELF, 3).await?;
        shelves.next(&creator, 1).await?;
        assert_eq!(shelves.kept().await?, 1);
        let (reader, shelf) = (&shelves.reader, &shelves.shelf);
        shelves.hand_over(reader, &creator, &other).await?;
        assert_eq!(shelves.kept().await?, 0);
        shelves.next(&other, 2).await?;
        assert_eq!(shelves.kept().await?, 0);
        // They leave the other space.
        shelves.hand_over(reader, &other, &creator).await?;
        shelves.next(&creator, 3).await?;
        assert_eq!(shelves.kept().await?, 1);
        shelves.hand_over(shelf, &creator, &other).await?;
        shelves.next(&creator, 4).await?;
        assert_eq!(shelves.kept().await?, 0);
        // Another plan may have no call.
        shelves.hand_over(shelf, &other, &creator).await?;
        shelves.next(&creator, 5).await?;
        assert_eq!(shelves.kept().await?, 1);
        let mut turn = shelves.turn(reader).await?;
        turn.slot.update(|mut live| {
            live.retire_engine()?;
            Ok(live)
        })?;
        drop(turn);
        assert_eq!(shelves.kept().await?, 0);
        // The reference is removed.
        shelves.next(&creator, 6).await?;
        assert_eq!(shelves.kept().await?, 1);
        let shared = &shelves.directory.shared;
        let mut turn = shelves.turn(reader).await?;
        reader.submit(shared, &mut turn, 7, &creator, "unlink")?;
        drop(turn);
        assert_eq!(shelves.kept().await?, 0);
        // The instance with the call is removed.
        shelves.link(&creator, 10, (reader, shelf)).await?;
        shelves.next(&creator, 11).await?;
        assert_eq!(shelves.kept().await?, 1);
        let mut turn = shelves.turn(reader).await?;
        let live = turn.slot.live.as_mut().unwrap();
        let instance = commonfabric_core_ir::identity::Id::from_bytes(reader.instance);
        live.core
            .remove(creator.session, instance, reader.created as i64)
            .unwrap();
        drop(turn);
        assert_eq!(shelves.kept().await?, 0);
        Ok(())
    });
}

/// The events of the rows that were added without the creator's access stay
/// refused after a restart. A row that is added with it again has its event.
#[test]
fn a_restart_does_not_send_what_a_creator_without_access_was_refused() {
    on_worker_stack(|| async {
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_a, creator, _out_a) = connect(&host);
        let (_b, other, _out_b) = connect_as(&host, AuthorityCase::Direct, 5);
        let dir = tempfile::tempdir()?;
        let mut directory = open(dir.path())?;
        let space = RuleSpace::install(&directory, &creator, TASKS, |_| {}).await?;
        let path = super::super::super::sharded_path(&dir.path().join("data"), space.id);
        let set_role = |peer: &Peer, role| -> HostResult<()> {
            let mut store = Store::open(path.join("space.sqlite"))?;
            store.set_member(Subject::Principal(peer.session.principal), role)?;
            store.park()?;
            Ok(())
        };
        set_role(&other, Some(Role::Owner))?;
        set_role(&creator, None)?;
        for n in 1..=3 {
            if n == 2 {
                directory.shutdown().await;
                drop(directory);
                directory = open(dir.path())?;
            }
            if n == 3 {
                directory.park_idle(Duration::ZERO)?;
                set_role(&creator, Some(Role::Writer))?;
            }
            let shared = &directory.shared;
            let mut turn = shared.turn(space.id).await.unwrap();
            turn.slot.wake(shared, space.id)?;
            space.submit(shared, &mut turn, n, &other, "add")?;
        }
        directory.park_idle(Duration::ZERO)?;
        let store = Store::open(path.join("space.sqlite"))?;
        let marker = space.key(space.plan.rules.keys().next().unwrap().0);
        let rows = store.read(|s| s.scan_relation(marker))?;
        let error = Value::text(&"creator-lost-access".into());
        let refused = Value::Record([(0, error), (1, Value::Bool(false))].into());
        let refused = rows.iter().filter(|row| row.fields[&11] == refused);
        assert_eq!((rows.len(), refused.count()), (3, 2), "{rows:?}");
        let saved = store.read(|s| s.scan_relation(space.relation("note")))?;
        assert_eq!(saved.len(), 1);
        Ok(())
    });
}

/// TEMPORARY: loads the rows for each evaluation, as main does.
pub(in crate::directory) static DROP: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// TEMPORARY: what a change costs a call that counts the rows of another space.
#[test]
fn measure_kept() {
    on_worker_stack(|| async {
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_a, creator, _out_a) = connect(&host);
        let (_b, member, _out_b) = connect_as(&host, AuthorityCase::Direct, 5);
        for size in [100, 1000, 10000] {
            for main in [true, false] {
                DROP.store(main, std::sync::atomic::Ordering::Relaxed);
                let start = std::time::Instant::now();
                let shelves = Shelves::new(&creator, SHELF, size).await?;
                shelves.admit(&member).await?;
                for n in 1..=3 {
                    shelves.next(&member, n).await?;
                }
                let setup = start.elapsed().as_secs_f64() * 1e3;
                let (mut own, mut other, mut rows) = (0.0, 0.0, [0, 0]);
                for n in 4..14 {
                    let start = std::time::Instant::now();
                    rows[0] += shelves.next(&member, n).await?;
                    own += start.elapsed().as_secs_f64() * 1e3;
                }
                for n in 14..19 {
                    shelves.add(&creator, n).await?;
                    let start = std::time::Instant::now();
                    rows[1] += shelves.next(&member, n).await?;
                    other += start.elapsed().as_secs_f64() * 1e3;
                }
                eprintln!(
                    "MEASURED {size} rows, as main {main}: own change {:.1} ms, {} rows; after a change there {:.1} ms, {} rows; setup {setup:.0} ms",
                    own / 10.0,
                    rows[0] / 10,
                    other / 5.0,
                    rows[1] / 5
                );
            }
        }
        Ok(())
    });
    panic!("MEASURED all");
}
