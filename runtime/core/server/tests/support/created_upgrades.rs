//! Upgrades of a pattern whose instances another pattern creates. A save of the
//! creating pattern installs both (LIFE-54), and every instance of the created
//! one runs the version that the save brought (LIFE-15).

use super::{instance_bindings::fork_now, wrapped_fields::wrap_fields, *};
use commonfabric_core_abi::{administration::LockEdit, source::SourceResult};
use commonfabric_core_compiler::PlanLock;
use commonfabric_core_server::source::other_compiler;
use std::sync::atomic::{AtomicUsize, Ordering};

/// A page that keeps the notes it makes. A note has a private field and a list.
const BOARD: &str = r#"
import {handler,pattern,type Confidential,type Default,type InstanceRef,type JSX,type PatternState,type Verb,UI} from "@commonfabric/pattern-language";
type Owner = readonly [{type:"https://commonfabric.org/cfc/atom/User"; subject:"OWNER"}];
interface Shown {
    title:string; secret:Confidential<string,Owner>; hide:Verb<void>; add:Verb<void>;
    texts:{text:string}[]; [UI]:JSX.Element;
}
interface Bare {}
type Line = {text:string; rank:Default<number,0>};
type NoteInput = {title:Default<string,"Note">; secret:Confidential<Default<string,"unset">,Owner>; lines:Default<Line[],[]>};
const hide = handler<void,Pick<NoteInput,"secret">>((_,s)=>{ s.secret = "hidden"; });
const add = handler<void,Pick<NoteInput,"lines">>((_,s)=>{ s.lines.push({text:"added line", rank:9}); });
export const Note = pattern<NoteInput,Shown>((s:PatternState<NoteInput>)=>({
    title:s.title, secret:s.secret, hide:hide(s), add:add(s),
    texts:s.lines.map(line=>({text:line.text})),
    [UI]: <article><h1>{s.title}</h1>{s.lines.map(line=><p>{line.text}</p>)}</article>
}));
type Board = {notes:Default<{name:string; piece:InstanceRef<Bare>}[],[]>};
const make = handler<void,Board>((_,s)=>{
    const name = s.notes.length === 0 ? "first" : "second";
    const piece:InstanceRef<Bare> = Note({title:name, lines:[{text:`${name} line`, rank:7}]});
    s.notes.push({name, piece});
});
export const Page = pattern((s:PatternState<Board>)=>({
    make:make(s), [UI]: <main>{s.notes.map(n=><p>{n.name}</p>)}</main>
}));
"#;

/// Three patterns. A note passes its list to each comment that it creates.
const THREAD: &str = r#"
import {handler,pattern,type Default,type InstanceRef,type JSX,type PatternState,type Verb,UI} from "@commonfabric/pattern-language";
interface Bare {}
interface Line {text:string; rank:number}
interface CommentShown {texts:{text:string}[]; [UI]:JSX.Element}
type CommentInput = {lines:Line[]};
export const Comment = pattern<CommentInput,CommentShown>((s:PatternState<CommentInput>)=>({
    texts:s.lines.map(line=>({text:line.text})), [UI]: <p>{s.lines.map(line=><b>{line.text}</b>)}</p>
}));
interface NoteShown {texts:{text:string}[]; say:Verb<void>; reply:Verb<void>; [UI]:JSX.Element}
type NoteInput = {lines:Line[]; comments:Default<{piece:InstanceRef<Bare>}[],[]>};
const say = handler<void,NoteInput>((_,s)=>{ s.lines.push({text:"said line", rank:1}); });
const reply = handler<void,NoteInput>((_,s)=>{
    const piece:InstanceRef<Bare> = Comment({lines:s.lines});
    s.comments.push({piece});
});
export const Note = pattern<NoteInput,NoteShown>((s:PatternState<NoteInput>)=>({
    texts:s.lines.map(line=>({text:line.text})), say:say(s), reply:reply(s), [UI]: <article>{s.lines.map(line=><p>{line.text}</p>)}</article>
}));
type Board = {notes:Default<{piece:InstanceRef<Bare>}[],[]>};
const make = handler<void,Board>((_,s)=>{
    const piece:InstanceRef<Bare> = Note({lines:[{text:"first line", rank:7}]});
    s.notes.push({piece});
});
export const Page = pattern((s:PatternState<Board>)=>({
    make:make(s), [UI]: <main>{s.notes.length}</main>
}));
"#;

/// A page that keeps the signs it makes. A sign takes nothing from the page and
/// has no verb.
const SIGNS: &str = r#"
import {handler,pattern,type Default,type InstanceRef,type JSX,type PatternState,type Verb,UI} from "@commonfabric/pattern-language";
interface Bare {}
interface Shown {text:string; [UI]:JSX.Element}
type SignInput = {title:Default<string,"first title">};
export const Sign = pattern<SignInput,Shown>((s:PatternState<SignInput>)=>({
    text:s.title, [UI]: <p>{s.title}</p>
}));
type Board = {signs:Default<{piece:InstanceRef<Bare>}[],[]>};
const make = handler<void,Board>((_,s)=>{
    const piece:InstanceRef<Bare> = Sign({});
    s.signs.push({piece});
});
export const Page = pattern((s:PatternState<Board>)=>({
    make:make(s), [UI]: <main>{s.signs.length}</main>
}));
"#;

fn board() -> String {
    BOARD.replace("OWNER", &did(&id(1)))
}

/// Replaces parts of the source, each of which has to be there once.
#[track_caller]
fn edit(source: &str, parts: &[(&str, &str)]) -> String {
    parts.iter().fold(source.to_owned(), |source, (from, to)| {
        assert_eq!(source.matches(from).count(), 1, "{from}");
        source.replace(from, to)
    })
}

/// Adds a field with a default to the created pattern, which exports it.
fn with_color(source: &str) -> String {
    edit(
        source,
        &[
            (
                "    title:string; secret",
                "    color:string; title:string; secret",
            ),
            (
                "type NoteInput = {",
                r#"type NoteInput = {color:Default<string,"red">; "#,
            ),
            ("    title:s.title,", "    color:s.color, title:s.title,"),
        ],
    )
}

const SORTED: &[(&str, &str)] = &[(
    "    texts:s.lines.map(",
    "    texts:s.lines.toSorted((a,b)=>b.rank-a.rank).slice(0,5).map(",
)];

const RETYPED: &[(&str, &str)] = &[
    ("rank:Default<number,0>", r#"rank:Default<string,"low">"#),
    ("rank:9", r#"rank:"nine""#),
    ("rank:7", r#"rank:"seven""#),
];

const NEW_INPUT: &[(&str, &str)] = &[
    ("type NoteInput = {", "type NoteInput = {maker:string; "),
    ("Note({title:name,", "Note({maker:name, title:name,"),
];

/// The page itself owns the list, and it creates the comments.
fn page_with_comments() -> String {
    let note = THREAD.find("interface NoteShown").unwrap()..THREAD.find("type Board").unwrap();
    let make = r#"const piece:InstanceRef<Bare> = Note({lines:[{text:"first line", rank:7}]});"#;
    edit(
        &THREAD.replace(&THREAD[note], ""),
        &[
            ("{notes:Default<", "{lines:Line[]; notes:Default<"),
            (
                make,
                r#"s.lines.push({text:"first line", rank:7});
    const piece:InstanceRef<Bare> = Comment({lines:s.lines});"#,
            ),
            ("make:make(s),", "make:make(s), say:say(s),"),
            (
                "const make =",
                r#"const say = handler<void,Board>((_,s)=>{ s.lines.push({text:"said line", rank:1}); });
const make ="#,
            ),
        ],
    )
}

/// Shows the private field to every reader.
const PUBLIC: &[(&str, &str)] = &[
    (
        r#"secret:Confidential<Default<string,"unset">,Owner>"#,
        r#"secret:Default<string,"unset">"#,
    ),
    ("secret:Confidential<string,Owner>", "secret:string"),
];

/// Saves a pattern whose instances exist, under the lock of the last save.
struct Board {
    server: Server,
    owner: Socket,
    target: Space,
    app: Space,
    lock: PlanLock,
    revision: u64,
    /// The modules that the entry imports.
    imports: std::collections::BTreeMap<String, String>,
    dir: tempfile::TempDir,
}

impl Board {
    async fn new(source: &str) -> Self {
        Self::with_imports(source, &[]).await
    }

    async fn with_imports(source: &str, imports: &[(&str, &str)]) -> Self {
        Self::of_lineage([9; 32], source, imports).await
    }

    async fn of_lineage(lineage: [u8; 32], source: &str, imports: &[(&str, &str)]) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let server = Server::start(dir.path(), 99).await;
        let (mut owner, target) = setup(&server).await;
        let reader = SpaceVerb::Grant(person(2), Role::Reader);
        commit(&mut owner, target, 10, reader).await;
        let mut board = Self {
            server,
            owner,
            target,
            app: target,
            lock: PlanLock::new(hex::encode(lineage)).unwrap(),
            revision: 0,
            imports: imports
                .iter()
                .map(|&(path, text)| (path.into(), text.into()))
                .collect(),
            dir,
        };
        accepted(board.save(source).await);
        let (owner, lock) = (&mut board.owner, &board.lock);
        board.app = super::instance_bindings::instance(owner, target, lock, 41, &[]).await;
        board
    }

    async fn save(&mut self, source: &str) -> SaveResult {
        self.save_on(source, None).await
    }

    async fn save_on(&mut self, source: &str, branch: Option<u64>) -> SaveResult {
        self.save_with(source, branch, vec![]).await
    }

    /// Saves a source that has lost names, and tells the compiler that nothing
    /// continues them.
    async fn save_retiring(&mut self, source: &str) -> SaveResult {
        self.save_answering(source, |_| None).await
    }

    /// Saves a source that has lost names, and tells the compiler which new
    /// name continues each of them.
    async fn save_answering(
        &mut self,
        source: &str,
        continues: impl Fn(&str) -> Option<String>,
    ) -> SaveResult {
        let mut edits = Vec::new();
        loop {
            let result = self.save_with(source, None, edits.clone()).await;
            let Some((section, names)) = missing_names(&result) else {
                return result;
            };
            edits.extend(names.into_iter().map(|name| LockEdit {
                section: section.clone(),
                rename_to: continues(&name),
                name,
            }));
        }
    }

    async fn save_with(
        &mut self,
        source: &str,
        branch: Option<u64>,
        edits: Vec<LockEdit>,
    ) -> SaveResult {
        let n = 50 + self.revision as u8;
        let message = SourceMessage::SavePattern {
            request_id: 5,
            space: self.target.0.to_vec(),
            expected_plan_hash: None,
            lock_mode: LockMode::Update,
            bundle: SourceBundle {
                entry: "main.tsx".into(),
                modules: self
                    .imports
                    .clone()
                    .into_iter()
                    .chain([("main.tsx".into(), source.into())])
                    .collect(),
                lock: Some(self.lock.to_json().unwrap().into_bytes()),
            },
        };
        let condition = match self.revision {
            0 => Condition::First,
            revision => Condition::ExpectedRevision(revision),
        };
        let options = Options {
            branch,
            edits,
            ..options(n, condition)
        };
        let (result, options) = save_message(&mut self.owner, message, options).await;
        if let SaveResult::Accepted { lock, .. } = &result {
            self.lock = PlanLock::parse(std::str::from_utf8(lock).unwrap()).unwrap();
            self.revision = options.revision.unwrap();
        }
        result
    }

    async fn instances(&mut self) -> std::collections::BTreeSet<[u8; 32]> {
        ids(&rows(&mut self.owner, self.target, 9, None).await)
            .into_iter()
            .collect()
    }

    /// Makes a note.
    async fn make(&mut self, nonce: u8) -> Space {
        self.create(self.app, "make", nonce).await
    }

    /// Presses a button and returns the instance that it created.
    async fn create(&mut self, parent: Space, button: &str, nonce: u8) -> Space {
        let press = unit_event(&mut self.owner, parent, button, nonce).await;
        self.create_by(press).await
    }

    async fn create_by(&mut self, press: EventMessage) -> Space {
        let before = self.instances().await;
        assert_eq!(result(&invoke(&mut self.owner, press).await), &Value::Unit);
        let after = self.instances().await;
        let mut made = after.difference(&before);
        let id = *made.next().expect("an instance");
        assert_eq!(made.next(), None);
        (self.target.0, id)
    }

    fn view(&self, name: &str) -> u32 {
        self.lock.views.active[&format!("entry#{name}")]
    }

    /// The exported value of a note, or the refusal that the person gets.
    async fn value(&self, person: u8, note: Space, name: &str) -> Result<Vec<u8>, Refusal> {
        let view = self.view(&format!("Note.{name}"));
        self.shown(person, note, view).await
    }

    async fn shown(&self, person: u8, instance: Space, view: u32) -> Result<Vec<u8>, Refusal> {
        let mut reader = self.server.connect(person).await;
        match read(&mut reader, instance, view, vec![], None).await {
            ServerMessage::First(first) => Ok(first.rows),
            ServerMessage::Refusal(refusal) => Err(refusal.reason),
            other => panic!("{other:?}"),
        }
    }

    /// What the owner sees on a branch.
    async fn on_branch(&mut self, branch: u64, note: Space, name: &str) -> Vec<u8> {
        let view = self.view(&format!("Note.{name}"));
        rows(&mut self.owner, note, view, Some(branch)).await
    }

    /// Undoes the event that has this nonce.
    async fn undo(&mut self, target: u8, nonce: u8) {
        let undo = event(
            self.target,
            nonce,
            SpaceVerbId::Undo,
            one([target; 32]),
            None,
        );
        let reply = invoke(&mut self.owner, undo).await;
        assert!(
            matches!(reply.outcomes[0].kind, Outcome::Committed { .. }),
            "{reply:?}"
        );
    }

    #[track_caller]
    fn holds(rows: Result<Vec<u8>, Refusal>, value: &str) {
        let rows = rows.unwrap();
        assert!(
            contains_value(&rows, Value::text(&value.into())),
            "no {value:?} in {}",
            String::from_utf8_lossy(&rows)
        );
    }

    async fn plan(&mut self, instance: Space) -> [u8; 32] {
        let describe = Describe {
            space: instance.0,
            instance: instance.1,
            request_id: 1,
        };
        let reply = exchange(&mut self.owner, describe.encode().unwrap()).await;
        Described::decode(&reply).unwrap().plan_hash.0
    }

    fn file(&self) -> std::path::PathBuf {
        let data = self.dir.path().join("directory/data");
        sharded_path(&data, self.target.0).join("space.sqlite")
    }

    /// Copies the space as it is now.
    fn copy(&self) -> (tempfile::TempDir, std::path::PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("space.sqlite");
        rusqlite::Connection::open(self.file())
            .unwrap()
            .execute("VACUUM INTO ?", [path.to_str().unwrap()])
            .unwrap();
        (dir, path)
    }

    /// Replays into a copy what the space has done since the copy was made, and
    /// serves the copy.
    async fn replay(self, copy: &Path) -> Self {
        use commonfabric_core_store::{binding::Store, sequencer::Sequencer};

        let (_dir, log) = self.copy();
        let log = Store::open(&log).unwrap();
        let mut replayed = Store::open(copy).unwrap();
        let batch = |store: &Store| store.read(|s| Ok(s.image_positions()?.batch)).unwrap();
        let (from, to) = (batch(&replayed), batch(&log));
        assert!(from < to);
        log.read(|log| {
            let mut sequencer = Sequencer::open(&mut replayed, Default::default())?;
            for batch in from + 1..=to {
                sequencer.replay_batch(
                    log,
                    0,
                    batch,
                    &mut |_, _, _| panic!("a handler ran"),
                    Default::default(),
                )?;
            }
            Ok(())
        })
        .unwrap();
        replayed.park().unwrap();
        self.serve(copy).await
    }

    /// Serves another file in place of the space's own.
    async fn serve(self, copy: &Path) -> Self {
        let file = self.file();
        self.server.stop().await;
        for suffix in ["-wal", "-shm"] {
            let mut name = file.clone().into_os_string();
            name.push(suffix);
            let _ = fs::remove_file(name);
        }
        fs::copy(copy, &file).unwrap();
        let server = Server::start(self.dir.path(), 99).await;
        let owner = server.connect(1).await;
        Self {
            server,
            owner,
            ..self
        }
    }

    /// Makes a note, and gives the space the record that a server writes when
    /// it saves a version without moving the note. The log of a space that has
    /// no note holds that record.
    async fn left_behind(source: &str, edited: &str) -> (Self, Space) {
        let mut board = Self::new(source).await;
        let (_dir, empty) = board.copy();
        let first = board.make(60).await;
        let board = board.miss(&empty, 1, edited).await;
        let made = ["Note", "Comment"].map(|name| format!("entry#{name}.texts"));
        let texts = made
            .iter()
            .find_map(|name| board.lock.views.active.get(name));
        Board::holds(board.shown(1, first, *texts.unwrap()).await, "first line");
        (board, first)
    }

    /// The space with the record that a server writes when it saves a version
    /// and moves no created instance. `empty` is a copy from before the presses
    /// that created them. Other calls stand for these presses in its log.
    async fn miss(self, empty: &Path, presses: u8, edited: &str) -> Self {
        let (_dir, made) = self.copy();
        let mut board = self.serve(empty).await;
        for n in 0..presses {
            let reader = SpaceVerb::Grant(person(3 + n), Role::Reader);
            commit(&mut board.owner, board.target, 80 + n, reader).await;
        }
        let (plan, _) = noticed(board.save(edited).await);
        let mut board = board.replay(&made).await;
        assert_eq!(board.plan(board.app).await, plan);
        board
    }

    /// Presses the button that makes a note, which the space refuses.
    async fn cannot_make(&mut self, nonce: u8) {
        self.cannot_create(self.app, "make", nonce).await;
    }

    /// Calls a verb that creates an instance, which the space refuses.
    async fn cannot_create(&mut self, of: Space, verb: &str, nonce: u8) {
        let press = unit_event(&mut self.owner, of, verb, nonce).await;
        let reply = invoke(&mut self.owner, press.clone()).await;
        let class = ReasonClass::Unsupported(Unsupported::Tables);
        assert!(
            matches!(&reply.outcomes[0].kind, Outcome::Refused { reason }
                if reason.class() == class),
            "{reply:?}"
        );
        let repeated = invoke(&mut self.owner, press).await;
        assert!(
            matches!(&repeated.outcomes[0].kind, Outcome::Refused { reason }
                if reason.class() == class),
            "{repeated:?}"
        );
    }

    async fn restart(self) -> Self {
        self.server.stop().await;
        let server = Server::start(self.dir.path(), 99).await;
        let owner = server.connect(1).await;
        Self {
            server,
            owner,
            ..self
        }
    }
}

/// The section of the lock and the names in it that a source has lost, if the
/// compiler asks what continues them.
pub(super) fn missing_names(result: &SaveResult) -> Option<(String, Vec<String>)> {
    let SaveResult::Rejected { diagnostics } = result else {
        return None;
    };
    let asked = &diagnostics[0].message;
    let (_, rest) = asked.split_once("confirm renames or retirements in ")?;
    let (section, rest) = rest.split_once(" (missing ").unwrap();
    let (missing, _) = rest.split_once(", added ").unwrap();
    let names: Vec<String> = serde_json::from_str(missing).unwrap();
    assert!(!names.is_empty(), "{asked}");
    Some((section.into(), names))
}

/// The one notice about instances. The compiler gives notices of its own.
#[track_caller]
fn of_instances(notices: &[String]) -> &str {
    let mut found = notices.iter().filter(|text| text.contains("instance"));
    let (Some(told), None) = (found.next(), found.next()) else {
        panic!("{notices:?}")
    };
    told
}

/// The plan that a save installed. It held no created pattern back.
#[track_caller]
fn accepted(result: SaveResult) -> [u8; 32] {
    let (plan, notices) = noticed(result);
    assert!(
        notices.iter().all(|text| !text.contains("instance")),
        "{notices:?}"
    );
    plan
}

/// The plan that a save installed, and what it told the author.
#[track_caller]
fn noticed(result: SaveResult) -> ([u8; 32], Vec<String>) {
    let SaveResult::Accepted {
        plan_hash,
        diagnostics,
        ..
    } = result
    else {
        panic!("{result:?}")
    };
    (
        plan_hash,
        diagnostics.into_iter().map(|d| d.message).collect(),
    )
}

/// Creates a note, saves the edited source, and creates another one. Both have
/// the values that the new version adds, before and after a restart.
async fn check_upgrade(edited: &str, added: &[(&str, &str)]) {
    let mut board = Board::new(&board()).await;
    let first = board.make(60).await;
    let press = unit_event(&mut board.owner, first, "add", 62).await;
    let make = unit_event(&mut board.owner, board.app, "make", 61).await;
    accepted(board.save(edited).await);
    Board::holds(board.value(1, first, "texts").await, "first line");
    let second = board.create_by(make).await;
    // The page of the first note still has the version before the save.
    assert_eq!(result(&invoke(&mut board.owner, press).await), &Value::Unit);
    for restarted in [false, true] {
        if restarted {
            board = board.restart().await;
        }
        for (note, title, line) in [
            (first, "first", "first line"),
            (first, "first", "added line"),
            (second, "second", "second line"),
        ] {
            Board::holds(board.value(1, note, "title").await, title);
            Board::holds(board.value(1, note, "texts").await, line);
            for (name, value) in added {
                Board::holds(board.value(1, note, name).await, value);
            }
        }
        assert_eq!(board.plan(first).await, board.plan(second).await);
    }
    board.server.stop().await;
}

#[tokio::test]
async fn created_instances_get_a_field_that_a_save_adds() {
    check_upgrade(&with_color(&board()), &[("color", "red")]).await;
}

#[tokio::test]
async fn created_instances_get_a_column_that_a_save_adds_to_their_list() {
    let toned = [
        (
            "    texts:{text:string}[];",
            "    texts:{text:string; tone:string}[];",
        ),
        (
            "type Line = {",
            r#"type Line = {tone:Default<string,"calm">; "#,
        ),
        ("({text:line.text})", "({text:line.text, tone:line.tone})"),
    ];
    check_upgrade(&edit(&board(), &toned), &[("texts", "calm")]).await;
}

#[tokio::test]
async fn created_instances_get_an_index_that_a_save_adds() {
    check_upgrade(&edit(&board(), SORTED), &[]).await;
}

/// The new version of the notes has no list, and one stored field less or more.
/// Notes from before the save move to it, and the page can make others.
#[tokio::test]
async fn created_instances_lose_a_field_and_a_list_that_a_save_removes() {
    let add = BOARD.lines().find(|line| line.starts_with("const add"));
    let listless = edit(
        &board(),
        &[
            (" add:Verb<void>;\n    texts:{text:string}[];", ""),
            ("type Line = {text:string; rank:Default<number,0>};\n", ""),
            ("; lines:Default<Line[],[]>", ""),
            (add.unwrap(), ""),
            (
                " add:add(s),\n    texts:s.lines.map(line=>({text:line.text})),",
                "",
            ),
            ("{s.lines.map(line=><p>{line.text}</p>)}", ""),
            (", lines:[{text:`${name} line`, rank:7}]", ""),
        ],
    );
    for (source, edited) in [
        (with_color(&board()), listless.clone()),
        (board(), with_color(&listless)),
    ] {
        let mut board = Board::new(&source).await;
        let first = board.make(60).await;
        accepted(board.save_retiring(&edited).await);
        let mut notes = vec![(first, "first")];
        for (nonce, restarted) in [(61, false), (71, true)] {
            if restarted {
                board = board.restart().await;
            }
            notes.push((board.make(nonce).await, "second"));
            invoke_unit(&mut board.owner, first, "hide", nonce + 1).await;
            Board::holds(board.value(1, first, "secret").await, "hidden");
            let plan = board.plan(notes[1].0).await;
            for &(note, title) in &notes {
                assert_eq!(board.plan(note).await, plan);
                Board::holds(board.value(1, note, "title").await, title);
            }
        }
        board.server.stop().await;
    }
}

/// The lock and the stored source name a module of the created pattern.
#[tokio::test]
async fn created_instances_of_an_imported_pattern_get_a_field_that_a_save_adds() {
    let source = board();
    let page = source.find("type Board =").unwrap();
    let (header, _) = source.split_once("type Owner").unwrap();
    let note = &source[..page];
    let main = format!(
        "{header}import {{Note}} from \"./notes/note.tsx\";\ninterface Bare {{}}\n{}",
        &source[page..]
    );
    let mut board = Board::with_imports(&main, &[("notes/note.tsx", note)]).await;
    let first = board.make(60).await;
    board.imports = [("notes/note.tsx".into(), with_color(note))].into();
    accepted(board.save(&main).await);
    let second = board.make(61).await;
    for note in [first, second] {
        let color = board.lock.views.active["notes/note.tsx#Note.color"];
        Board::holds(board.shown(1, note, color).await, "red");
    }
    assert_eq!(board.plan(first).await, board.plan(second).await);
    board.server.stop().await;
}

/// A save copies more rows than one commit can hold before it installs.
#[tokio::test]
async fn a_long_list_of_a_created_instance_gets_an_index_that_a_save_adds() {
    let long = edit(
        &board(),
        &[(
            r#"s.lines.push({text:"added line", rank:9});"#,
            r#"for (const a of [1,2,3,4,5,6,7,8]) for (const b of [1,2,3,4,5,6,7,8,9]) s.lines.push({text:"added line", rank:9});"#,
        )],
    );
    let mut board = Board::new(&long).await;
    let first = board.make(60).await;
    invoke_unit(&mut board.owner, first, "add", 61).await;
    let (_dir, copy) = board.copy();
    accepted(board.save(&edit(&long, SORTED)).await);
    for replayed in [false, true] {
        if replayed {
            board = board.replay(&copy).await;
        }
        Board::holds(board.value(1, first, "texts").await, "added line");
    }
    let second = board.make(62).await;
    for restarted in [false, true] {
        if restarted {
            board = board.restart().await;
        }
        Board::holds(board.value(1, first, "texts").await, "added line");
        Board::holds(board.value(1, second, "texts").await, "second line");
        assert_eq!(board.plan(first).await, board.plan(second).await);
    }
    board.server.stop().await;
}

/// No input or verb connects the versions of a sign. Its views and its table
/// do.
#[tokio::test]
async fn created_instances_without_inputs_and_verbs_move() {
    let bare = SIGNS
        .replace(
            "type SignInput = {title:Default<string,\"first title\">};\n",
            "",
        )
        .replace(
            "SignInput,Shown>((s:PatternState<SignInput>)",
            "{},Shown>(()",
        )
        .replace(
            "text:s.title, [UI]: <p>{s.title}</p>",
            "text:\"first title\", [UI]: <p>Sign</p>",
        );
    for (source, edited) in [
        (SIGNS.to_owned(), SIGNS.replace("title", "heading")),
        (bare.clone(), bare.clone()),
    ] {
        let edited = edited
            .replace("first heading", "next")
            .replace("first title", "next");
        assert_ne!(source, edited);
        let mut board = Board::new(&source).await;
        let first = board.make(60).await;
        let text = board.view("Sign.text");
        Board::holds(board.shown(1, first, text).await, "first title");
        accepted(board.save_retiring(&edited).await);
        assert_eq!(board.view("Sign.text"), text);
        let second = board.make(61).await;
        assert_eq!(board.plan(first).await, board.plan(second).await);
        for sign in [first, second] {
            Board::holds(board.shown(1, sign, text).await, "next");
        }
        board.server.stop().await;
    }
}

/// A note creates comments and passes its list to them, so a save that adds a
/// column to the list moves both patterns.
#[tokio::test]
async fn created_instances_that_share_a_list_move_together() {
    let mut board = Board::new(THREAD).await;
    let note = board.make(60).await;
    let comment = board.create(note, "reply", 61).await;
    invoke_unit(&mut board.owner, note, "say", 62).await;
    let toned = THREAD
        .replace(
            "rank:number}",
            r#"rank:number; tone:Default<string,"calm">}"#,
        )
        .replace(
            "texts:{text:string}[]",
            "texts:{text:string; tone:string}[]",
        )
        .replace("({text:line.text})", "({text:line.text, tone:line.tone})");
    accepted(board.save(&toned).await);
    let later = board.create(note, "reply", 63).await;
    invoke_unit(&mut board.owner, note, "say", 64).await;
    for restarted in [false, true] {
        if restarted {
            board = board.restart().await;
        }
        for (pattern, instance) in [("Note", note), ("Comment", comment), ("Comment", later)] {
            let view = board.view(&format!("{pattern}.texts"));
            for value in ["first line", "said line", "calm"] {
                Board::holds(board.shown(1, instance, view).await, value);
            }
        }
        assert_eq!(board.plan(comment).await, board.plan(later).await);
    }
    board.server.stop().await;
}

/// The lines that both patterns of `THREAD` show, and those with one text.
const ALL: &str = "texts:s.lines.map(line=>({text:line.text}))";
const SOME: &str =
    "texts:s.lines.filter(line=>line.text===\"first line\").map(line=>({text:line.text}))";

/// `THREAD` with the filter only in the pattern whose next export is `next`.
fn filtered_before(next: &str) -> String {
    let part = |view: &str| format!("{view}, {next}");
    edit(THREAD, &[(&part(ALL), &part(SOME))])
}

/// A filter needs an index on the list. Another pattern that uses the list does
/// not have to need the same one.
#[tokio::test]
async fn patterns_that_share_a_list_can_filter_it_in_different_ways() {
    for next in ["say", "[UI]: <p>"] {
        let mut board = Board::new(THREAD).await;
        let note = board.make(60).await;
        let first = board.create(note, "reply", 61).await;
        accepted(board.save(&filtered_before(next)).await);
        invoke_unit(&mut board.owner, note, "say", 62).await;
        let later = board.create(note, "reply", 63).await;
        for restarted in [false, true] {
            if restarted {
                board = board.restart().await;
            }
            for (pattern, instance) in [("Note", note), ("Comment", first), ("Comment", later)] {
                let view = board.view(&format!("{pattern}.texts"));
                Board::holds(board.shown(1, instance, view).await, "first line");
            }
        }
        board.server.stop().await;
    }
}

/// The comment missed a version that it cannot take, and it uses a list of the
/// page. The list still gets fields and indexes, and the comment shows it.
#[tokio::test]
async fn a_list_that_an_earlier_instance_got_can_change() {
    let source = page_with_comments();
    let marked = |ty: &str| {
        let input = format!("type CommentInput = {{lines:Line[]; mark:Default<{ty}>}};");
        edit(&source, &[("type CommentInput = {lines:Line[]};", &input)])
    };
    let numbered = marked("number,1");
    let toned = numbered.replace(
        "rank:number}",
        r#"rank:number; tone:Default<string,"calm">}"#,
    );
    let filtered = edit(
        &numbered,
        &[(
            "make:make(s),",
            r#"make:make(s), firsts:s.lines.filter(line=>line.text==="first line"),"#,
        )],
    );
    for changed in [&toned, &filtered] {
        assert_ne!(changed, &numbered);
        let (mut board, first) = Board::left_behind(&marked(r#"string,"plain""#), &numbered).await;
        let texts = board.view("Comment.texts");
        let (_, notices) = noticed(board.save(changed).await);
        let told = of_instances(&notices);
        for part in ["`Comment`", "the type of `mark` changed"] {
            assert!(told.contains(part), "{told}");
        }
        assert!(!told.contains("No other instance"), "{told}");
        invoke_unit(&mut board.owner, board.app, "say", 90).await;
        let second = board.make(91).await;
        for restarted in [false, true] {
            if restarted {
                board = board.restart().await;
            }
            for comment in [first, second] {
                for line in ["first line", "said line"] {
                    Board::holds(board.shown(1, comment, texts).await, line);
                }
            }
        }
        assert_ne!(board.plan(first).await, board.plan(second).await);
        board.server.stop().await;
    }
}

/// Comments whose pattern left the source keep their version, and they use a
/// list that they got. A save can add a field or an index to it. It cannot take
/// away a field that they need. The message then names the list, because another
/// name for the comments does not help.
#[tokio::test]
async fn a_save_can_add_to_a_list_that_kept_instances_use() {
    let list = "texts:s.lines.map(line=>({text:line.text})), say";
    for (source, of_a_note) in [(THREAD, true), (&page_with_comments(), false)] {
        let mut board = Board::new(source).await;
        let (parent, create) = if of_a_note {
            (board.make(60).await, "reply")
        } else {
            (board.app, "make")
        };
        let comment = board.create(parent, create, 61).await;
        let texts = board.view("Comment.texts");
        let renamed = source
            .replace("Comment = pattern", "Remark = pattern")
            .replace("= Comment({", "= Remark({");
        accepted(board.save_retiring(&renamed).await);

        let unranked = renamed
            .replace("; rank:number}", "}")
            .replace(", rank:7", "")
            .replace(", rank:1", "");
        assert!(!unranked.contains("rank"));
        let result = board.save(&unranked).await;
        let SaveResult::Rejected { diagnostics } = &result else {
            panic!("{result:?}")
        };
        let told = &diagnostics[0].message;
        for part in ["`Comment`", "the list `lines`", "Undo the change"] {
            assert!(told.contains(part), "{told}");
        }
        assert!(!told.contains("another name"), "{told}");

        let toned = renamed.replace(
            "rank:number}",
            r#"rank:number; tone:Default<string,"calm">}"#,
        );
        // Such a filter needs an index in the pattern that owns the list.
        let filter = "texts:s.lines.filter(line=>line.text===\"first line\")\
                      .map(line=>({text:line.text})), say";
        let filtered = toned.replace(list, filter);
        for (n, changed) in [(62, &toned), (64, &filtered)] {
            accepted(board.save(changed).await);
            invoke_unit(&mut board.owner, parent, "say", n).await;
            let remark = board.create(parent, create, n + 1).await;
            for restarted in [false, true] {
                if restarted {
                    board = board.restart().await;
                }
                for (instance, view) in [(comment, texts), (remark, board.view("Remark.texts"))] {
                    for line in ["first line", "said line"] {
                        Board::holds(board.shown(1, instance, view).await, line);
                    }
                }
            }
        }
        board.server.stop().await;
    }
}

/// A page that keeps the cards it makes. A card has a verb that is bound to a row of
/// the page.
const SIGNED: &str = r#"
import {handler,pattern,type Default,type InstanceRef,type JSX,type PatternRef,type PatternState,type Verb,UI} from "@commonfabric/pattern-language";
interface Shown {[UI]:JSX.Element}
type CardInput = {sign:Verb<void>};
type Kind = PatternRef<CardInput,Shown>;
const press = handler<void,CardInput>((_,s)=>{ s.sign(); });
export const Card = pattern<CardInput,Shown>((s:PatternState<CardInput>)=>({
    [UI]: <button onClick={press(s)}>Sign</button>
}));
interface Entry {text:string; mark?:number}
type Board = {kinds:Default<{kind:Kind}[],[]>; entries:Default<Entry[],[]>; cards:Default<{piece:InstanceRef<Shown>}[],[]>};
const sign = handler<void,{entry:Entry}>((_,{entry})=>{ entry.text = `${entry.text} signed`; });
const offer = handler<void,Board>((_,s)=>{ s.kinds.push({kind:Card.bind({})}); });
const make = handler<void,Board>((_,s)=>{
    const choice = s.kinds.at(0);
    if (choice===undefined) throw new Error("No kind.");
    s.entries.push({text:"entry", mark:7});
    const entry = s.entries.at(-1);
    if (entry===undefined) throw new Error("No entry.");
    const piece:InstanceRef<Shown> = choice.kind({sign:sign({entry})});
    s.cards.push({piece});
});
export const Page = pattern((s:PatternState<Board>)=>({
    offer:offer(s), make:make(s), texts:s.entries.map(entry=>({text:entry.text})), [UI]: <main>{s.cards.length}</main>
}));
"#;

/// An earlier compiler kept `undefined` in the type of some optional fields (LANG-96).
/// A save can change that where the rows are used by instances that move along, by
/// instances that keep their version, and by a verb that is bound to a row.
#[tokio::test]
async fn a_save_changes_the_form_of_an_optional_field_in_a_list_that_instances_use() {
    let listed = page_with_comments()
        .replace("rank:number}", "rank:number; mark?:number}")
        .replace("rank:7}", "rank:7, mark:7}")
        .replace("rank:1}", "rank:1, mark:1}");
    let version = commonfabric_core_compiler::VERSION.to_string();
    let cases = [(&*listed, false), (&listed, true), (SIGNED, false)];
    // The earlier compiler also marked a field that is declared with `?` as optional.
    let cases =
        [false, true].map(|declared| cases.map(|(source, renames)| (source, renames, declared)));
    for (n, (source, renames, declared)) in (71..).zip(cases.as_flattened()) {
        let lineage = [n; 32];
        let wrapped = Arc::new(AtomicUsize::new(0));
        let (count, declared) = (wrapped.clone(), *declared);
        other_compiler::select_with_links(&hex::encode(lineage), &version, move |plan| {
            count.fetch_add(wrap_fields(plan, declared, |_| true), Ordering::Relaxed);
        });
        let signs = *source == SIGNED;
        let (texts, lines) = if signs {
            ("Page.texts", ["entry"; 2])
        } else {
            ("Comment.texts", ["first line", "later line"])
        };
        let mut board = Board::of_lineage(lineage, source, &[]).await;
        assert!(wrapped.load(Ordering::Relaxed) > 0);
        let (app, view) = (board.app, board.view(texts));
        if signs {
            invoke_unit(&mut board.owner, app, "offer", 59).await;
        }
        let made = board.make(60).await;
        let mut source = source.to_string();
        if *renames {
            source = source
                .replace("Comment = pattern", "Remark = pattern")
                .replace("= Comment({", "= Remark({");
            accepted(board.save_retiring(&source).await);
        }
        let before = board.plan(app).await;
        other_compiler::clear(&hex::encode(lineage));
        let source = source
            .replace("said line", "later line")
            .replace("<main>", "<main>now ");
        accepted(board.save(&source).await);
        assert_ne!(board.plan(app).await, before);
        let shown = if signs { app } else { made };
        Board::holds(board.shown(1, shown, view).await, lines[0]);
        for n in 62..64 {
            if signs {
                board.make(n).await;
            } else {
                invoke_unit(&mut board.owner, app, "say", n).await;
            }
            board = board.restart().await;
        }
        Board::holds(board.shown(1, shown, view).await, lines[1]);
        // The next save compares two plans of the newer form.
        let next = source.replace("<main>", "<main>next ");
        accepted(board.save(&next).await);
        Board::holds(board.shown(1, shown, view).await, lines[1]);
        board.server.stop().await;
    }
}

/// A note whose pattern left the source still creates comments, of the version
/// that it knows. The source keeps the lines of all comments under the name of
/// the note, so it has another list for them now. The comments stay with the
/// version that shows their lines.
#[tokio::test]
async fn an_earlier_instance_creates_instances_after_a_save() {
    let source = THREAD.replace(
        "Comment({lines:s.lines})",
        r#"Comment({lines:[{text:"first line", rank:7}]})"#,
    );
    let mut board = Board::new(&source).await;
    let note = board.make(60).await;
    let first = board.create(note, "reply", 62).await;
    let earlier = board.plan(first).await;
    let texts = board.view("Comment.texts");
    let renamed = source
        .replace("export const Note = pattern", "export const Memo = pattern")
        .replace("= Note({", "= Memo({");
    let stays = |notices: Vec<String>| {
        let told = of_instances(&notices);
        for part in [
            "`Comment`",
            "the list `lines` is a new one",
            "keep their rows",
        ] {
            assert!(told.contains(part), "{told}");
        }
    };
    stays(noticed(board.save_retiring(&renamed).await).1);
    let toned = renamed
        .replace(
            "rank:number}",
            r#"rank:number; tone:Default<string,"calm">}"#,
        )
        .replacen(ALL, SOME, 1);
    stays(noticed(board.save(&toned).await).1);
    let second = board.create(note, "reply", 61).await;
    let titled = edit(&toned, &[("<main>", "<main>Notes")]);
    stays(noticed(board.save(&titled).await).1);
    for restarted in [false, true] {
        if restarted {
            board = board.restart().await;
        }
        for comment in [first, second] {
            assert_eq!(board.plan(comment).await, earlier);
            Board::holds(board.shown(1, comment, texts).await, "first line");
        }
    }
    board.server.stop().await;
}

/// The rows of a list belong to an `interface`. With another one, the comment
/// has a new list, and the lines that it holds would no longer appear.
/// The first list changes tables too, but only the second has rows.
#[tokio::test]
async fn a_list_of_a_created_pattern_keeps_its_row_interface() {
    let source = THREAD
        .replace(
            "Comment({lines:s.lines})",
            r#"Comment({empty:[],lines:[{text:"first line", rank:7}]})"#,
        )
        .replace(
            "type CommentInput = {lines:Line[]};",
            "interface Empty {text:string}\ntype CommentInput = {empty:Empty[];lines:Line[]};",
        )
        .replace(
            "type NoteInput = {lines:",
            "type NoteInput = {empty:Empty[];lines:",
        )
        .replace("Note({lines:", "Note({empty:[],lines:");
    let other = edit(
        &source,
        &[(
            "type CommentInput = {empty:Empty[];lines:Line[]};",
            "interface Blank {text:string}\ninterface Row {text:string; rank:number}\ntype CommentInput = {empty:Blank[];lines:Row[]};",
        )],
    );
    let mut board = Board::new(&source).await;
    let note = board.make(60).await;
    let comment = board.create(note, "reply", 61).await;
    // A default gives the comment its own table of lines.
    let defaulted = other.replace("lines:Row[]", "lines:Default<Row[],[]>");
    let texts = board.view("Comment.texts");
    for changed in [&other, &defaulted] {
        let result = board.save(changed).await;
        let SaveResult::Rejected { diagnostics } = &result else {
            panic!("{result:?}")
        };
        let told = &diagnostics[0].message;
        for part in [
            "`Comment`",
            "the change of `lines` needs a migration",
            "Undo that change, or give the pattern another name",
        ] {
            assert!(told.contains(part), "{told}");
        }
        Board::holds(board.shown(1, comment, texts).await, "first line");
    }

    let renamed = other
        .replace("Comment = pattern", "Remark = pattern")
        .replace("= Comment({", "= Remark({");
    accepted(board.save_retiring(&renamed).await);
    let remark = board.create(note, "reply", 62).await;
    let remarks = board.view("Remark.texts");
    for (instance, view) in [(comment, texts), (remark, remarks)] {
        Board::holds(board.shown(1, instance, view).await, "first line");
    }
    board.server.stop().await;
}

/// The author says that the new name continues the old pattern.
#[tokio::test]
async fn created_instances_move_to_the_name_that_continues_their_pattern() {
    let mut board = Board::new(&board()).await;
    let first = board.make(60).await;
    let lines = board.lock.relations.active["entry#Note.lines"];
    let renamed = with_color(&self::board())
        .replace("Note = pattern", "Memo = pattern")
        .replace("= Note({", "= Memo({");
    let continues = |name: &str| {
        let renamed = name.replace("#Note", "#Memo");
        (renamed != name).then_some(renamed)
    };
    accepted(board.save_answering(&renamed, continues).await);
    assert_eq!(board.lock.relations.active["entry#Memo.lines"], lines);
    let second = board.make(61).await;
    assert_eq!(board.plan(first).await, board.plan(second).await);
    for (note, line) in [(first, "first line"), (second, "second line")] {
        for (view, value) in [("Memo.texts", line), ("Memo.color", "red")] {
            Board::holds(board.shown(1, note, board.view(view)).await, value);
        }
    }
    board.server.stop().await;
}

/// The page shows the notes of a pattern that its source no longer names.
#[tokio::test]
async fn a_page_reads_instances_whose_pattern_has_a_new_name() {
    let source = edit(
        &board(),
        &[
            ("interface Bare {}", "interface Bare {title:string}"),
            (
                "    make:make(s), [UI]",
                "    make:make(s), titles:s.notes.map(n=>({title:n.piece.title})), [UI]",
            ),
        ],
    );
    let mut board = Board::new(&source).await;
    let first = board.make(60).await;
    let title = board.view("Note.title");
    let renamed = source
        .replace("Note = pattern", "Memo = pattern")
        .replace("= Note({", "= Memo({");
    accepted(board.save_retiring(&renamed).await);
    board.make(61).await;
    for restarted in [false, true] {
        if restarted {
            board = board.restart().await;
        }
        let titles = board.shown(1, board.app, board.view("Page.titles")).await;
        for text in ["first", "second"] {
            Board::holds(titles.clone(), text);
        }
        Board::holds(board.shown(1, first, title).await, "first");
    }
    board.server.stop().await;
}

/// The lock gives a pattern new numbers when it returns, so it is another
/// pattern, and the instances of the lost one keep their version and rows.
#[tokio::test]
async fn instances_of_a_pattern_that_left_the_source_keep_their_version() {
    let source = board();
    let part = |from: &str, to: &str| source.find(from).unwrap()..source.find(to).unwrap();
    let mut without = source.clone();
    without.replace_range(part("    const piece:", "    s.notes.push"), "");
    let without = edit(&without, &[("    s.notes.push({name, piece});\n", "")]);
    let note = without.find("type Line").unwrap()..without.find("type Board").unwrap();
    let without = without.replace(&without[note], "");
    let shown = without.find("type Owner").unwrap()..without.find("interface Bare").unwrap();
    let without = without.replace(&without[shown], "");

    let mut board = Board::new(&source).await;
    let first = board.make(60).await;
    let (texts, title) = (board.view("Note.texts"), board.view("Note.title"));
    let original = board.plan(first).await;
    let changed = source.replace("<article>", "<article>Edited");
    accepted(board.save(&changed).await);
    let plan = board.plan(first).await;
    assert_ne!(original, plan);
    let revision = board.revision;
    accepted(board.save(&without).await);
    invoke_unit(&mut board.owner, first, "add", 61).await;
    accepted(board.save(&with_color(&source)).await);
    let second = board.make(62).await;
    invoke_unit(&mut board.owner, second, "add", 63).await;
    for restarted in [false, true] {
        if restarted {
            board = board.restart().await;
        }
        for line in ["first line", "added line"] {
            Board::holds(board.shown(1, first, texts).await, line);
        }
        Board::holds(board.shown(1, first, title).await, "first");
        Board::holds(board.value(1, second, "texts").await, "second line");
        Board::holds(board.value(1, second, "color").await, "red");
        assert_eq!(board.plan(first).await, plan);
        assert_ne!(board.plan(second).await, plan);

        // The note still names the source that supplied its last version.
        let request = SourceMessage::FetchSource {
            request_id: 9,
            space: board.target.0.to_vec(),
            plan_hash: plan,
        };
        let reply = exchange(&mut board.owner, request.encode().unwrap()).await;
        let (reply, options) = SourceMessage::decode_with(&reply).unwrap();
        let SourceMessage::SourceReply {
            result:
                SourceResult::Found { bundle, .. } | SourceResult::FoundWithHistory { bundle, .. },
            ..
        } = reply
        else {
            panic!("missing source for the retained note: {reply:?}")
        };
        assert_eq!(options.revision, Some(revision));
        assert_eq!(bundle.modules["main.tsx"], changed);
    }
    board.server.stop().await;
}

/// Two installed patterns that create the same one keep its instances and
/// tables apart, and a save of one of them leaves those of the other alone.
#[tokio::test]
async fn a_save_moves_only_the_instances_that_its_own_pattern_created() {
    let mut board = Board::new(&board()).await;
    let first = board.make(60).await;
    let (owner, source) = (&mut board.owner, self::board());
    let lock = super::instance_bindings::pattern(owner, board.target, &source, 44).await;
    let page = super::instance_bindings::instance(&mut board.owner, board.target, &lock, 45, &[]);
    let page = page.await;
    let other = board.create(page, "make", 61).await;
    let plan = board.plan(other).await;
    accepted(board.save(&with_color(&self::board())).await);
    let later = board.create(page, "make", 62).await;
    invoke_unit(&mut board.owner, other, "add", 63).await;
    for restarted in [false, true] {
        if restarted {
            board = board.restart().await;
        }
        Board::holds(board.value(1, first, "color").await, "red");
        let texts = lock.views.active["entry#Note.texts"];
        for line in ["first line", "added line"] {
            Board::holds(board.shown(1, other, texts).await, line);
        }
        Board::holds(board.shown(1, later, texts).await, "second line");
        assert_eq!(board.plan(other).await, plan);
        assert_eq!(board.plan(later).await, plan);
    }
    board.server.stop().await;
}

/// The merge of a branch saves on the main line, so it moves the instances.
#[tokio::test]
async fn the_merge_of_a_branch_moves_created_instances() {
    for (edited, reason) in [
        (with_color(&board()), None),
        (edit(&board(), RETYPED), Some(ReasonClass::Invalid)),
    ] {
        let mut board = Board::new(&board()).await;
        let first = board.make(60).await;
        let ServerMessage::First(head) =
            read(&mut board.owner, board.target, 9, vec![], None).await
        else {
            panic!("no head")
        };
        let base = one(head.positions.space.to_le_bytes());
        let fork = event(board.target, 61, SpaceVerbId::Branch, base, None);
        let Value::Bytes(bytes) = result(&invoke(&mut board.owner, fork).await).clone() else {
            panic!("no branch")
        };
        let branch = u64::from_le_bytes(bytes.as_slice().try_into().unwrap());
        let main = board.lock.clone();
        accepted(board.save_on(&edited, Some(branch)).await);
        let merge = event(board.target, 62, SpaceVerbId::Merge, one(bytes), None);
        assert_merge(result(&invoke(&mut board.owner, merge).await), &[reason]);
        if reason.is_some() {
            board.lock = main;
        }
        let second = board.make(63).await;
        for note in [first, second] {
            if reason.is_none() {
                Board::holds(board.value(1, note, "color").await, "red");
            }
        }
        Board::holds(board.value(1, first, "texts").await, "first line");
        assert_eq!(board.plan(first).await, board.plan(second).await);
        board.server.stop().await;
    }
}

#[tokio::test]
async fn a_branch_compares_a_shared_list_with_the_card_at_its_base() {
    let source = page_with_comments();
    let mut board = Board::new(&source).await;
    board.make(60).await;
    let branch = fork_now(&mut board.owner, board.target, 61).await;
    let lock = board.lock.clone();
    let revision = board.revision;
    let toned = source.replace(
        "rank:number}",
        r#"rank:number; tone:Default<string,"calm">}"#,
    );
    assert_ne!(toned, source);
    accepted(board.save(&toned).await);
    board.lock = lock;
    board.revision = revision;
    accepted(board.save_on(&source, Some(branch)).await);
    board.server.stop().await;
}

/// A branch has the space as it was when it was made. Its notes run the version
/// from then, also after two saves on the main line.
#[tokio::test]
async fn a_branch_shows_a_created_instance_with_the_version_of_its_base() {
    let mut board = Board::new(&board()).await;
    let note = board.make(60).await;
    let branch = fork_now(&mut board.owner, board.target, 61).await;
    let colored = with_color(&self::board());
    accepted(board.save(&colored).await);
    accepted(board.save(&edit(&colored, SORTED)).await);
    let color = board.view("Note.color");
    for (n, restarted) in [(70, false), (71, true)] {
        if restarted {
            board = board.restart().await;
        }
        Board::holds(board.value(1, note, "color").await, "red");
        // The version of the branch has no such view.
        let read = read(&mut board.owner, note, color, vec![], Some(branch)).await;
        assert!(matches!(read, ServerMessage::Refusal(_)), "{read:?}");
        let add = unit_event(&mut board.owner, note, "add", n).await;
        let add = ClientMessage::Event(add).encode_scoped(Some(branch));
        let reply = exchange(&mut board.owner, add.unwrap()).await;
        let (reply, _) = FrameMessage::decode_batch(&reply).unwrap();
        assert_eq!(result(&reply), &Value::Unit);
        for line in ["first line", "added line"] {
            Board::holds(Ok(board.on_branch(branch, note, "texts").await), line);
        }
        let texts = board.value(1, note, "texts").await.unwrap();
        assert!(!contains_value(&texts, Value::text(&"added line".into())));
    }
    // A branch from after the saves has the later version.
    let later = fork_now(&mut board.owner, board.target, 80).await;
    Board::holds(Ok(board.on_branch(later, note, "color").await), "red");
    board.server.stop().await;
}

/// The events are older than the save that moved the note.
#[tokio::test]
async fn an_event_from_before_a_save_moved_the_instance_can_be_undone() {
    let dropped = edit(
        &board(),
        &[
            ("hide:Verb<void>;", "hide:Verb<void>; drop:Verb<void>;"),
            ("hide:hide(s),", "hide:hide(s), drop:drop(s),"),
            (
                "export const Note =",
                "const drop = handler<void,Pick<NoteInput,\"lines\">>((_,s)=>{ for (const line of s.lines) if (line.text === \"first line\") s.lines.remove(line); });\nexport const Note =",
            ),
        ],
    );
    let toned = edit(
        &with_color(&dropped),
        &[(
            "type Line = {",
            r#"type Line = {tone:Default<string,"calm">; "#,
        )],
    );
    let mut board = Board::new(&dropped).await;
    let note = board.make(60).await;
    for (verb, n) in [("add", 61), ("hide", 62), ("drop", 63)] {
        invoke_unit(&mut board.owner, note, verb, n).await;
    }
    accepted(board.save(&edit(&toned, SORTED)).await);
    for (event, n) in [(61, 71), (62, 72), (63, 73)] {
        board.undo(event, n).await;
    }
    invoke_unit(&mut board.owner, note, "add", 74).await;
    for restarted in [false, true] {
        if restarted {
            board = board.restart().await;
        }
        let texts = board.value(1, note, "texts").await.unwrap();
        for line in ["first line", "added line"] {
            Board::holds(Ok(texts.clone()), line);
        }
        Board::holds(board.value(1, note, "secret").await, "unset");
        Board::holds(board.value(1, note, "color").await, "red");
        Board::holds(board.value(1, note, "title").await, "first");
    }
    board.server.stop().await;
}

/// An older compiler let only the owner read the secret, so the installed plan
/// of the notes is stricter than the one that their source gives now. A save
/// that changes nothing about the secret moves the notes (LIFE-96). A save whose
/// source loosens the label is refused.
#[tokio::test]
async fn a_newer_compiler_can_loosen_the_label_of_a_created_field() {
    use commonfabric_core_server::source::other_compiler;

    let source = edit(
        &board(),
        &[
            ("type Confidential,", "type AnyOf,type Confidential,"),
            (
                "type Owner = readonly [{",
                "type Owner = readonly [AnyOf<readonly [{",
            ),
            (
                &format!("subject:\"{}\"}}];", did(&id(1))),
                &format!(
                    r#"subject:"{}"}}, {{type:"https://commonfabric.org/cfc/atom/User"; subject:"{}"}}]>];"#,
                    did(&id(1)),
                    did(&id(2))
                ),
            ),
        ],
    );
    let lineage = [91; 32];
    let name = hex::encode(lineage);
    other_compiler::select_linked(&name, "0.0.0", |plan| {
        let reader = did(&id(2));
        for policy in plan.policies.values_mut() {
            let clauses = std::mem::take(&mut policy.confidentiality.clauses);
            for mut clause in clauses {
                clause.alternatives.retain(|atom| !named(atom, &reader));
                policy.confidentiality.clauses.insert(clause);
            }
        }
    });
    let mut board = Board::of_lineage(lineage, &source, &[]).await;
    other_compiler::clear(&name);
    let first = board.make(60).await;
    invoke_unit(&mut board.owner, first, "hide", 61).await;
    let secret = board.value(2, first, "secret").await;
    assert_eq!(secret, Err(Refusal::NotFound));

    let result = board.save(&edit(&source, PUBLIC)).await;
    let SaveResult::Rejected { diagnostics } = &result else {
        panic!("{result:?}")
    };
    let told = &diagnostics[0].message;
    assert!(told.contains("the new policy of `secret`"), "{told}");

    accepted(board.save(&with_color(&source)).await);
    let second = board.make(62).await;
    assert_eq!(board.plan(first).await, board.plan(second).await);
    Board::holds(board.value(1, first, "color").await, "red");
    Board::holds(board.value(2, first, "secret").await, "hidden");
    board.server.stop().await;
}

/// The instances of a pattern that gets a new name stay with the old one, if
/// the author says that the new one is another pattern. That is a way out of
/// every refused save. The numbers of the old pattern stay taken.
#[tokio::test]
async fn a_created_pattern_with_a_new_name_starts_without_instances() {
    for refused in [RETYPED, PUBLIC, NEW_INPUT] {
        let mut board = Board::new(&board()).await;
        let first = board.make(60).await;
        let old = board.lock.relations.active["entry#Note.lines"];
        let texts = board.view("Note.texts");
        let plan = board.plan(first).await;
        let renamed = edit(&self::board(), refused)
            .replace("Note = pattern", "Memo = pattern")
            .replace("= Note({", "= Memo({");
        accepted(board.save_retiring(&renamed).await);
        assert!(board.lock.relations.retired.contains(&old));
        assert_ne!(board.lock.relations.active["entry#Memo.lines"], old);
        let second = board.make(61).await;
        for restarted in [false, true] {
            if restarted {
                board = board.restart().await;
            }
            Board::holds(board.shown(1, first, texts).await, "first line");
            let memo = board.view("Memo.texts");
            Board::holds(board.shown(1, second, memo).await, "second line");
            assert_eq!(board.plan(first).await, plan);
        }
        board.server.stop().await;
    }
}

/// A refused save changes nothing, so the same save is refused again. No save
/// leaves an instance behind.
#[tokio::test]
async fn a_refused_save_is_refused_again() {
    let mut board = Board::new(&board()).await;
    let first = board.make(60).await;
    let retyped = edit(&self::board(), RETYPED);
    for _ in 0..2 {
        let result = board.save(&retyped).await;
        assert!(matches!(result, SaveResult::Rejected { .. }), "{result:?}");
    }
    accepted(board.save(&with_color(&self::board())).await);
    let result = board.save(&with_color(&retyped)).await;
    assert!(matches!(result, SaveResult::Rejected { .. }), "{result:?}");
    Board::holds(board.value(1, first, "color").await, "red");
    board.server.stop().await;
}

/// The page creates notes, and a note creates its comments.
#[tokio::test]
async fn a_save_is_refused_for_a_pattern_that_a_created_one_creates() {
    let moody = edit(
        THREAD,
        &[
            (
                "type CommentInput = {lines:Line[]};",
                "type CommentInput = {lines:Line[]; mood:Default<number,1>};",
            ),
            ("[UI]: <p>{s.lines", "[UI]: <p>{s.mood}{s.lines"),
        ],
    );
    let mut board = Board::new(&moody).await;
    let note = board.make(60).await;
    board.create(note, "reply", 61).await;
    let sad = edit(
        &moody,
        &[("mood:Default<number,1>", r#"mood:Default<string,"sad">"#)],
    );
    let result = board.save(&sad).await;
    let SaveResult::Rejected { diagnostics } = &result else {
        panic!("{result:?}")
    };
    let told = &diagnostics[0].message;
    assert!(
        told.contains("`Comment`") && told.contains("the type of `mood` changed"),
        "{told}"
    );
    board.create(note, "reply", 62).await;
    board.server.stop().await;
}

/// An older server saved a new version without moving the notes. The next save
/// moves them.
#[tokio::test]
async fn a_save_moves_instances_that_an_older_server_left_behind() {
    let edited = with_color(&board());
    let (mut board, first) = Board::left_behind(&board(), &edited).await;
    // The tables lack the new field.
    board.cannot_make(62).await;
    accepted(
        board
            .save(&edit(&edited, &[("<main>", "<main>Board")]))
            .await,
    );
    let second = board.make(63).await;
    for restarted in [false, true] {
        if restarted {
            board = board.restart().await;
        }
        for (note, line) in [(first, "first line"), (second, "second line")] {
            Board::holds(board.value(1, note, "texts").await, line);
            Board::holds(board.value(1, note, "color").await, "red");
        }
        assert_eq!(board.plan(first).await, board.plan(second).await);
    }
    board.server.stop().await;
}

/// A missing index does not keep the space from making notes.
#[tokio::test]
async fn an_index_that_an_older_server_did_not_add_stops_no_note() {
    let sorted = edit(&board(), SORTED);
    let (mut board, first) = Board::left_behind(&board(), &sorted).await;
    let second = board.make(62).await;
    for saved in [false, true] {
        if saved {
            let edited = edit(&sorted, &[("<main>", "<main>Board")]);
            accepted(board.save(&edited).await);
            assert_eq!(board.plan(first).await, board.plan(second).await);
        }
        for restarted in [false, true] {
            if restarted {
                board = board.restart().await;
            }
            for (note, line) in [(first, "first line"), (second, "second line")] {
                Board::holds(board.value(1, note, "texts").await, line);
            }
        }
    }
    board.server.stop().await;
}

/// A save of the same source installs the same plan. The space still has to
/// read the notes that moved, and their new column, without a restart.
#[tokio::test]
async fn the_same_source_moves_instances_that_an_older_server_left_behind() {
    let edited = with_color(&board());
    let (mut board, first) = Board::left_behind(&board(), &edited).await;
    let page = board.plan(board.app).await;
    assert_eq!(accepted(board.save(&edited).await), page);
    Board::holds(board.value(1, first, "color").await, "red");
    invoke_unit(&mut board.owner, first, "add", 62).await;
    let second = board.make(63).await;
    assert_eq!(board.plan(first).await, board.plan(second).await);
    Board::holds(board.value(1, first, "texts").await, "added line");
    board.server.stop().await;
}

/// The first note missed a version. The second one has it.
#[tokio::test]
async fn a_save_moves_instances_from_several_versions() {
    let edited = edit(&board(), &[("<h1>{s.title}</h1>", "<h2>{s.title}</h2>")]);
    let (mut board, first) = Board::left_behind(&board(), &edited).await;
    let second = board.make(62).await;
    assert_ne!(board.plan(first).await, board.plan(second).await);
    accepted(board.save(&with_color(&edited)).await);
    let third = board.make(63).await;
    let plan = board.plan(third).await;
    for (note, line) in [(first, "first line"), (second, "second line")] {
        assert_eq!(board.plan(note).await, plan);
        Board::holds(board.value(1, note, "texts").await, line);
        Board::holds(board.value(1, note, "color").await, "red");
    }
    board.server.stop().await;
}

/// Replaying the log of a space repeats what a save did to its notes, also if
/// the page that made them is gone.
#[tokio::test]
async fn a_replay_repeats_the_move_of_created_instances() {
    for removed in [false, true] {
        let mut board = Board::new(&board()).await;
        let first = board.make(60).await;
        if removed {
            let remove = event(
                board.target,
                61,
                SpaceVerbId::Remove,
                one(board.app.1),
                None,
            );
            assert_eq!(
                result(&invoke(&mut board.owner, remove).await),
                &Value::Unit
            );
        }
        let (_dir, before) = board.copy();
        accepted(board.save(&with_color(&self::board())).await);
        let mut board = board.replay(&before).await;
        if removed {
            let (owner, lock) = (&mut board.owner, &board.lock);
            board.app =
                super::instance_bindings::instance(owner, board.target, lock, 62, &[]).await;
        } else {
            Board::holds(board.value(1, first, "color").await, "red");
        }
        let second = board.make(63).await;
        Board::holds(board.value(1, second, "color").await, "red");
        board.server.stop().await;
    }
}

/// The first note missed a version that shows its secret to all readers, and it
/// cannot take it. Later saves move the other notes. The first one keeps its
/// version and its label, and it goes on working. A save tells the author why.
#[tokio::test]
async fn an_earlier_instance_does_not_stop_later_versions() {
    let public = edit(&board(), PUBLIC);
    let (mut board, first) = Board::left_behind(&board(), &public).await;
    let plan = board.plan(first).await;
    let second = board.make(62).await;
    let colored = with_color(&public);
    for (n, changed) in [(70, &colored), (72, &edit(&colored, SORTED))] {
        let (_, notices) = noticed(board.save(changed).await);
        let told = of_instances(&notices);
        for part in [
            "`Note`",
            "the new policy of `secret`",
            "keep the label rules of that version, even if this save sets stricter ones",
            "another name",
        ] {
            assert!(told.contains(part), "{told}");
        }
        assert!(!told.contains("No other instance"), "{told}");
        for restarted in [false, true] {
            if restarted {
                board = board.restart().await;
            }
            let n = n + u8::from(restarted);
            for (note, line) in [(first, "first line"), (second, "second line")] {
                invoke_unit(
                    &mut board.owner,
                    note,
                    "add",
                    n + 10 * u8::from(note == first),
                )
                .await;
                for line in [line, "added line"] {
                    Board::holds(board.value(1, note, "texts").await, line);
                }
            }
            invoke_unit(&mut board.owner, first, "hide", n + 20).await;
            assert_eq!(
                board.value(2, first, "secret").await,
                Err(Refusal::NotFound)
            );
            Board::holds(board.value(2, second, "color").await, "red");
        }
        assert_eq!(board.plan(first).await, plan);
        assert_ne!(board.plan(second).await, plan);
    }
    board.server.stop().await;
}

/// If the notes cannot take the version that they missed, a save says so. The
/// author can undo the change, or give the pattern another name.
#[tokio::test]
async fn a_save_names_instances_that_it_leaves_behind() {
    let edited = edit(&board(), RETYPED);
    let (mut board, first) = Board::left_behind(&board(), &edited).await;
    let plan = board.plan(first).await;
    for title in ["Board", "Notes"] {
        let unrelated = edit(&edited, &[("<main>", &format!("<main>{title}"))]);
        let (_, notices) = noticed(board.save(&unrelated).await);
        let told = notices.iter().find(|text| text.contains("`Note`")).unwrap();
        for part in [
            "the type of `lines.rank` changed",
            "No other instance",
            "another name",
        ] {
            assert!(told.contains(part), "{told}");
        }
        let nonce = 70 + board.revision as u8;
        board.cannot_make(nonce).await;
        assert_eq!(board.plan(first).await, plan);
        Board::holds(board.value(1, first, "texts").await, "first line");
    }
    accepted(board.save(&self::board()).await);
    let second = board.make(63).await;
    for (note, line) in [(first, "first line"), (second, "second line")] {
        Board::holds(board.value(1, note, "texts").await, line);
    }
    assert_eq!(board.plan(first).await, board.plan(second).await);
    board.server.stop().await;
}

/// The page reads its notes through their references.
#[tokio::test]
async fn a_page_reads_created_instances_across_a_save() {
    let source = edit(
        &board(),
        &[
            ("interface Bare {}", "interface Bare {title:string}"),
            (
                "    make:make(s), [UI]",
                "    make:make(s), titles:s.notes.map(n=>({title:n.piece.title})), [UI]",
            ),
        ],
    );
    let mut board = Board::new(&source).await;
    board.make(60).await;
    accepted(board.save(&with_color(&source)).await);
    for restarted in [false, true] {
        if restarted {
            board = board.restart().await;
            board.make(61).await;
        }
        let titles = board.shown(1, board.app, board.view("Page.titles")).await;
        Board::holds(titles.clone(), "first");
        if restarted {
            Board::holds(titles, "second");
        }
    }
    board.server.stop().await;
}

/// A save that LIFE-12 refuses for a created pattern changes neither pattern,
/// and a note can still be made and read. The message says what is wrong and
/// what the author can do `instead`. A save of that is accepted.
async fn check_refusal(
    parts: &[(&str, &str)],
    cause: &str,
    instead: &str,
    repaired: &[(&str, &str)],
) {
    let mut board = Board::new(&board()).await;
    let first = board.make(60).await;
    invoke_unit(&mut board.owner, first, "hide", 61).await;
    let result = board.save(&edit(&self::board(), parts)).await;
    let SaveResult::Rejected { diagnostics } = &result else {
        panic!("{result:?}")
    };
    let told = &diagnostics[0].message;
    let instead = format!(". {instead}, or give the pattern another name.");
    for part in ["`Note`", cause, &instead] {
        assert!(told.contains(part), "{told}");
    }
    let second = board.make(62).await;
    for saved in [false, true] {
        if saved {
            accepted(board.save(&edit(&self::board(), repaired)).await);
        }
        assert_eq!(board.plan(first).await, board.plan(second).await);
        for (note, line) in [(first, "first line"), (second, "second line")] {
            Board::holds(board.value(1, note, "texts").await, line);
            assert_eq!(board.value(2, note, "secret").await, Err(Refusal::NotFound));
        }
        Board::holds(board.value(1, first, "secret").await, "hidden");
    }
    board.server.stop().await;
}

#[tokio::test]
async fn a_save_is_refused_when_it_changes_the_type_of_a_created_field() {
    check_refusal(
        RETYPED,
        "the type of `lines.rank` changed",
        "Keep that field as it was and add one with another name",
        &[(
            "rank:Default<number,0>",
            r#"rank:Default<number,0>; level:Default<string,"low">"#,
        )],
    )
    .await;
}

#[tokio::test]
async fn a_save_is_refused_when_it_loosens_the_label_of_a_created_field() {
    let cause = "the new policy of `secret` admits more readers";
    check_refusal(PUBLIC, cause, "Undo that change", &[]).await;
}

#[tokio::test]
async fn a_save_is_refused_when_created_instances_lack_a_new_input() {
    let [(input, _), given] = NEW_INPUT else {
        unreachable!()
    };
    let defaulted = r#"type NoteInput = {maker:Default<string,"nobody">; "#;
    check_refusal(
        NEW_INPUT,
        "`maker` is now required and has no default",
        "Give it a default",
        &[(*input, defaulted), *given],
    )
    .await;
}

#[tokio::test]
async fn a_save_keeps_a_default_that_an_existing_instance_needs() {
    let mut board = Board::new(SIGNS).await;
    let sign = board.make(60).await;
    let source = SIGNS
        .replace(r#"Default<string,"first title">"#, "string")
        .replace("Sign({})", r#"Sign({title:"new"})"#);
    let result = board.save(&source).await;
    let SaveResult::Rejected { diagnostics } = &result else {
        panic!("{result:?}");
    };
    let told = &diagnostics[0].message;
    for part in [
        "`Sign`",
        "`title` is now required and has no default",
        "Give it a default",
    ] {
        assert!(told.contains(part), "{told}");
    }
    let text = board.view("Sign.text");
    Board::holds(board.shown(1, sign, text).await, "first title");
    board.server.stop().await;
}
