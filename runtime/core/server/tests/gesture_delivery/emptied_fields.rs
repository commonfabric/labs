//! A page that passes a field of the type `Writable<string | undefined>` to a chosen
//! pattern. An earlier compiler kept `undefined` in the type of the stored field.

use super::*;
use commonfabric_core_compiler::VERSION;
use commonfabric_core_ir::plan::{ExecutablePlan, TypeDef};
use commonfabric_core_server::source::other_compiler;
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

const SHEET: &str = r#"import {handler,pattern,UI,type Default,type JSX,type PatternRef,type PatternState,type Writable} from "@commonfabric/pattern-language";
interface Line {text:string;mark:Writable<number|undefined>}
type Given = {text:Writable<string|undefined>;line:Line};
type Editor = PatternRef<Given,{[UI]:JSX.Element}>;
type State = {spare:Writable<number|undefined>;lines:Line[];editors:Default<{editor:Editor}[],[]>;editor?:Editor;draft:Writable<string|undefined>};
const Edit = pattern((s:PatternState<Given>)=>({
    [UI]:<section><b>{s.text.get() ?? "no text"}</b><i>{s.line.text} {s.line.mark.get() ?? "unmarked"}</i></section>
}));
const write = handler<void,State>((_,s)=>{ s.draft.set("typed"); });
const wipe = handler<void,State>((_,s)=>{ s.draft.set(undefined); });
const begin = handler<void,State>((_,s)=>{
    s.draft.set("begun"); //spare
    s.lines.push({text:"first",mark:s.spare});
    s.editors.push({editor:Edit.bind({})});
    const made = s.editors.at(-1);
    if (made!==undefined) s.editor = made.editor;
});
export default pattern((s:PatternState<State>)=>({
    [UI]:<main title="CASE"><p>{s.draft.get() ?? "nothing"}</p><button onClick={begin(s)}>Begin</button>
        <button onClick={write(s)}>Write</button><button onClick={wipe(s)}>Wipe</button>
        {s.lines.map(line=><div>{s.editor ? <s.editor text={s.draft} line={line}/> : undefined}</div>)}</main>
}));"#;

fn committed(delivery: &Delivery) -> bool {
    matches!(delivery.outcome, Some(Outcome::Committed { .. }))
}

/// The plan of the page and that of the editor each come from either compiler. A
/// press empties the field where the page's own plan has the newer form. A tab that
/// is open during the update to that form keeps the value.
#[tokio::test]
async fn a_chosen_editor_shows_a_field_of_either_form() {
    let version = VERSION.to_string();
    for (case, older_sheet, older_editor) in [
        ("both newer", false, false),
        ("older editor", false, true),
        ("older sheet", true, false),
        ("both older", true, true),
    ] {
        let mut source = SHEET.replace("CASE", case);
        // The older form of a list keeps no row without a mark.
        if older_sheet {
            source = source.replace("//spare", "s.spare.set(7);");
        }
        let mut compiled = compile(&source);
        let lock = compiled.updated_lock.clone();
        let wrapped = Arc::new(AtomicUsize::new(0));
        let count = wrapped.clone();
        let wrap = move |plan: &mut ExecutablePlan| {
            // `editor` is no `Writable` field.
            let value = |ty: &TypeDef| !matches!(ty, TypeDef::Reference { .. });
            let wrapped = wrapped_fields::wrap_fields(plan, false, value);
            count.fetch_add(wrapped, Ordering::Relaxed);
        };
        match (older_sheet, older_editor) {
            (false, false) => {}
            (false, true) => other_compiler::select_linked(&lock.lineage, &version, wrap),
            (true, false) => other_compiler::select(&lock.lineage, &version, wrap),
            (true, true) => other_compiler::select_with_links(&lock.lineage, &version, wrap),
        }
        compiled = *other_compiler::apply(&lock.lineage, Box::new(compiled));
        let older = older_sheet || older_editor;
        assert_eq!(wrapped.load(Ordering::Relaxed) > 0, older, "{case}");
        other_compiler::clear(&lock.lineage);
        let dir = tempfile::tempdir().unwrap();
        install_source(dir.path(), &source, &compiled);
        installed::writer(dir.path(), 7, 2);
        let mut app = Harness::start(dir, compiled, &[1, 2]).await;

        let begun = app.fire(0, click("Begin")).await;
        assert!(committed(&begun), "{case}: {:?}", begun.outcome);
        app.shows(1, "begun").await;
        let written = app.fire(1, click("Write")).await;
        assert!(committed(&written), "{case}: {:?}", written.outcome);
        app.shows(0, "typed").await;
        assert_eq!(app.view(0).one("p").text, "typed");
        assert_eq!(app.view(0).one("b").text, "typed");
        let mark = if older_sheet {
            "first 7"
        } else {
            "first unmarked"
        };
        assert_eq!(app.view(0).one("i").text, mark);
        if older_sheet {
            let wiped = app.fire(0, click("Wipe")).await;
            assert!(!committed(&wiped), "{case}: {:?}", wiped.outcome);
            assert_eq!(app.view(0).one("p").text, "typed");
            let next = source.replace(case, "updated");
            app.update(&next, lock, 2, true).await;
            assert_eq!(app.view(0).one("main").attributes["title"], "updated");
            assert_eq!(app.view(0).one("b").text, "typed");
        }
        assert!(committed(&app.fire(0, click("Wipe")).await), "{case}");
        app.shows(1, "nothing").await;
        assert_eq!(app.view(0).one("p").text, "nothing");
        app.shutdown().await;
    }
}
