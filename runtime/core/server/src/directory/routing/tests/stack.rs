//! Evaluates a deeply nested call on the threads that do not belong to a
//! directory worker.

use super::*;
use crate::directory::{CreationPolicy, Directory, catalog::PendingRule};
use commonfabric_core_store::schema::Value;

/// Set in the process that evaluates the call.
const EVALUATES: &str = "CF_TEST_EVALUATES_DEEP_CALL";

/// How many lists contain the call. The compiler refuses another one.
const LISTS: usize = 12;

/// How many helpers call each other. The next one would pass the bound on
/// calls that a run may nest.
const HELPERS: usize = 13;

/// How many conditions contain each call of a helper. The compiler refuses
/// another one in a chain of this length.
const CONDITIONS: usize = 3;

/// An overflow would end the process and with it every other test, so the
/// evaluation has a process of its own.
#[test]
fn a_deep_call_fits_the_stack_of_every_thread_that_evaluates_it() {
    if std::env::var_os(EVALUATES).is_none() {
        let name = concat!(
            "directory::routing::tests::stack::",
            "a_deep_call_fits_the_stack_of_every_thread_that_evaluates_it"
        );
        let run = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", name, "--nocapture"])
            .env(EVALUATES, "1")
            .env_remove("RUST_MIN_STACK")
            .output()
            .unwrap();
        let output = String::from_utf8_lossy(&run.stdout);
        let error = String::from_utf8_lossy(&run.stderr);
        assert!(output.contains("1 passed"), "{output}{error}");
        return;
    }
    let runtime = crate::launch::runtime().unwrap();
    std::thread::scope(|scope| {
        let worker = std::thread::Builder::new().stack_size(crate::launch::STACK_BYTES);
        let run = || runtime.block_on(evaluate_deep_call()).unwrap();
        worker.spawn_scoped(scope, run).unwrap().join().unwrap();
    });
}

/// Sends the event of the call for a commit of its own space, for a change in
/// another space, and after its rule's allowance held it back.
async fn evaluate_deep_call() -> HostResult<()> {
    let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
    let (_lease, creator, _output) = connect(&host);
    let dir = tempfile::tempdir()?;
    let policy = CreationPolicy {
        default: Some(1),
        ..Default::default()
    };
    let directory = Directory::open(dir.path(), policy)?;
    let shared = &directory.shared;
    let space = RuleSpace::install(&directory, &creator, &deep_call(), |plan| {
        let budget = &mut plan.rules.values_mut().next().unwrap().budget;
        // The third event waits, and no window ends while the test runs.
        budget.effects = 2;
        budget.interval_seconds = 4_000_000_000;
    })
    .await?;
    let saved = |turn: &Turn| -> HostResult<usize> {
        let store = turn.slot.live.as_ref().unwrap().core.store();
        let relation = space.relation("note");
        Ok(store.read(|s| s.scan_relation(relation))?.len())
    };

    let mut turn = shared.turn(space.id).await.unwrap();
    turn.slot.wake(shared, space.id)?;
    space.submit(shared, &mut turn, 1, &creator, "add")?;
    assert_eq!(saved(&turn)?, 1);

    let tasks = space.relation("text");
    let text = space.lock.fields[&tasks.relation.0].active["text"];
    space.edit(shared, &mut turn, |store| {
        let mut row = store.read(|s| s.scan_relation(tasks))?.pop().unwrap();
        row.fields.insert(text, Value::text(&"changed".into()));
        Ok(store.write(|w| w.upsert(tasks, &row))?)
    })?;
    drop(turn);
    let source = [9; 32];
    let cause = PendingRule {
        id: 1,
        consumer: space.id,
        cut: RuleCut {
            source,
            generation: 0,
            position: 1,
        },
        writer: RuleWriter::new(creator.session.principal, Some(&creator)),
    };
    let cause = RuleTurn {
        cause,
        peer: None,
        current: true,
        deferred: Default::default(),
        executed: Default::default(),
    };
    let homes = BTreeSet::from([source]);
    let refresh =
        shared.refresh_sources(space.id, homes, None, Default::default(), true, Some(cause));
    assert!(matches!(refresh.await?, Refreshed::Done));
    let mut turn = shared.turn(space.id).await.unwrap();
    assert_eq!(saved(&turn)?, 2);

    space.submit(shared, &mut turn, 2, &creator, "change")?;
    assert_eq!(saved(&turn)?, 2);
    let application = &mut turn.slot.live.as_mut().unwrap().application;
    let (&ingress, &at) = application.issue_deadlines.first_key_value().unwrap();
    application.issue_time = Some(at);
    let host = shared.clone();
    let retry = move || {
        let held = HeldBy::Commit(ingress);
        let sent = host.send_held(&mut turn, space.id, held, &Weak::new(), at);
        sent.map(|retry| (matches!(retry, HeldRetry::Done), turn))
    };
    let (done, turn) = tokio::task::spawn_blocking(retry).await??;
    assert!(done);
    assert_eq!(saved(&turn)?, 3);
    Ok(())
}

/// A pattern with one call within [`LISTS`] lists, whose argument passes
/// through [`HELPERS`] helpers.
fn deep_call() -> String {
    let helpers = (0..HELPERS).map(|n| {
        let result = match n + 1 {
            HELPERS => "x".into(),
            next => (0..CONDITIONS).fold(format!("f{next}(x)"), |inner, condition| {
                format!("(x!==\"{n}-{condition}\"?{inner}:x)")
            }),
        };
        format!("function f{n}(x:string):string{{return {result};}}\n")
    });
    let call = "({pending:once(send,{text:f0(task.text)}).pending})".to_owned();
    let lists = (1..LISTS).fold(call, |inner, _| {
        format!("({{inner:s.tasks.map(task=>{inner})}})")
    });
    format!(
        r#"
import {{pattern,handler,once,type PatternState,type Default}} from "@commonfabric/pattern-language";
interface State {{tasks:Default<{{text:string}}[],[]>; saved:Default<{{note:string}}[],[]>}}
{helpers}
const add=handler<void,State>((_,s)=>{{s.tasks.push({{text:"new"}});}});
const change=handler<void,State>((_,s)=>{{for(const task of s.tasks) task.text="changed again";}});
const save=handler<{{text:string}},State>(({{text}},s)=>{{s.saved.push({{note:text}});}});
export const Tasks=pattern((s:PatternState<State>)=>{{
 const send=save(s);
 return {{add:add(s),change:change(s),send,tasks:s.tasks.map(task=>{lists})}};
}});"#,
        helpers = helpers.collect::<String>()
    )
}
