"""Adds a test that measures rounds of events to the server's tests. Run it in
`runtime/core`. It works on a checkout with and without VIEW-112."""

path = "server/src/directory/routing.rs"
source = open(path).read()
before = "    type CompiledRules = (\n"
assert source.count(before) == 1
test = '''    /// Measures how long others wait for two spaces while a change in one makes
    /// a list in the other one send an event for each row.
    #[tokio::test]
    async fn measure_events_after_a_change_in_another_space() -> HostResult<()> {
        println!("| rows | all sent after ms | longest wait for the list's space ms | for the changed space ms | median wait ms | reads |");
        println!("| ---: | ---: | ---: | ---: | ---: | ---: |");
        for rows in [80, 320, 640] {
            measure_events(rows).await?;
        }
        Ok(())
    }

    async fn measure_events(rows: usize) -> HostResult<()> {
        use super::super::catalog::EdgeKind;
        use commonfabric_core_protocol::argument::Argument;
        use std::time::{Duration, Instant};
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_lease, peer, _out) = connect(&host);
        let dir = tempfile::tempdir()?;
        let policy = super::super::CreationPolicy {
            default: Some(4),
            ..Default::default()
        };
        let directory = super::super::Directory::open(dir.path(), policy)?;
        let shared = &directory.shared;
        let board = r#"
import {pattern,handler,type PatternState,type Default} from "@commonfabric/pattern-language";
interface State {n:Default<number,0>}
const add=handler<void,State>((_,s)=>{s.n+=1;});
export const Board=pattern((s:PatternState<State>)=>({n:s.n,add:add(s)}));"#;
        let listener = r#"
import {pattern,handler,once,type PatternState,type Default,type InstanceRef} from "@commonfabric/pattern-language";
type Board=InstanceRef<{n:number}>;
interface State {board?:Board; tasks:Default<{text:string}[],[]>; told:Default<{note:string}[],[]>}
const connect=handler<{board:Board},State>(({board},s)=>{s.board=board;});
const fill=handler<void,State>((_,s)=>{for(let n=0;n<80;n+=1) s.tasks.push({text:`task ${n}`});});
const tell=handler<{text:string},State>(({text},s)=>{s.told.push({note:text});});
export const Listener=pattern((s:PatternState<State>)=>{
 const {board}=s;
 const send=tell(s);
 const open=board!==undefined&&board.n>0;
 return {connect:connect(s),fill:fill(s),send,
 tasks:s.tasks.map(task=>({pending:once(send,open?{text:task.text}:undefined,"open").pending}))};
});"#;
        let listener = RuleSpace::install(&directory, &peer, listener, |_| {}).await?;
        let board = RuleSpace::install_seeded(&directory, &peer, 9, board, |_| {}).await?;
        let mut turn = shared.turn(board.id).await?;
        turn.slot.wake(shared, board.id)?;
        board.edit(shared, &mut turn, |store| {
            use commonfabric_core_store::members::Subject;
            store.set_member(Subject::Everyone, Some(Role::Reader))?;
            Ok(())
        })?;
        drop(turn);
        peer.ids.lock().unwrap().sent(board.id, board.instance);
        let reference = Argument::ExternalInstance {
            space: board.id,
            instance: board.instance,
        };
        let mut turn = shared.turn(listener.id).await?;
        turn.slot.wake(shared, listener.id)?;
        listener.submit_with(shared, &mut turn, (1, &peer), "connect", Some(reference))?;
        for n in 0..rows / 80 {
            listener.submit(shared, &mut turn, 2 + n as u8, &peer, "fill")?;
        }
        drop(turn);
        let watches = BTreeMap::from([(board.id, EdgeKind::RuleTrigger)]);
        shared.catalog.replace_views(listener.id, &watches)?;

        let mut turn = shared.turn(board.id).await?;
        turn.slot.wake(shared, board.id)?;
        board.submit(shared, &mut turn, 100, &peer, "add")?;
        shared.invalidate_from(board.id, Some(RuleCause::session(&peer)))?;
        drop(turn);
        let began = Instant::now();
        let mut waits = [vec![], vec![]];
        loop {
            tokio::time::sleep(Duration::from_millis(10)).await;
            let asked = Instant::now();
            drop(shared.turn(board.id).await?);
            waits[1].push(asked.elapsed());
            let asked = Instant::now();
            let mut turn = shared.turn(listener.id).await?;
            waits[0].push(asked.elapsed());
            turn.slot.wake(shared, listener.id)?;
            let store = turn.slot.live.as_ref().unwrap().core.store();
            if store.read(|s| s.scan_relation(listener.relation("note")))?.len() == rows {
                break;
            }
            assert!(began.elapsed() < Duration::from_secs(600));
        }
        let ms = |time: Duration| time.as_secs_f64() * 1000.0;
        for waits in &mut waits {
            waits.sort();
        }
        let list = &waits[0];
        println!(
            "| {rows} | {:.0} | {:.0} | {:.0} | {:.1} | {} |",
            ms(began.elapsed()),
            ms(*list.last().unwrap()),
            ms(*waits[1].last().unwrap()),
            ms(list[list.len() / 2]),
            list.len(),
        );
        directory.shutdown().await;
        Ok(())
    }

'''
open(path, "w").write(source.replace(before, test + before))
