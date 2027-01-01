//! Each example checks the advice at the declaration or write and a repair.

#![cfg(not(target_arch = "wasm32"))]

use commonfabric_core_compiler::{
    CompileRequest, CompileResponse, Diagnostic, LockMode, Severity, compile_in_process,
};

const IMPORTS: &str = r#"
import {handler, pattern, type PatternState, type Default, type Confidential,
    type CurrentPrincipal, type PerUser, type TrustedActionWrite, type WriteAuthorizedBy,
    type AllowListingSkip, UI} from "@commonfabric/pattern-language";
type Team = readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:"alice"}];
type Mine = readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:CurrentPrincipal}];
"#;

fn compile(source: &str) -> CompileResponse {
    compile_in_process(&CompileRequest {
        entry: "main.tsx".into(),
        modules: [("main.tsx".into(), format!("{IMPORTS}{source}"))].into(),
        lock: None,
        edits: Default::default(),
        lock_mode: LockMode::Init,
        limits: Default::default(),
    })
}

fn accepted(source: &str) -> Vec<Diagnostic> {
    match compile(source) {
        CompileResponse::Analyzed {
            executable: Some(_),
            diagnostics,
            ..
        } => diagnostics,
        other => panic!("expected an executable, got {other:?}"),
    }
}

fn check_repair(source: &str, fixed: &str, severity: Severity, text: &str) {
    let diagnostics = match compile(source) {
        CompileResponse::Analyzed {
            executable: Some(_),
            diagnostics,
            ..
        } if severity == Severity::Notice => diagnostics,
        CompileResponse::Rejected(errors) if severity == Severity::Error => errors,
        other => panic!("expected {severity:?}, got {other:?}"),
    };
    assert!(
        diagnostics.iter().any(|d| d.severity == severity
            && d.message.contains(text)
            && d.file == "main.tsx"
            && d.line > 0),
        "{text}: {diagnostics:?}"
    );
    let after = accepted(fixed);
    assert!(after.iter().all(|d| !d.message.contains(text)), "{after:?}");
}

#[test]
fn a_write_can_disclose_a_value_or_a_choice() {
    let source = r#"
type State = {draft: Confidential<string, Team>; log: string};
const save = handler<void, State>((_, s) => { s.log = s.draft; });
export const App = pattern((s: PatternState<State>) => ({ save: save(s) }));
"#;
    let fixed = source.replace("log: string", "log: Confidential<string, Team>");
    check_repair(
        source,
        &fixed,
        Severity::Error,
        "`log` receives a value from `draft`",
    );
    let branch = source.replace("s.log = s.draft", "if (s.draft) s.log = 'yes'");
    check_repair(
        &branch,
        &branch.replace("if (s.draft) ", ""),
        Severity::Error,
        "Whether `log` changes depends on `draft`",
    );
}

#[test]
fn the_advice_names_a_source_the_destination_cannot_receive() {
    let source = r#"
type Other = readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:"bob"}];
type State = { a: Confidential<number, Team>; b: Confidential<number, Other>; log: Confidential<number, Team> };
const save = handler<void, State>((_, s) => { s.log = s.a + s.b; });
export const App = pattern((s: PatternState<State>) => ({ save: save(s) }));
"#;
    check_repair(
        source,
        &source.replace("s.a + s.b", "s.a"),
        Severity::Error,
        "`log` receives a value from `b`",
    );
}

#[test]
fn adding_a_row_discloses_its_existence() {
    let source = r#"
interface Task { title: string }
type State = {draft: Confidential<string, Team>; tasks: Default<Task[], []>};
const add = handler<void, State>((_, s) => { if (s.draft) s.tasks.push({ title: "yes" }); });
export const App = pattern((s: PatternState<State>) => ({add: add(s)}));
"#;
    check_repair(
        source,
        &source.replace("if (s.draft) ", ""),
        Severity::Error,
        "Everybody who reads `tasks` would learn whether this row exists",
    );
}

#[test]
fn a_total_needs_all_the_rows() {
    let source = r#"
interface Review { score: number }
type State = { reviews: Confidential<Default<Review[], []>, Mine> };
export const App = pattern((s: PatternState<State>) => ({ count: s.reviews.length }));
"#;
    for expression in [
        "s.reviews.length",
        "s.reviews.filter(r => r.score > 0).length",
        "s.reviews.reduce((n, r) => n + r.score, 0)",
        "s.reviews.filter(r => r.score > 0).reduce((n, r) => n + r.score, 0)",
    ] {
        let pattern = source.replace("s.reviews.length", expression);
        let fixed = pattern.replace(
            "Confidential<Default<Review[], []>, Mine>",
            "Default<Review[], []>",
        );
        check_repair(
            &pattern,
            &fixed,
            Severity::Notice,
            "This total needs every row of `reviews`",
        );
    }
}

#[test]
fn a_value_for_the_last_writer_is_shared() {
    let source = r#"
type State = { note: Confidential<Default<string, "">, Mine> };
export const App = pattern((s: PatternState<State>) => ({ note: s.note }));
"#;
    let fixed = source.replace(
        "Confidential<Default<string, \"\">, Mine>",
        "PerUser<Default<string, \"\">>",
    );
    check_repair(
        source,
        &fixed,
        Severity::Notice,
        "`note` holds one value for everybody",
    );
}

#[test]
fn a_writer_policy_belongs_on_the_field() {
    let source = r#"
type State = { note: string };
const save = handler<{value: WriteAuthorizedBy<string, typeof save>}, State>((event, s) => {
    s.note = event.value;
});
export const App = pattern((s: PatternState<State>) => ({ save: save(s) }));
"#;
    let fixed = source
        .replace(
            "value: WriteAuthorizedBy<string, typeof save>",
            "value: string",
        )
        .replace(
            "note: string",
            "note: WriteAuthorizedBy<string, typeof save>",
        );
    check_repair(
        source,
        &fixed,
        Severity::Error,
        "`WriteAuthorizedBy` has no effect on `value` here",
    );
}

#[test]
fn removing_a_row_names_the_field_and_the_required_press() {
    let source = r#"
interface Note { text: TrustedActionWrite<string, typeof save, "Save", "Room"> }
type State = { notes: Default<Note[], []> };
const save = handler<void, State>((_, s) => {
    const note = s.notes.at(0);
    if (note !== undefined) s.notes.remove(note);
});
export default pattern((s: PatternState<State>) => ({
    save: save(s),
    [UI]: <button data-ui-pattern="Room" data-ui-event-integrity="Room" data-ui-action="Save" onClick={save(s)}>Save</button>
}));
"#;
    let plain = source.replace(
        r#"TrustedActionWrite<string, typeof save, "Save", "Room">"#,
        "string",
    );
    let list = plain.replace(
        "Default<Note[], []>",
        r#"TrustedActionWrite<Default<Note[], []>, typeof save, "Save", "Room">"#,
    );
    check_repair(
        &list,
        &plain,
        Severity::Notice,
        "Removing a row of `notes` writes the list `notes`. Use the handler for the declared press of `Save` on `Room`.",
    );
    let fixed = source.replace("s.notes.remove(note)", "note.text = 'saved'");
    check_repair(
        source,
        &fixed,
        Severity::Notice,
        "Removing a row of `notes` writes its field `text`. Use the handler for the declared press of `Save` on `Room`.",
    );
}
