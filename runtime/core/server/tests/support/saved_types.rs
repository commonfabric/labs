//! What a save does with the values that exist when a field gets another type.

use super::instance_bindings::{instance, pattern};
use super::*;
use commonfabric_core_compiler::PlanLock;

const PAGE: &str = r#"
import {pattern,handler,UI,type PatternState,type Default,type Text} from "@commonfabric/pattern-language";
type State = {lines:Default<{text:string; FIELD}[],[]>; body:BODY};
const add = handler<void,State>((_,s)=>{ s.lines.push({text:"added" VALUE}); });
export const Page = pattern((s:PatternState<State>)=>({
    add:add(s),
    lines:s.lines.map(l=>({text:l.text, note:l.note === undefined ? "none" : SHOWN})),
    count:s.lines.length, [UI]:<p>{s.lines.length}{s.body}</p>
}));
"#;

/// A page whose lines have a field, and `value` for it in a new line.
fn page(field: &str, value: &str, shown: &str) -> String {
    page_with(field, value, shown, r#"Default<string,"">"#)
}

fn page_with(field: &str, value: &str, shown: &str, body: &str) -> String {
    PAGE.replace("FIELD", field)
        .replace("VALUE", value)
        .replace("SHOWN", shown)
        .replace("BODY", body)
}

/// An owner who saves one pattern again and again.
struct Editor {
    dir: tempfile::TempDir,
    server: Server,
    owner: Socket,
    target: Space,
    app: Space,
    lock: PlanLock,
    revision: u64,
    events: u8,
}

impl Editor {
    async fn new(source: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let server = Server::start(dir.path(), 99).await;
        let (mut owner, target) = setup(&server).await;
        let lock = pattern(&mut owner, target, source, 30).await;
        let app = instance(&mut owner, target, &lock, 41, &[]).await;
        Self {
            dir,
            server,
            owner,
            target,
            app,
            lock,
            revision: 1,
            events: 60,
        }
    }

    fn next(&mut self) -> u8 {
        self.events += 1;
        self.events
    }

    async fn submit(&mut self, source: &str, check: bool, branch: Option<u64>) -> SaveResult {
        let mut options = options(self.next(), Condition::ExpectedRevision(self.revision));
        options.check = check;
        options.branch = branch;
        let lock = self.lock.to_json().unwrap().into_bytes();
        let saved = save(&mut self.owner, self.target, source, Some(lock), options);
        saved.await.0
    }

    /// Fails if the save has no result, because the space was closed.
    async fn save(&mut self, source: &str) {
        let saved = self.submit(source, false, None).await;
        let SaveResult::Accepted { lock, .. } = saved else {
            panic!("{saved:?}")
        };
        self.lock = PlanLock::parse(std::str::from_utf8(&lock).unwrap()).unwrap();
        self.revision += 1;
    }

    /// Makes a branch that starts at the last batch.
    async fn branch(&mut self) -> u64 {
        let data = self.dir.path().join("directory/data");
        let file = sharded_path(&data, self.target.0).join("space.sqlite");
        let read = commonfabric_core_store::binding::ParkedRead::open(file).unwrap();
        let at = one(read.head().batch.to_le_bytes());
        let n = self.next();
        let fork = event(self.target, n, SpaceVerbId::Branch, at, None);
        let frame = invoke(&mut self.owner, fork).await;
        let Value::Bytes(branch) = result(&frame) else {
            panic!("{frame:?}")
        };
        u64::from_le_bytes(branch.as_slice().try_into().unwrap())
    }

    /// Checks that a save is refused with the type of `field` as the reason, as
    /// `cf save --check` says before, and also on a branch.
    async fn refuses(&mut self, source: &str, relation: &str, field: &str) {
        let relation = self.lock.relations.active[relation];
        let field = self.lock.fields[&relation].active[field];
        let target = format!("Field(RelationId({relation}), FieldId({field}))");
        let branch = self.branch().await;
        for (check, branch) in [(true, None), (false, None), (false, Some(branch))] {
            let saved = self.submit(source, check, branch).await;
            let SaveResult::Rejected { diagnostics } = &saved else {
                panic!("{saved:?}")
            };
            assert_eq!(
                diagnostics[0].message,
                format!("IncompatibleTypeWithoutMigration({target})")
            );
        }
    }

    async fn add(&mut self) {
        let n = self.next();
        invoke_unit(&mut self.owner, self.app, "add", n).await;
    }

    async fn shows(&mut self, values: &[&str]) {
        let view = self.lock.views.active["entry#Page.lines"];
        let rows = super::rows(&mut self.owner, self.app, view, None).await;
        for value in values {
            assert_value(&rows, Value::text(&(*value).into()));
        }
    }

    async fn restart(self) -> Self {
        drop(self.owner);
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

#[tokio::test]
async fn a_save_can_make_a_field_optional() {
    for (required, optional, value, shown) in [
        ("note:string", "note?:string", r#""kept""#, "l.note"),
        (
            "note:string[]",
            "note?:string[]",
            r#"["kept"]"#,
            r#"l.note.join("")"#,
        ),
        (
            "note:{a:string}",
            "note?:{a:string}",
            r#"{a:"kept"}"#,
            "l.note.a",
        ),
    ] {
        let value = format!(", note:{value}");
        let earlier = page(required, &value, shown);
        let mut editor = Editor::new(&earlier).await;
        editor.add().await;
        editor.shows(&["kept"]).await;
        let later = page(optional, "", shown);
        let checked = editor.submit(&later, true, None).await;
        assert!(matches!(checked, SaveResult::Refused), "{checked:?}");
        editor.save(&later).await;
        editor.add().await;
        editor.shows(&["kept", "none"]).await;
        editor = editor.restart().await;
        editor.shows(&["kept", "none"]).await;
        // The line without a value has none that it could get.
        editor.refuses(&earlier, "entry#Page.lines", "note").await;
        editor.add().await;
        editor.server.stop().await;
    }
}

/// A plain text and one that people edit together are stored in different ways,
/// and the plans have the same type for both.
#[tokio::test]
async fn a_save_names_the_field_whose_values_it_cannot_keep() {
    let [plain, shared] = [r#"Default<string,"">"#, r#"Default<Text,"">"#]
        .map(|body| page_with("note:string", r#", note:"n""#, "l.note", body));
    for (earlier, later) in [(&plain, &shared), (&shared, &plain)] {
        let mut editor = Editor::new(earlier).await;
        editor.add().await;
        editor.refuses(later, "entry#Page/PerSpace", "body").await;
        editor.add().await;
        editor.shows(&["n"]).await;
        editor.server.stop().await;
    }
}
