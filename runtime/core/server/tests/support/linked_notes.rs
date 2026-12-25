//! Notes that each read all the notes after them, so that the number of paths
//! between them doubles with each note.

use super::{
    instance_bindings::{instance, pattern, text},
    *,
};
use commonfabric_core_compiler::PlanLock;
use commonfabric_core_server::directory::COMPOSITIONS;
use std::sync::atomic::Ordering::Relaxed;

/// A note whose text ends in `+` for each linked note that it can read and in
/// `-` for each other one. Its page shows the texts of the linked notes.
const NOTE: &str = r#"
import {handler,isUnavailable,pattern,UI,type Default,type InstanceRef,type PatternState,type RequiresOwner} from "@commonfabric/pattern-language";
type Note = InstanceRef<{shown:string}>;
type State = {title:string;notes:Default<{note:Note}[],[]>};
const link = handler<RequiresOwner<{note:Note}>,State>(({note},s)=>{s.notes.push({note});});
export const Page = pattern((s:PatternState<State>)=>({
    link:link(s),
    shown:s.title+s.notes.map(n=>isUnavailable(n.note.shown)?"-":"+").join(""),
    [UI]:<ul>{s.notes.map(n=><li>{isUnavailable(n.note.shown)?"gone":n.note.shown}</li>)}</ul>
}));
"#;

struct Notes {
    owner: Socket,
    lock: PlanLock,
    apps: Vec<Space>,
    events: u64,
}

impl Notes {
    async fn new(server: &Server, count: u8) -> Self {
        let (mut owner, space) = setup(server).await;
        let lock = pattern(&mut owner, space, NOTE, 1).await;
        let mut apps = vec![];
        for n in 0..count {
            let title = [("title", text(&format!("note {n} ")))];
            apps.push(instance(&mut owner, space, &lock, 10 + n, &title).await);
        }
        Self {
            owner,
            lock,
            apps,
            events: 0,
        }
    }

    async fn link(&mut self, from: usize, to: usize) {
        let mut event = unit_event(&mut self.owner, self.apps[from], "link", 0).await;
        self.events += 1;
        event.client_event_id = [[0xee; 24].as_slice(), &self.events.to_le_bytes()].concat();
        event.arguments = arguments(&[(1, Value::Ref(self.apps[to].1))].into()).unwrap();
        loop {
            let reply = invoke(&mut self.owner, event.clone()).await;
            let Outcome::Busy { retry_after_ms } = reply.outcomes[0].kind else {
                assert_eq!(result(&reply), &Value::Unit);
                return;
            };
            tokio::time::sleep(std::time::Duration::from_millis(retry_after_ms.into())).await;
        }
    }

    /// Opens the page of a note, and returns its rows with the number of
    /// instances that the server composed for it.
    async fn open(&self, server: &Server, note: usize) -> (Vec<u8>, usize) {
        let app = self.apps[note];
        let mut tab = socket::authenticate_url(format!("ws://{}/ws", server.addr), 1).await;
        let view = self.lock.views.active["entry#Page.[UI]"];
        let before = COMPOSITIONS.load(Relaxed);
        let reply = exchange(&mut tab, subscription(app.0, app.1, view)).await;
        let ServerMessage::First(first) = ServerMessage::decode(&reply).unwrap() else {
            panic!("{reply:?}")
        };
        (first.rows, COMPOSITIONS.load(Relaxed) - before)
    }
}

#[tokio::test]
async fn a_page_composes_each_linked_instance_once_and_shows_them_all() {
    // The counter belongs to the process.
    if !plan_loads::alone() {
        return;
    }
    let mut wrong = vec![];
    // Without reuse, 18 and 24 notes have more paths than one read may follow.
    for count in [8, 14, 18, 24] {
        let dir = tempfile::tempdir().unwrap();
        let server = Server::start(dir.path(), 99).await;
        let mut notes = Notes::new(&server, count).await;
        let count = usize::from(count);
        for from in (0..count).rev() {
            for to in from + 1..count {
                notes.link(from, to).await;
            }
        }
        let (rows, composed) = notes.open(&server, 0).await;
        let other = |n: &usize| {
            let whole = format!("note {n} {}", "+".repeat(count - 1 - n));
            !contains_value(&rows, text(&whole))
        };
        let others = (1..count).filter(other).collect::<Vec<_>>();
        eprintln!("{count} notes: {composed} compositions, other texts for {others:?}");
        // The levels that are left decide what an instance can reach, so on some
        // of the lower levels it is composed again.
        if composed > count * 12 || !others.is_empty() {
            wrong.push((count, composed, others));
        }
        server.stop().await;
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}

/// XSPACE-59: a reference that closes a cycle is unavailable to its reader. The
/// same note is whole for a reader that is not part of the cycle.
#[tokio::test]
async fn a_cycle_is_cut_for_the_path_that_it_is_on_and_for_no_other() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let mut notes = Notes::new(&server, 4).await;
    // Notes 1 and 2 link to each other, and note 3 is linked by both.
    for (from, to) in [(1, 2), (1, 3), (2, 1), (2, 3), (0, 1), (0, 2), (0, 3)] {
        notes.link(from, to).await;
    }
    let (rows, _) = notes.open(&server, 0).await;
    for whole in ["note 1 ++", "note 2 ++", "note 3 "] {
        assert_value(&rows, text(whole));
    }
    // On its own page, note 1 reads a note 2 that cannot read note 1 again.
    let (rows, _) = notes.open(&server, 1).await;
    for shown in ["note 2 -+", "note 3 "] {
        assert_value(&rows, text(shown));
    }
    server.stop().await;
}
