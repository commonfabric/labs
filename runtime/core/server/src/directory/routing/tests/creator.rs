//! What the server's own session for the creator of an instance keeps and loses
//! (VIEW-90).

use super::*;
use commonfabric_core_protocol::argument::Argument;
use commonfabric_core_store::{members::Subject, schema::Value};
use std::time::Duration;

fn open(path: &std::path::Path) -> HostResult<super::super::super::Directory> {
    let policy = super::super::super::CreationPolicy {
        default: Some(2),
        ..Default::default()
    };
    super::super::super::Directory::open(path, policy)
}

const SHELF: &str = r#"
import {pattern,handler,type PatternState,type Default} from "@commonfabric/pattern-language";
interface State {items:Default<{name:string}[],[]>}
const add=handler<void,State>((_,s)=>{s.items.push({name:"item"});});
export const Shelf=pattern((s:PatternState<State>)=>({add:add(s),items:s.items.map(item=>({name:item.name}))}));"#;

const READER: &str = r#"
import {pattern,handler,once,type InstanceRef,type PatternState,type Default} from "@commonfabric/pattern-language";
interface Entry {shelf:InstanceRef<{items:{name:string}[]}>}
interface State {shelves:Default<Entry[],[]>; count:Default<number,0>; told:Default<{note:string}[],[]>}
const link=handler<Entry,State>(({shelf},s)=>{s.shelves.push({shelf});});
const next=handler<void,State>((_,s)=>{s.count+=1;});
const tell=handler<{note:string},State>(({note},s)=>{s.told.push({note});});
export const Reader=pattern((s:PatternState<State>)=>{
 const send=tell(s);
 return {link:link(s),next:next(s),send,
 shelves:s.shelves.map(row=>({
  sent:once(send,s.count>0?{note:`${row.shelf.items.length} items`}:undefined).pending}))};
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
    async fn new(creator: &Arc<Peer>, size: u64) -> HostResult<Self> {
        let dir = tempfile::tempdir()?;
        let directory = open(dir.path())?;
        let shelf = RuleSpace::install(&directory, creator, SHELF, |_| {}).await?;
        let reader = RuleSpace::install_seeded(&directory, creator, READER, 4, |_| {}).await?;
        let this = Self {
            _dir: dir,
            directory,
            shelf,
            reader,
        };
        this.add(creator, 1).await?;
        let shared = &this.directory.shared;
        let mut turn = shared.turn(this.reader.id).await.unwrap();
        turn.slot.wake(shared, this.reader.id)?;
        let (space, instance) = (this.shelf.id, this.shelf.instance);
        let shelf = Argument::ExternalInstance { space, instance };
        let link = (9, "link", [(0, shelf)].into());
        this.reader.call(shared, &mut turn, link, creator)?;
        drop(turn);
        let mut turn = shared.turn(this.shelf.id).await.unwrap();
        let names = this.shelf.relation("name");
        this.shelf.copies(shared, &mut turn, names, 1..size, true)?;
        drop(turn);
        Ok(this)
    }

    /// Adds a row to the other space.
    async fn add(&self, peer: &Arc<Peer>, n: u8) -> HostResult<()> {
        let shared = &self.directory.shared;
        let mut turn = shared.turn(self.shelf.id).await.unwrap();
        turn.slot.wake(shared, self.shelf.id)?;
        self.shelf.submit(shared, &mut turn, n, peer, "add")
    }

    /// Commits a change that the call depends on. Returns the rows that it loads.
    async fn next(&self, peer: &Arc<Peer>, n: u8) -> HostResult<usize> {
        let shared = &self.directory.shared;
        let mut turn = shared.turn(self.reader.id).await.unwrap();
        turn.slot.wake(shared, self.reader.id)?;
        rows_loaded(|| {
            self.reader.submit(shared, &mut turn, n, peer, "next")?;
            turn.slot.update(|mut live| {
                shared.finish_sources(&mut live)?;
                Ok(live)
            })
        })
    }

    /// The number of instances of other spaces whose rows are kept.
    async fn kept(&self) -> usize {
        let turn = self.directory.shared.turn(self.reader.id).await.unwrap();
        let live = turn.slot.live.as_ref().unwrap();
        live.application.foreign.borrow().len()
    }
}

/// Nobody has a subscription. The first evaluation loads the rows, and the next
/// one after a change in the other space.
#[tokio::test]
async fn a_call_keeps_the_rows_of_another_space_until_they_change() -> HostResult<()> {
    let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
    let (_a, creator, _out) = connect(&host);
    let mut loads = vec![];
    for size in [20, 200] {
        let shelves = Shelves::new(&creator, size).await?;
        let mut rows = vec![];
        for n in 1..=5 {
            if n == 4 {
                shelves.add(&creator, 2).await?;
            }
            rows.push(shelves.next(&creator, n).await?);
        }
        assert!(rows[0] >= size as usize, "{rows:?}");
        assert!(rows[3] > size as usize, "{rows:?}");
        let reader = &shelves.reader;
        let turn = shelves.directory.shared.turn(reader.id).await.unwrap();
        let store = turn.slot.live.as_ref().unwrap().core.store();
        let told = store.read(|s| s.scan_relation(reader.relation("note")))?;
        let note = reader.lock.fields[&reader.relation("note").relation.0].active["note"];
        let text = Value::text(&format!("{size} items").as_str().into());
        assert_eq!(told.len(), 1);
        assert_eq!(told[0].fields[&note], text);
        loads.push([rows[1], rows[2], rows[4]]);
    }
    assert_eq!(loads[0], loads[1]);
    Ok(())
}

#[tokio::test]
async fn nothing_of_another_space_is_kept_for_a_creator_without_access() -> HostResult<()> {
    let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
    let (_a, creator, _out_a) = connect(&host);
    let (_b, other, _out_b) = connect_as(&host, AuthorityCase::Direct, 5);
    let shelves = Shelves::new(&creator, 3).await?;
    shelves.next(&creator, 1).await?;
    assert_eq!(shelves.kept().await, 1);
    let shared = &shelves.directory.shared;
    let mut turn = shared.turn(shelves.reader.id).await.unwrap();
    shelves.reader.edit(shared, &mut turn, |store| {
        let [first, second] = [&other, &creator].map(|p| Subject::Principal(p.session.principal));
        store.set_member(first, Some(Role::Owner))?;
        Ok(store.set_member(second, None)?)
    })?;
    drop(turn);
    shelves.next(&other, 2).await?;
    assert_eq!(shelves.kept().await, 0);
    Ok(())
}

/// The events of the rows that were added without the creator's access stay
/// refused after a restart. A row that is added with it again has its event.
#[tokio::test]
async fn a_restart_does_not_send_what_a_creator_without_access_was_refused() -> HostResult<()> {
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
}
