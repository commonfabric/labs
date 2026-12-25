//! Exercises the native test command without a deployment or client identity.

#![cfg(not(target_arch = "wasm32"))]

use std::{fs, path::Path, process::Command};

use commonfabric_core_store::{binding::Store, log};
use serde_json::Value;
use tempfile::TempDir;

const TEST: &str = include_str!("../../compiler/tests/fixtures/pattern-test/main.test.ts");
const PATTERN: &str = include_str!("../../compiler/tests/fixtures/pattern-test/main.tsx");
const SETUP_ONLY: &str = r#"export const empty = test("setup only", t => {
  const ada = t.owner("Ada");
  const tasting = Tasting({ title: "Donuts" });
  return [];
});"#;

fn fixture() -> TempDir {
    scenario(PATTERN, TEST)
}

fn run(dir: &Path, args: &[&str], code: i32) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_cf"))
        .current_dir(dir)
        // A regular file as the temp root makes even short-lived stores fail.
        .env("TMPDIR", dir.join("main.tsx"))
        .env_remove("HOME")
        .env_remove("CF_JOURNAL")
        .env("CF_SERVER", "invalid")
        .arg("test")
        .args(args)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(code), "{output:?}");
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn prints_the_default_seed_without_a_writable_temp_directory() {
    let dir = fixture();
    let output = run(dir.path(), &["main.test.ts"], 0);
    assert_eq!(output, "seed 0\nPASS a vote is counted once\n");
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
}

#[test]
fn explicit_root_allows_a_test_to_import_a_sibling_pattern() {
    let dir = tempfile::tempdir().unwrap();
    let suite = dir.path().join("suite");
    let shared = dir.path().join("shared");
    fs::create_dir(&suite).unwrap();
    fs::create_dir(&shared).unwrap();
    fs::write(shared.join("main.tsx"), PATTERN).unwrap();
    fs::write(
        suite.join("main.test.ts"),
        TEST.replace("./main.tsx", "../shared/main.tsx"),
    )
    .unwrap();
    fs::write(shared.join("unrelated.ts"), "invalid source!").unwrap();
    run(&suite, &["main.test.ts"], 2);
    run(&suite, &["--root", ".", "main.test.ts"], 2);
    let output = run(&suite, &["--root", "..", "main.test.ts"], 0);
    assert_eq!(output, "seed 0\nPASS a vote is counted once\n");
    assert_eq!(run(dir.path(), &["suite", "--root", "."], 0), output);
}

#[cfg(unix)]
#[test]
fn explicit_root_refuses_an_entry_or_import_outside_the_root() {
    let dir = fixture();
    let suite = dir.path().join("suite");
    fs::create_dir(&suite).unwrap();
    fs::write(suite.join("main.test.ts"), TEST).unwrap();
    std::os::unix::fs::symlink("../main.tsx", suite.join("main.tsx")).unwrap();
    for file in ["main.test.ts", "suite/main.test.ts"] {
        let output = run(dir.path(), &["--root", "suite", file, "--json"], 2);
        let report: Value = serde_json::from_str(&output).unwrap();
        assert_eq!(report["kind"], "CompileFailed");
        assert_eq!(report["tests"], serde_json::json!([]));
        assert!(
            report["diagnostics"][0]["message"]
                .as_str()
                .unwrap()
                .contains("root")
        );
    }
}

#[test]
fn rooted_test_resolves_the_parsed_test_api_specifier() {
    let dir = scenario(
        PATTERN,
        &TEST.replace("language/test", r"language/\u0074est"),
    );
    let output = run(dir.path(), &["--root", ".", "main.test.ts"], 0);
    assert_eq!(output, "seed 0\nPASS a vote is counted once\n");
}

#[test]
fn rooted_test_reports_the_byte_limit_before_decoding_a_split_character() {
    let dir = fixture();
    let source = " ".repeat(commonfabric_core_compiler::MAX_MODULE_BYTES) + "é";
    fs::write(dir.path().join("main.tsx"), source).unwrap();
    let output = run(dir.path(), &["--root", ".", "main.test.ts", "--json"], 2);
    let report: Value = serde_json::from_str(&output).unwrap();
    assert_eq!(
        report["diagnostics"][0]["message"],
        "source byte limit exceeded"
    );
}

#[test]
fn files_without_exported_tests_fail_compilation() {
    let dir = fixture();
    fs::write(dir.path().join("empty.test.ts"), "").unwrap();
    fs::write(
        dir.path().join("imports.test.tsx"),
        r#"import { test } from "@commonfabric/pattern-language/test";"#,
    )
    .unwrap();
    let args = [
        "--json",
        "empty.test.ts",
        "imports.test.tsx",
        "main.test.ts",
    ];
    let report: Value = serde_json::from_str(&run(dir.path(), &args, 2)).unwrap();
    assert_eq!(report["kind"], "CompileFailed");
    assert_eq!(report["tests"], serde_json::json!([]));
    let errors = report["diagnostics"].as_array().unwrap();
    assert_eq!(errors.len(), 2);
    for (error, file) in errors.iter().zip(["empty.test.ts", "imports.test.tsx"]) {
        assert_eq!(error["file"], file);
        assert_eq!(error["message"], "export at least one test");
    }
}

#[test]
fn a_file_with_no_steps_fails_even_when_another_file_passes() {
    let dir = fixture();
    let setup = format!(
        r#"import {{ test }} from "@commonfabric/pattern-language/test";
import Tasting from "./main.tsx";
{SETUP_ONLY}"#
    );
    fs::write(dir.path().join("empty.test.ts"), setup).unwrap();
    let output = run(dir.path(), &["empty.test.ts", "main.test.ts"], 1);
    assert!(
        output.contains("empty.test.ts:1:1 ran no steps"),
        "{output}"
    );
    assert!(!output.contains("PASS setup only"));
    assert!(output.contains("PASS a vote is counted once"));
    let report: Value =
        serde_json::from_str(&run(dir.path(), &["--json", "empty.test.ts"], 1)).unwrap();
    assert_eq!(report["kind"], "TestFailed");
    assert_eq!(report["diagnostics"][0]["file"], "empty.test.ts");
    assert_eq!(report["diagnostics"][0]["message"], "ran no steps");
}

#[test]
fn one_export_with_steps_suffices_for_the_file() {
    let dir = scenario(PATTERN, &format!("{TEST}\n{SETUP_ONLY}"));
    let output = run(dir.path(), &["main.test.ts"], 0);
    assert!(output.contains("PASS a vote is counted once"));
}

#[test]
fn a_directory_runs_both_test_extensions_in_name_order() {
    let dir = fixture();
    fs::write(
        dir.path().join("another.test.tsx"),
        TEST.replace("a vote is counted once", "another vote"),
    )
    .unwrap();
    let nested = dir.path().join("nested");
    fs::create_dir_all(nested.join("empty")).unwrap();
    fs::write(nested.join("main.tsx"), PATTERN).unwrap();
    fs::write(
        nested.join("main.test.ts"),
        TEST.replace("a vote is counted once", "nested vote"),
    )
    .unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(dir.path(), nested.join("cycle")).unwrap();
    let output = run(dir.path(), &["."], 0);
    assert_eq!(
        output,
        "seed 0\nPASS another vote\nPASS a vote is counted once\nPASS nested vote\n"
    );
}

#[test]
fn reports_the_failed_step_and_continues_with_the_next_file() {
    let dir = fixture();
    fs::write(
        dir.path().join("mismatch.test.tsx"),
        TEST.replace("votes: 1", "votes: 2"),
    )
    .unwrap();
    let output = run(
        dir.path(),
        &["--seed", "42", "mismatch.test.tsx", "main.test.ts"],
        1,
    );
    assert!(output.contains("seed 42\nFAIL a vote is counted once\n"));
    assert!(output.contains(
        r#"mismatch.test.tsx:17:5 ada.sees(tasting.tally, [{ name: "plum", votes: 2 }])"#
    ));
    assert!(output.contains("[0].votes: stated 2, read 1\nPASS a vote is counted once"));
}

#[test]
fn json_reports_the_failure_and_keeps_distinct_stores_for_both_files() {
    let dir = fixture();
    fs::write(
        dir.path().join("mismatch.test.ts"),
        TEST.replace("votes: 1", "votes: 2"),
    )
    .unwrap();
    let args = [
        "--json",
        "--store-dir",
        "kept",
        "main.test.ts",
        "mismatch.test.ts",
    ];
    let report: Value = serde_json::from_str(&run(dir.path(), &args, 1)).unwrap();
    assert_eq!(report["kind"], "TestFailed");
    assert_eq!(report["seed"], 0);
    let tests = report["tests"].as_array().unwrap();
    assert_eq!(tests.len(), 2);
    assert_eq!(tests[0]["passed"], true);
    assert_eq!(tests[1]["passed"], false);
    let failure = &tests[1]["failure"];
    assert_eq!(failure["file"], "mismatch.test.ts");
    assert_eq!(failure["line"], 17);
    assert!(
        failure["detail"]
            .as_str()
            .unwrap()
            .contains("[0].votes: stated 2, read 1")
    );
    assert_ne!(tests[0]["store"], tests[1]["store"]);
    for test in tests {
        assert!(Path::new(test["store"].as_str().unwrap()).is_file());
    }
}

#[test]
fn compile_errors_prevent_every_file_from_running() {
    let dir = fixture();
    fs::write(
        dir.path().join("typo.test.ts"),
        TEST.replace("tasting.vote,", "tasting.vtoe,"),
    )
    .unwrap();
    let args = ["--store-dir", "kept", "main.test.ts", "typo.test.ts"];
    let output = run(dir.path(), &args, 2);
    assert!(output.contains("typo.test.ts:13:23 unknown export or verb `vtoe`"));
    let report: Value =
        serde_json::from_str(&run(dir.path(), &["--json", "typo.test.ts"], 2)).unwrap();
    assert_eq!(report["kind"], "CompileFailed");
    assert_eq!(report["diagnostics"][0]["line"], 13);
    assert!(report["tests"].as_array().unwrap().is_empty());
    assert!(!dir.path().join("kept").exists());
    run(dir.path(), &[], 2);
    run(dir.path(), &["main.test.ts", "--seed", "-1"], 2);
}

#[test]
fn kept_stores_reopen_and_reproduce_the_batch_log_by_seed() {
    let dir = fixture();
    let batches = |seed: u64| {
        let output = run(
            dir.path(),
            &[
                "main.test.ts",
                "--json",
                "--seed",
                &seed.to_string(),
                "--store-dir",
                "kept",
            ],
            0,
        );
        let report: Value = serde_json::from_str(&output).unwrap();
        assert_eq!(report["seed"], seed);
        assert_eq!(report["kind"], "Passed");
        assert_eq!(report["tests"][0]["passed"], true);
        let path = Path::new(report["tests"][0]["store"].as_str().unwrap());
        assert!(path.starts_with(dir.path().join("kept").canonicalize().unwrap()));
        let store = Store::open(path).unwrap();
        store
            .reader()
            .unwrap()
            .read(|snapshot| {
                let head = snapshot.image_positions()?;
                assert!(head.batch > 0);
                (1..=head.batch)
                    .map(|n| {
                        Ok(log::read_batch(snapshot, head.generation, n)?
                            .unwrap()
                            .encode()?)
                    })
                    .collect::<Result<Vec<_>, _>>()
            })
            .unwrap()
    };
    let first = batches(u64::MAX);
    assert!(first == batches(u64::MAX));
    assert!(first != batches(0));
    assert_eq!(fs::read_dir(dir.path().join("kept")).unwrap().count(), 3);
}

fn scenario(pattern: &str, test: &str) -> TempDir {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("main.tsx"), pattern).unwrap();
    fs::write(dir.path().join("main.test.ts"), test).unwrap();
    dir
}

#[test]
fn role_dependent_controls_write_shared_and_session_state() {
    let dir = scenario(
        include_str!("fixtures/my-role/main.tsx"),
        r#"import { button, test } from "@commonfabric/pattern-language/test";
import List from "./main.tsx";
export const choices = test("editable list", (t) => {
  const owner = t.owner("Ada");
  const writer = t.writer("Ben");
  const reader = t.reader("Cam");
  const list = List({});
  return [
    owner.presses(button("Add")),
    reader.lacks(button("Choose")),
    writer.presses(button("Choose")),
    writer.sees(list.draft, "pear"),
    owner.sees(list.draft, "none"),
    reader.sees(list.selected, "pear"),
    owner.presses(button("Remove")),
    writer.sees(list.count, 0),
  ];
});"#,
    );
    for file in ["index.html", "guest.js"] {
        fs::copy(
            Path::new("tests/fixtures/my-role").join(file),
            dir.path().join(file),
        )
        .unwrap();
    }
    assert_eq!(
        run(dir.path(), &["main.test.ts"], 0),
        "seed 0\nPASS editable list\n"
    );
}

#[test]
fn finds_sibling_fields_and_mapped_buttons_in_the_active_projection() {
    let dir = scenario(
        r#"import {
  type Default, handler, pattern, type PatternState, type PerSession, UI,
} from "@commonfabric/pattern-language";
type State = {
  pieces: Default<{ title: string }[], []>;
  query: PerSession<Default<string, "">>;
  selected: Default<string, "">;
};
const search = handler<{ value: string }, State>(({ value }, s) => {
  s.query = value;
});
const add = handler<{ title: string }, State>(({ title }, s) => {
  s.pieces.push({ title });
});
const select = handler<{ title: string }, State>(({ title }, s) => {
  s.selected = title;
});
export default pattern((s: PatternState<State>) => {
  const choose = select(s);
  return {
    add: add(s), selected: s.selected, query: s.query,
    [UI]: <section>
      {s.pieces.map((p) => <span>{p.title}</span>)}
      <input aria-label="Search summaries" onChange={search(s)} />
      {s.pieces.filter((p) => p.title.includes(s.query.trim())).map((p) => (
        <div>
          {p.title !== "" && (
            <button onClick={() => choose({ title: p.title })}>{p.title}</button>
          )}
        </div>
      ))}
    </section>,
  };
});"#,
        r#"import { button, field, test } from "@commonfabric/pattern-language/test";
import Grid from "./main.tsx";
export const search = test("search summaries", (t) => {
  const owner = t.owner("Ada");
  const grid = Grid({});
  return [
    owner.fills(field("Search summaries"), " EGGS "),
    owner.sees(grid.query, " EGGS "),
  ];
});
export const buttons = test("mapped buttons", (t) => {
  const owner = t.owner("Ada");
  const grid = Grid({});
  return [
    owner.lacks(button("Empty grid", grid)),
    owner.sends(grid.add, { title: "MILK" }),
    owner.sends(grid.add, { title: "EGGS" }),
    owner.presses(button("EGGS", grid)),
    owner.sees(grid.selected, "EGGS"),
    owner.fills(field("Search summaries"), " EGGS "),
    owner.lacks(button("MILK", grid)),
    owner.presses(button("EGGS", grid)),
  ];
});"#,
    );
    assert_eq!(
        run(dir.path(), &["main.test.ts"], 0),
        "seed 0\nPASS search summaries\nPASS mapped buttons\n"
    );
    let path = dir.path().join("main.test.ts");
    let test = fs::read_to_string(&path).unwrap();
    fs::write(&path, test.replace(r#"button("MILK""#, r#"button("EGGS""#)).unwrap();
    let failure = run(dir.path(), &["main.test.ts"], 1);
    assert!(
        failure.contains("unexpected or ambiguous control"),
        "{failure}"
    );
    assert!(failure.contains(r#"button "EGGS""#), "{failure}");
}

#[test]
fn sessions_isolate_filters_share_preferences_and_commit_space_changes() {
    let dir = scenario(
        r#"import {
  type Default, handler, pattern, type PatternState, type PerSession, type PerUser,
} from "@commonfabric/pattern-language";
type State = {
  filter: PerSession<Default<string, "">>;
  preference: PerUser<Default<string, "">>;
  archived: Default<boolean, false>;
};
const edit = handler<{ text: string }, State>(({ text }, s) => {
  s.filter = text;
  s.preference = text;
});
const archive = handler<{ value: boolean }, State>(({ value }, s) => {
  s.archived = value;
});
export default pattern((s: PatternState<State>) => ({
  edit: edit(s), archive: archive(s),
  filter: s.filter, preference: s.preference, archived: s.archived,
}));"#,
        r#"import { test } from "@commonfabric/pattern-language/test";
import Spaces from "./main.tsx";
export const tabs = test("two tabs and a writer", (t) => {
  const owner = t.owner("Ada");
  const second = owner.session("second");
  const writer = t.writer("Ben");
  const spaces = Spaces({});
  return [
    owner.sends(spaces.edit, { text: "first" }),
    second.sees(spaces.filter, ""),
    second.sees(spaces.preference, "first"),
    second.sends(spaces.edit, { text: "second" }),
    owner.sees(spaces.filter, "first"),
    owner.sees(spaces.preference, "second"),
    writer.sees(spaces.preference, ""),
    second.sends(spaces.archive, { value: true }),
    owner.sees(spaces.archived, true),
    writer.sees(spaces.archived, true),
    owner.sends(spaces.archive, { value: false }),
    second.sees(spaces.archived, false),
    second.sees(spaces.filter, "second"),
  ];
});"#,
    );
    assert_eq!(
        run(dir.path(), &["main.test.ts"], 0),
        "seed 0\nPASS two tabs and a writer\n"
    );
    let plan =
        commonfabric_core_compiler::compile_test_file(dir.path().join("main.test.ts")).unwrap();
    let run = |path| {
        let report = commonfabric_core_workloads::pattern_test::run_test_plan(&plan, 0, path);
        assert!(report.tests[0].passed, "{report}");
        report.tests.into_iter().next().unwrap().batch_log
    };
    assert!(run(None) == run(Some(dir.path())));
}

#[test]
fn binds_current_principal_and_preserves_missing_record_fields() {
    let dir = scenario(
        r#"import {
  type Confidential, type CurrentPrincipal, pattern, type PatternState,
} from "@commonfabric/pattern-language";
type Private<T> = Confidential<T, readonly [{
  type: "https://commonfabric.org/cfc/atom/User";
  subject: CurrentPrincipal;
}]>;
type State = { access: Private<{ address?: string; name: string }> };
export default pattern((s: PatternState<State>) => ({ name: s.access.name }));"#,
        r#"import { test } from "@commonfabric/pattern-language/test";
import Directory from "./main.tsx";
export const access = test("private record", (t) => {
  const owner = t.owner("Ada");
  const dir = Directory({ access: { name: "Team" } });
  return [owner.sees(dir.name, "Team")];
});"#,
    );
    assert_eq!(
        run(dir.path(), &["main.test.ts"], 0),
        "seed 0\nPASS private record\n"
    );
}

#[test]
fn binds_actors_to_principal_inputs() {
    let dir = scenario(
        r#"import { pattern, type PatternState, type Principal } from "@commonfabric/pattern-language";
type State = { owner: Principal; access: { editor: Principal } };
export default pattern((s: PatternState<State>, { viewer }) => ({
  owns: viewer === s.owner, edits: viewer === s.access.editor,
}));"#,
        r#"import { test } from "@commonfabric/pattern-language/test";
import Home from "./main.tsx";
export const roles = test("principal inputs", (t) => {
  const owner = t.owner("Ada");
  const editor = t.writer("Ben");
  const home = Home({ owner, access: { editor } });
  return [
    owner.sees(home.owns, true),
    owner.sees(home.edits, false),
    editor.sees(home.owns, false),
    editor.sees(home.edits, true),
  ];
});"#,
    );
    assert_eq!(
        run(dir.path(), &["main.test.ts"], 0),
        "seed 0\nPASS principal inputs\n"
    );
    let path = dir.path().join("main.test.ts");
    let source = fs::read_to_string(&path).unwrap();
    fs::write(
        &path,
        source.replace("Home({ owner,", r#"Home({ owner: "Ada","#),
    )
    .unwrap();
    assert!(run(dir.path(), &["main.test.ts"], 2).contains("expected Principal"));
}

#[test]
fn decodes_records_and_lists_with_missing_fields() {
    let dir = scenario(
        r#"import { handler, pattern, type PatternState } from "@commonfabric/pattern-language";
type Entry = { amount: number; currency?: string; label: string };
type Column = { label: string; numeric: boolean };
type State = { entry: Entry; columns: Column[] };
const double = handler<Entry, State>((item, s) => {
  s.entry = { amount: item.amount * 2, label: item.label };
});
export default pattern((s: PatternState<State>) => ({
  double: double(s), entry: s.entry, columns: s.columns.map((c) => ({ label: c.label, numeric: c.numeric })),
}));"#,
        r#"import { test } from "@commonfabric/pattern-language/test";
import Ledger from "./main.tsx";
export const setup = test("ledger", (t) => {
  const ada = t.owner("Ada");
  const ledger = Ledger({
    entry: { label: "Bread", amount: 4 },
    columns: [{ label: "Category", numeric: false }, { label: "Cost", numeric: true }],
  });
  return [
    ada.sees(ledger.entry, { amount: 4, currency: undefined, label: "Bread" }),
    ada.sends(ledger.double, ({ read }) => read(ledger.entry)),
    ada.sees(ledger.entry, { amount: 8, label: "Bread" }),
    ada.sees(ledger.columns, [{ label: "Category", numeric: false }, { label: "Cost", numeric: true }]),
  ];
});"#,
    );
    assert_eq!(
        run(dir.path(), &["main.test.ts"], 0),
        "seed 0\nPASS ledger\n"
    );
}

#[test]
fn parses_json_rows_in_a_handler_and_a_derived_value() {
    let dir = scenario(
        r#"import { handler, pattern, type Default, type PatternState } from "@commonfabric/pattern-language";
interface Order { id: string; total: number; note?: string }
type State = { orders: Default<Order[], []>; raw: Default<string, "[]"> };
const load = handler<{ text: string }, State>(({ text }, s) => {
  const orders: Order[] = JSON.parse(text);
  for (const order of orders) s.orders.push(order);
  s.raw = JSON.stringify(orders.map((order) => ({ id: order.id, note: order.note, total: order.total })));
});
const total = (raw: string): number => {
  const orders: { total: number }[] = JSON.parse(raw);
  return orders.reduce((sum: number, order) => sum + order.total, 0);
};
export default pattern((s: PatternState<State>) => ({
  notes: s.orders.map((order) => order.note ?? order.id),
  raw: s.raw,
  total: total(s.raw),
  load: load(s),
}));"#,
        r#"import { test } from "@commonfabric/pattern-language/test";
import Orders from "./main.tsx";
export const orders = test("orders", (t) => {
  const ada = t.owner("Ada");
  const app = Orders({});
  return [
    ada.sees(app.total, 0),
    ada.sends(app.load, { text: '[{"total":1,"id":"a","extra":null},{"id":"b","total":2,"note":"x"}]' }),
    ada.sees(app.notes, ["a", "x"]),
    ada.sees(app.raw, '[{"id":"a","total":1},{"id":"b","note":"x","total":2}]'),
    ada.sees(app.total, 3),
    ada.sends(app.load, { text: '[{"id":"c","total":4},{"id":"d"}]' }).refused("handler"),
    ada.sees(app.notes, ["a", "x"]),
    ada.sees(app.total, 3),
  ];
});"#,
    );
    assert_eq!(
        run(dir.path(), &["main.test.ts"], 0),
        "seed 0\nPASS orders\n"
    );
}

#[test]
fn decodes_enum_cases_in_inputs_and_events() {
    let dir = scenario(
        r#"import { handler, pattern, type PatternState } from "@commonfabric/pattern-language";
type Mode = "native" | "light" | "dark";
type Style = { id?: string; mode: Mode };
type State = { style?: Style };
const set = handler<{ style: Style }, State>(({ style }, s) => { s.style = style; });
export default pattern((s: PatternState<State>) => ({
  style: s.style, set: set(s),
}));"#,
        r#"import { test } from "@commonfabric/pattern-language/test";
import Loom from "./main.tsx";
export const unset = test("unset", (t) => {
  const ada = t.owner("Ada");
  const loom = Loom({});
  return [
    ada.sees(loom.style, undefined),
    ada.sends(loom.set, { style: { mode: "dark" } }),
    ada.sees(loom.style, { mode: "dark" }),
  ];
});
export const theme = test("theme", (t) => {
  const ada = t.owner("Ada");
  const loom = Loom({ style: { mode: "dark" } });
  return [
    ada.sees(loom.style, { id: undefined, mode: "dark" }),
    ada.sends(loom.set, { style: { mode: "native", id: "quiet" } }),
    ada.sees(loom.style, { mode: "native", id: "quiet" }),
    ada.sees(loom.style, (style) => style !== undefined && style.id === "quiet"),
    ada.sends(loom.set, { style: { mode: "light" } }),
    ada.sees(loom.style, { id: undefined, mode: "light" }),
  ];
});"#,
    );
    assert_eq!(
        run(dir.path(), &["main.test.ts"], 0),
        "seed 0\nPASS unset\nPASS theme\n"
    );
    let path = dir.path().join("main.test.ts");
    let source = fs::read_to_string(&path).unwrap();
    fs::write(&path, source.replace(r#""dark""#, r#""sepia""#)).unwrap();
    assert!(run(dir.path(), &["main.test.ts"], 2).contains("sepia"));
}

#[test]
fn views_show_union_values_in_text_names_and_reviews() {
    let dir = scenario(
        r#"import {
  type Default, handler, pattern, type PatternState, type TrustedActionWrite, UI,
} from "@commonfabric/pattern-language";
type Color = "green" | "yellow";
type State = {
  on: Default<boolean, false>;
  count: Default<number, 3>;
  color: Default<Color, "green">;
  spare?: Color;
  limit?: number | string;
  saved: TrustedActionWrite<Default<string, "">, typeof save, "Save", "Card">;
};
const toggle = handler<void, State>((_, s) => {
  s.on = !s.on;
  s.color = "yellow";
  s.spare = "green";
  s.limit = s.on ? 1.5 : "few";
});
const save = handler<void, State>((_, s) => { s.saved = "saved"; });
export default pattern((s: PatternState<State>) => {
  const shown = s.on ? s.count : "none";
  return {
    saved: s.saved, toggle: toggle(s),
    [UI]: <div>
      <p>{shown}</p>
      <i>{s.color}</i>
      <b>{s.spare}</b>
      <em>{s.limit}</em>
      <button onClick={toggle(s)}>{s.color}</button>
      <button aria-label={s.color}>Labeled color</button>
      <button onClick={toggle(s)}>{shown}</button>
      <select aria-label={s.spare} />
      <cf-chip interactive label={s.color} onClick={toggle(s)} />
      <section data-ui-pattern="Card" data-ui-event-integrity="Card">
        <button data-ui-action="Save" discloses={[shown, s.color]} onClick={save(s)}>Save</button>
      </section>
    </div>,
  };
});"#,
        r#"import { button, control, test } from "@commonfabric/pattern-language/test";
import Card from "./main.tsx";
export const scalars = test("number or string", (t) => {
  const ada = t.owner("Ada");
  const card = Card({});
  return [
    ada.sees(control("p", "").textContent, "none"),
    ada.presses(button("none")),
    ada.sees(control("p", "").textContent, "3"),
    ada.sees(control("em", "").textContent, "1.5"),
    ada.presses(button("3")),
    ada.sees(control("em", "").textContent, "few"),
    ada.sees(card.saved, ""),
  ];
});
export const optional = test("optional", (t) => {
  const ada = t.owner("Ada");
  const card = Card({});
  return [
    ada.sees(control("b", "").textContent, ""),
    ada.sees(control("em", "").textContent, ""),
    ada.lacks(control("combobox", "green")),
    ada.sends(card.toggle, undefined),
    ada.sees(control("b", "").textContent, "green"),
    ada.sees(control("combobox", "green").textContent, ""),
  ];
});
export const literals = test("string literals", (t) => {
  const ada = t.owner("Ada");
  const card = Card({});
  return [
    ada.sees(control("i", "").textContent, "green"),
    ada.sees(control("button", "green").all.textContent, ["green", "Labeled color", ""]),
    ada.lacks(button("yellow")),
    ada.sends(card.toggle, undefined),
    ada.sees(control("i", "").textContent, "yellow"),
    ada.lacks(button("green")),
  ];
});
export const review = test("review", (t) => {
  const ada = t.owner("Ada");
  const card = Card({});
  return [
    ada.presses(button("Save")),
    ada.sees(card.saved, "saved"),
  ];
});"#,
    );
    let output = run(dir.path(), &["main.test.ts"], 0);
    assert_eq!(
        output,
        "seed 0\nPASS number or string\nPASS optional\nPASS string literals\nPASS review\n"
    );
}

#[test]
fn advances_the_shared_note_version() {
    let dir = scenario(
        include_str!("../../../../patterns/apps/shared-note/main.tsx"),
        r#"import { test } from "@commonfabric/pattern-language/test";
import SharedNote from "./main.tsx";
export const version = test("shared version", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const note = SharedNote({});
  return [
    ada.sees(note.version, 0),
    ada.sends(note.setContent, { content: "Tea and cake" }),
    ben.sees(note.content, "Tea and cake"),
    ben.sees(note.version, 1),
  ];
});"#,
    );
    assert_eq!(
        run(dir.path(), &["main.test.ts"], 0),
        "seed 0\nPASS shared version\n"
    );
}

#[test]
fn moves_comment_ranges_across_shared_text_edits() {
    let dir = scenario(
        r#"import {
  type Default, handler, pattern, type PatternState, type Text, type TextRange,
} from "@commonfabric/pattern-language";
interface Comment { range?: TextRange }
type Note = { content: Default<Text, "">; comments: Default<Comment[], []> };
const setContent = handler<{ content: string }, Note>(({ content }, s) => {
  s.content.applyChanges([{ from: 0, to: s.content.length, insert: content }]);
});
const prepend = handler<{ text: string }, Note>(({ text }, s) => {
  s.content.applyChanges([{ from: 0, to: 0, insert: text }]);
});
const post = handler<{ from: number; to: number; version: number }, Note>((e, s) => {
  s.comments.push({ range: s.content.range(e.from, e.to, e.version) });
});
export default pattern((s: PatternState<Note>) => ({
  content: s.content.slice(0), version: s.content.version,
  ranges: s.comments.map((row) => ({ from: row.range?.from, to: row.range?.to })),
  setContent: setContent(s), prepend: prepend(s), post: post(s),
}));"#,
        r#"import { test } from "@commonfabric/pattern-language/test";
import SharedNote from "./main.tsx";
export const anchors = test("comment range", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const note = SharedNote({});
  return [
    ada.sends(note.setContent, { content: "Tea and cake" }),
    ada.sends(note.post, ({ read }) => ({ from: 8, to: 12, version: read(note.version) })),
    ben.sees(note.ranges, [{ from: 8, to: 12 }]),
    ben.sends(note.prepend, { text: "Menu\n" }),
    ada.sees(note.version, 2),
    ada.sees(note.ranges, [{ from: 13, to: 17 }]),
    // An insertion at the start of the old selection belongs inside it.
    ada.sends(note.post, { from: 0, to: 3, version: 1 }),
    ben.sees(note.ranges, [{ from: 13, to: 17 }, { from: 0, to: 8 }]),
  ];
});"#,
    );
    assert_eq!(
        run(dir.path(), &["main.test.ts"], 0),
        "seed 0\nPASS comment range\n"
    );
}

#[test]
fn starting_rows_are_independent_and_can_be_overridden_or_removed() {
    let dir = scenario(
        r#"import { type Default, handler, pattern, type PatternState } from "@commonfabric/pattern-language";
type Book = { title: string };
type State = { books: Default<Book[], [{ title: "Dawn" }, { title: "Dawn" }, { title: "Dusk" }]> };
const remove = handler<void, State>((_, s) => {
  const first = s.books.at(0);
  if (first !== undefined) s.books.remove(first);
});
const add = handler<void, State>((_, s) => { s.books.push({ title: "Night" }); });
export default pattern((s: PatternState<State>) => ({
  remove: remove(s), add: add(s), titles: s.books.map(b => b.title),
}));"#,
        r#"import { test } from "@commonfabric/pattern-language/test";
import Books from "./main.tsx";
export const setup = test("starting rows", (t) => {
  const ada = t.owner("Ada");
  const ben = t.reader("Ben");
  const shelf = Books({});
  const empty = Books({ books: [] });
  const supplied = Books({ books: [{ title: "Noon" }] });
  return [
    ada.sees(shelf.titles, ["Dawn", "Dawn", "Dusk"]),
    ada.sends(shelf.remove, undefined),
    ben.sees(shelf.titles, ["Dawn", "Dusk"]),
    ada.sends(shelf.remove, undefined),
    ada.sends(shelf.remove, undefined),
    ben.sees(shelf.titles, []),
    ada.sends(shelf.add, undefined),
    ben.sees(shelf.titles, ["Night"]),
    ada.sees(empty.titles, []),
    ada.sees(supplied.titles, ["Noon"]),
  ];
});"#,
    );
    assert_eq!(
        run(dir.path(), &["main.test.ts"], 0),
        "seed 0\nPASS starting rows\n"
    );
}

#[test]
fn seeds_default_collections_and_sends_record_arrays() {
    let dir = scenario(
        r#"import { type Default, handler, pattern, type PatternState } from "@commonfabric/pattern-language";
type Entry = { amount: number; currency?: string; label: string };
type State = { entries: Default<Entry[], []> };
const add = handler<{ batch: { amount: number; label: string }[] }, State>((event, s) => {
  for (const item of event.batch) s.entries.push({ amount: item.amount, label: item.label });
});
export default pattern((s: PatternState<State>) => ({
  add: add(s), labels: s.entries.map((item) => item.label),
  amounts: s.entries.map((item) => item.amount),
}));"#,
        r#"import { test } from "@commonfabric/pattern-language/test";
import Ledger from "./main.tsx";
export const setup = test("items", (t) => {
  const ada = t.owner("Ada");
  const ledger = Ledger({ entries: [{ label: "Bread", amount: 4 }] });
  return [
    ada.sees(ledger.labels, ["Bread"]),
    ada.sends(ledger.add, { batch: [{ label: "Tea", amount: 3 }] }),
    ada.sees(ledger.labels, ["Bread", "Tea"]),
    ada.sees(ledger.amounts, [4, 3]),
  ];
});"#,
    );
    assert_eq!(
        run(dir.path(), &["main.test.ts"], 0),
        "seed 0\nPASS items\n"
    );
}

const COMPOSER: &str = r#"import {type Default, handler, pattern, type PatternState, UI} from "@commonfabric/pattern-language";
type State = { entries: Default<{ title: string }[], []> };
const append = handler<{message:string}, State>(({message},s) => {
  s.entries.push({title:message.trim()});
});
export default pattern((s:PatternState<State>)=>({
  titles:s.entries.map(x=>x.title),
  [UI]:<section>
    <cf-message-input aria-label="New item" oncf-send={append(s)} />
    <cf-message-input aria-label="Another" oncf-send={append(s)} />
    {s.entries.length === 0 && <cf-empty-state message="Nothing here" />}
    <button className={s.entries.length === 0 ? "empty" : "full"}
      style={{backgroundColor:s.entries.length === 0 ? "gray" : "blue", opacity:0.5}}>Status</button>
    {s.entries.map(x=><cf-link-preview url={`https://example.org/${x.title}`} />)}
  </section>
}));"#;

const OBSERVE: &str = r#"import {test,field,control,button} from "@commonfabric/pattern-language/test";
import Board from "./main.tsx";
export const checks=test("rendered controls", t=>{
  const ada=t.owner("Ada");
  const other=ada.session("other");
  const board=Board({});
  return [
    ada.sees(control("cf-empty-state","").message,"Nothing here"),
    ada.sees(control("cf-link-preview","").count,0),
    ada.sees(field("New item")["aria-label"],"New item"),
    ada.sees(button("Status").className,"empty"),
    ada.sees(button("Status").style.backgroundColor,"gray"),
    ada.fills(field("New item")," Tea "),
    other.fills(field("New item"),"Milk"),
    ada.fills(field("Another"),"Jam"),
    ada.sees(board.titles,[]),
    ada.presses(field("New item")),
    ada.sees(board.titles,["Tea"]),
    ada.sees(control("cf-empty-state","").count,0),
    ada.lacks(control("cf-empty-state","")),
    ada.sees(button("Status").className,"full"),
    ada.sees(button("Status").style,"background-color:blue;opacity:0.5;"),
    ada.sees(button("Status").style.backgroundColor,"blue"),
    ada.sees(control("cf-link-preview","").url,"https://example.org/Tea"),
    other.presses(field("New item")),
    ada.presses(field("Another")),
    ada.sees(control("cf-link-preview","").count,3),
    ada.sees(control("cf-link-preview","").all.url,[
      "https://example.org/Tea","https://example.org/Milk","https://example.org/Jam"
    ]),
  ];
});"#;

#[test]
fn sends_the_selected_sessions_draft_and_reads_current_projected_rows() {
    let dir = scenario(COMPOSER, OBSERVE);
    assert_eq!(
        run(dir.path(), &["main.test.ts"], 0),
        "seed 0\nPASS rendered controls\n"
    );
}

/// The test draws the page without its parts, so it cannot say that a control of
/// a part is absent.
#[test]
fn a_control_inside_a_part_is_neither_found_nor_absent() {
    let app = r#"import {pattern,handler,UI,type InstanceRef,type PatternState,type Default,type Verb} from "@commonfabric/pattern-language";
type State={n:Default<number,0>};
const add=handler<{by:number},State>(({by},s)=>{s.n=s.n+by;});
const Inner=pattern((s:PatternState<{text:string}>)=>({[UI]:<p><cf-button aria-label="Deep">{s.text}</cf-button></p>}));
const Note=pattern((s:PatternState<{text:string}>)=>({text:s.text,[UI]:<button>Delete</button>}));
const keep=handler<void,{}>(()=>{const note:InstanceRef<{text:string}>=Note({text:"a"});});
const Card=pattern((s:PatternState<{label:string;add:Verb<{by:number}>}>)=>({keep:keep(s),[UI]:<div>
  <button onClick={()=>s.add({by:1})}>Add</button>
  <button>{s.label}</button>
  <button aria-label={`Drop ${s.label}`}>Drop</button>
  <button><svg viewBox="0 0 1 1" /><span aria-hidden="true">+</span><b class="wide">Save</b></button>
  <cf-chip label="Milk" removable />
  <cf-chip removable><span>Rice</span></cf-chip>
  <div aria-hidden="true">{s.label === "More" && <button>Secret</button>}</div>
  <Inner text="x"/>
</div>}));
export default pattern((s:PatternState<State>)=>({n:s.n,add:add(s),[UI]:<div><button onClick={()=>add(s)({by:1})}>Here</button>{s.n < 1 ? <Card label="More" add={add(s)}/> : null}</div>}));"#;
    let hint = "`cf test` does not draw the parts of a page";
    for (steps, message) in [
        (
            r#"ada.presses(button("Here")),ada.lacks(button("Add"))"#,
            None,
        ),
        (
            r#"ada.lacks(button("Other")),ada.lacks(button("Secret")),ada.lacks(button("Delete"))"#,
            None,
        ),
        // The part computes this name. A person hears "Drop More".
        (r#"ada.lacks(button("Drop"))"#, None),
        (
            r#"ada.lacks(button("Save"))"#,
            Some("the part `Card` has one"),
        ),
        (
            r#"ada.lacks(button("Remove Milk"))"#,
            Some("the part `Card` has one"),
        ),
        (
            r#"ada.lacks(button("Remove Rice"))"#,
            Some("the part `Card` has one"),
        ),
        (
            r#"ada.lacks(button("Add"))"#,
            Some("the part `Card` has one"),
        ),
        (
            r#"ada.lacks(button("Deep"))"#,
            Some("the part `Inner` has one"),
        ),
        (
            r#"ada.sees(button("Add").count,0)"#,
            Some("the part `Card` has one"),
        ),
        (
            r#"ada.presses(button("Add"))"#,
            Some("the part `Card` has one"),
        ),
        (
            r#"ada.presses(button("More"))"#,
            Some("which can have it: Card, Inner"),
        ),
    ] {
        let test = format!(
            r#"import {{button,test}} from "@commonfabric/pattern-language/test";
import App from "./main.tsx";
export const parts=test("parts",t=>{{const ada=t.owner("Ada");const app=App({{}});return [{steps}];}});"#
        );
        let dir = scenario(app, &test);
        let failure = run(dir.path(), &["main.test.ts"], i32::from(message.is_some()));
        if let Some(message) = message {
            assert!(failure.contains(message), "{steps}: {failure}");
            assert!(failure.contains(hint), "{steps}: {failure}");
        }
    }
}

#[test]
fn rejects_inaccessible_ambiguous_or_missing_properties_and_consumed_drafts() {
    for (step, detail) in [
        (
            r#"ada.sees(control("cf-link-preview","").url,"x")"#,
            "ambiguous control",
        ),
        (
            r#"ada.sees(control("cf-empty-state","").message,"x")"#,
            "control not found",
        ),
        (
            r#"ada.sees(button("Status").title,"x")"#,
            "missing rendered property",
        ),
        (
            r#"ada.sees(button("Status").className,"empty")"#,
            "received \"full\"",
        ),
        (
            r#"ada.lacks(control("cf-link-preview",""))"#,
            "unexpected or ambiguous control",
        ),
        (r#"ada.presses(field("New item"))"#, "missing field message"),
        (
            r#"t.stranger("Eve").sees(button("Status").className,"full")"#,
            "read refused",
        ),
    ] {
        let test = OBSERVE.replace("  ];", &format!("  {step},\n  ];"));
        let dir = scenario(COMPOSER, &test);
        let failure = run(dir.path(), &["main.test.ts"], 1);
        assert!(failure.contains(detail), "{failure}");
    }
}

#[test]
fn a_message_cannot_supply_a_sibling_fields_payload() {
    let pattern = COMPOSER
        .replace("message:string", "title:string")
        .replace("{message}", "{title}")
        .replace("message.trim()", "title.trim()")
        .replace("<section>", r#"<section><input aria-label="title" />"#);
    let test = OBSERVE.replace(
        r#"ada.fills(field("New item")," Tea "),"#,
        r#"ada.fills(field("title"),"Coffee"), ada.fills(field("New item")," Tea "),"#,
    );
    let dir = scenario(&pattern, &test);
    let failure = run(dir.path(), &["main.test.ts"], 2);
    assert!(failure.contains("the event sends no title"), "{failure}");
}

#[test]
fn imports_shared_trusted_surfaces_but_keeps_the_test_bundle_closed() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("patterns");
    let test = root.join("examples/save");
    let shared = root.join("system/cfc/trusted-surfaces");
    fs::create_dir_all(&test).unwrap();
    fs::create_dir_all(&shared).unwrap();
    fs::write(test.join("main.test.ts"), TEST).unwrap();
    fs::write(shared.join("mod.ts"), "export * from './library.ts';").unwrap();
    fs::write(shared.join("library.ts"), "export const title='Save';").unwrap();
    let entry = test.join("main.tsx");
    let check = |path: &str, code| {
        fs::write(&entry, format!("export * from '{path}';\n{PATTERN}")).unwrap();
        let report: Value =
            serde_json::from_str(&run(&test, &["--json", "main.test.ts"], code)).unwrap();
        if code == 0 {
            assert_eq!(report["kind"], "Passed");
        } else {
            assert_eq!(report["diagnostics"][0]["rule"], "PLAN-3");
            let expected = if path == "../../../outside.ts" {
                "main.tsx"
            } else {
                path
            };
            assert_eq!(report["diagnostics"][0]["file"], expected);
        }
    };
    check("../../system/cfc/trusted-surfaces/mod.ts", 0);
    fs::write(dir.path().join("outside.ts"), "export const outside=1;").unwrap();
    fs::write(root.join("other.ts"), "export const other=1;").unwrap();
    check("../../../outside.ts", 2);
    check("../../other.ts", 2);
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(dir.path().join("outside.ts"), shared.join("outside.ts"))
            .unwrap();
        check("../../system/cfc/trusted-surfaces/outside.ts", 2);
    }
}

#[test]
fn a_fill_sends_the_component_event_and_then_the_native_one() {
    for tag in ["cf-input", "cf-textarea"] {
        let dir = scenario(
            &r#"import {
  type Default, handler, pattern, type PatternState, UI,
} from "@commonfabric/pattern-language";
type State = { draft: Default<string, "">; seen: Default<string, ""> };
const edit = handler<{ detail: { value: string } }, Pick<State, "draft">>(
  ({ detail }, s) => { s.draft = detail.value; },
);
const note = handler<void, State>((_, s) => { s.seen = s.seen + s.draft + ";"; });
export default pattern((s: PatternState<State>) => ({
  draft: s.draft,
  seen: s.seen,
  [UI]: <TAG aria-label="Draft" value={s.draft} onInput={note(s)} oncf-input={edit(s)} />,
}));"#
                .replace("TAG", tag),
            r#"import { field, test } from "@commonfabric/pattern-language/test";
import Notes from "./main.tsx";
export const fill = test("a fill sends both events", (t) => {
  const ada = t.owner("Ada");
  const notes = Notes({});
  return [
    ada.fills(field("Draft"), "Lime"),
    ada.sees(notes.draft, "Lime"),
    ada.sees(notes.seen, "Lime;"),
    ada.fills(field("Draft"), ""),
    ada.sees(notes.draft, ""),
    ada.sees(notes.seen, "Lime;;"),
  ];
});"#,
        );
        assert_eq!(
            run(dir.path(), &["main.test.ts"], 0),
            "seed 0\nPASS a fill sends both events\n",
            "{tag}"
        );
    }
}

#[test]
fn a_press_submits_the_paired_input_and_its_current_text() {
    let app = r#"import {pattern,handler,type PatternState,type TrustedActionWrite,type Default,UI} from "@commonfabric/pattern-language";
    type State={title:TrustedActionWrite<Default<string,"">,typeof save,"Save","Form">};
    const save=handler<{text:string},State>(({text},s)=>{s.title=text;});
    export default pattern((s:PatternState<State>)=>({title:s.title,[UI]:
        <cf-submit-input aria-label="Title" data-ui-pattern="Form" data-ui-event-integrity="Form" data-ui-action="Save" onSubmit={save(s)}/>
    }));"#;
    let test = r#"import {field,test} from "@commonfabric/pattern-language/test";
    import App from "./main.tsx";
    export const submits=test("press submits the staged field",t=>{
        const a=t.owner("Alice");const p=App({});
        return [a.fills(field("Title"),"First"),a.sees(p.title,""),a.presses(field("Title")),a.sees(p.title,"First")];
    });"#;
    for (input, expected) in [
        (app.to_owned(), "First"),
        (app.replace("text", "value"), "First"),
        (
            app.replace("{text:string}", "{detail:{value:string}}")
                .replace("({text},s)", "({detail},s)")
                .replace("s.title=text", "s.title=detail.value"),
            "First",
        ),
        (
            app.replace("{text:string}", "{text:string;value:string}")
                .replace("({text},s)", "({text,value},s)")
                .replace("s.title=text", "s.title=text+value"),
            "FirstFirst",
        ),
    ] {
        let dir = scenario(
            &input,
            &test.replace(r#"p.title,"First""#, &format!(r#"p.title,"{expected}""#)),
        );
        run(dir.path(), &["main.test.ts"], 0);
    }
}

#[test]
fn a_review_signs_only_the_selected_enabled_button_for_the_acting_principal() {
    let app = r#"import {pattern,handler,type PatternState,type Cfc,type CurrentPrincipal,type TrustedActionWriteWithIntegrity,type TrustedActionWrite,type Default,UI} from "@commonfabric/pattern-language";
    type State={amount:Default<number,1.25>,also:TrustedActionWrite<Default<string,"">, typeof save,"Save","Review">,
        title:Cfc<TrustedActionWriteWithIntegrity<Default<string,"">,typeof save,"Save","Review",["Review"]>,{ownerPrincipal:CurrentPrincipal}>};
    const save=handler<{},State>((_,s)=>{s.title="saved";s.also="copied";});
    export default pattern((s:PatternState<State>)=>({title:s.title,also:s.also,[UI]:<div data-ui-pattern="Review" data-ui-event-integrity="Review">
        <cf-button onClick={save(s)}>Plain</cf-button>
        <cf-button disabled data-ui-action="Save" onClick={save(s)}>Disabled</cf-button>
        <cf-button data-ui-action="Save" onClick={save(s)}>Other</cf-button>
        <p>{s.title} {s.amount}</p>
        <cf-button data-ui-action="Save" discloses={[s.title,s.amount]} onClick={save(s)}>Reviewed</cf-button>
    </div>}));"#;
    let test = r#"import {button,test} from "@commonfabric/pattern-language/test";
    import App from "./main.tsx";
    export const presses=test("only a matching review commits",t=>{
      const a=t.owner("Alice");const b=t.writer("Bob");const p=App({});
      return [
        a.presses(button("Plain")).refused("policy"),
        a.reviews(button("Plain"),"Save","Review",["Review"]).refused("evidence"),
        a.reviews(button("Disabled"),"Save","Review",["Review"]).refused("evidence"),
        a.reviews(button("Other"),"Other","Review",["Review"]).refused("evidence"),
        a.reviews(button("Reviewed"),"Save","Other",["Review"]).refused("evidence"),
        a.reviews(button("Reviewed"),"Save","Review",["Other"]).refused("evidence"),
        b.reviews(button("Reviewed"),"Save","Review",["Review"]).refused("policy"),
        a.sees(p.title,""),
        a.reviews(button("Reviewed"),"Save","Review",["Review"]),
        a.sees(p.title,"saved"),a.sees(p.also,"copied")
      ];
    });"#;
    let dir = scenario(app, test);
    run(dir.path(), &["main.test.ts"], 0);
    for (replacement, message) in [
        ("a.presses(button(\"Plain\"))", "refused policy"),
        (
            "a.presses(button(\"Missing\")).refused(\"policy\")",
            "control not found",
        ),
        (
            "a.presses(button(\"Plain\")).refused(\"evidence\")",
            "refused policy",
        ),
    ] {
        let bad = test.replace(
            r#"a.presses(button("Plain")).refused("policy")"#,
            replacement,
        );
        fs::write(dir.path().join("main.test.ts"), bad).unwrap();
        assert!(run(dir.path(), &["main.test.ts"], 1).contains(message));
    }
}

#[test]
fn projected_authorship_rejects_literal_and_unsigned_descendants() {
    let app = r#"import {pattern,handler,type PatternState,type Principal,type AuthoredByCurrentUser,type WriteAuthorizedBy,type Default,UI} from "@commonfabric/pattern-language";
    type State={alice:Principal;body:AuthoredByCurrentUser<WriteAuthorizedBy<Default<string,"">,typeof sign>>;copy:Default<string,"hello">};
    const sign=handler<void,State>((_,s)=>{s.body="hello";});
    export default pattern((s:PatternState<State>)=>({sign:sign(s),[UI]:
      <cf-cfc-authorship $value={s.body} author={s.alice} verifyTextIntegrity allowLiteralText={false}
        requiredTextIntegrity={{kind:"authored-by", subject:s.alice}}><span>{s.body}</span></cf-cfc-authorship>}));"#;
    let test = r#"import {test,control} from "@commonfabric/pattern-language/test";
    import Chat from "./main.tsx";
    export const claims=test("a name cannot certify text",t=>{
        const alice=t.owner("Alice");const chat=Chat({alice});
        return [
          alice.sees(control("cf-cfc-authorship","").authorshipState,"unknown"),
          alice.sends(chat.sign,undefined),
          alice.sees(control("cf-cfc-authorship","").authorshipState,"verified")
        ];
    });"#;
    for (child, state) in [
        ("{s.body}", "verified"),
        ("hello", "unverified"),
        ("{s.copy}", "unverified"),
    ] {
        let dir = scenario(
            &app.replace(">{s.body}<", &format!(">{child}<")),
            &test.replace("verified", state),
        );
        run(dir.path(), &["main.test.ts"], 0);
    }
    for (options, state) in [
        ("verifyTextIntegrity", "verified"),
        ("", "verified"),
        ("verifyTextIntegrity allowLiteralText", "verified"),
    ] {
        let source = app.replace("verifyTextIntegrity allowLiteralText={false}", options);
        let source = if options.contains("allowLiteralText") {
            source.replace(">{s.body}<", ">hello<")
        } else {
            source
        };
        let dir = scenario(&source, &test.replace("verified", state));
        run(dir.path(), &["main.test.ts"], 0);
    }
    let claim = r#"requiredTextIntegrity={{kind:"authored-by", subject:s.alice}}"#;
    for (options, state) in [("verifyTextIntegrity", "unverified"), ("", "verified")] {
        let source = app
            .replace("verifyTextIntegrity allowLiteralText={false}", options)
            .replace(claim, "");
        let dir = scenario(&source, &test.replace("verified", state));
        run(dir.path(), &["main.test.ts"], 0);
    }
}

#[test]
fn an_authorship_requirement_refuses_an_unsigned_write_and_rolls_back_the_batch() {
    let app = r#"import {pattern,handler,type Default,type PatternState,type Cfc,UI} from "@commonfabric/pattern-language";
    type State={
      marker:Default<string,"before">;
      verifiedMessage:Cfc<Default<string,"">,{integrity:readonly [{kind:"authored-by";subject:"alice"}]}>
    };
    const write=handler<void,State>((_,s)=>{s.marker="after";s.verifiedMessage="unsigned";});
    export default pattern((s:PatternState<State>)=>({write:write(s),marker:s.marker,[UI]:
      <cf-cfc-render-boundary maxConfidentiality={[]}><span>{s.marker}</span></cf-cfc-render-boundary>}));"#;
    let test = r#"import {test,control} from "@commonfabric/pattern-language/test";
    import Chat from "./main.tsx";
    export const claims=test("an integrity requirement cannot sign",t=>{
        const alice=t.owner("alice");const chat=Chat({});
        return [
          alice.sends(chat.write,undefined).refused("policy"),
          alice.sees(chat.marker,"before"),
          alice.sees(control("cf-cfc-render-boundary","").maxConfidentiality,[]),
          alice.sees(control("cf-cfc-render-boundary","").textContent,"before")
        ];
    });"#;
    let dir = scenario(app, test);
    run(dir.path(), &["main.test.ts"], 0);
}

#[test]
fn exchange_requires_the_imported_manifest_before_running_a_pattern() {
    let dir = scenario(
        r#"
        import {pattern, type PatternState, type PolicyOf, type Confidential, type Default} from "@commonfabric/pattern-language";
        import {rules as imported} from "./policy.ts";
        type State = { message: Confidential<Default<string,"private">, readonly [PolicyOf<typeof imported>]> };
        export default pattern((s: PatternState<State>) => ({message: s.message}));
    "#,
        r#"
        import { test } from "@commonfabric/pattern-language/test";
        import Message from "./main.tsx";
        export const read = test("protected message", (t) => {
            const ada = t.owner("Ada");
            const page = Message({});
            return [ada.sees(page.message, "private")];
        });
    "#,
    );
    let policy = r#"
        import { cfcPattern, exchangeRule, exchangeRules, THIS_POLICY, v } from "@commonfabric/pattern-language";
        export const release = exchangeRule({
            appliesTo: THIS_POLICY,
            pre: {integrity: [cfcPattern.hasRole(v("who"), THIS_POLICY.subject, "reader")]},
            post: {addAlternatives: [cfcPattern.user(v("who"))]}
        });
        export const rules = exchangeRules([release]);
    "#;
    fs::write(dir.path().join("policy.ts"), policy).unwrap();
    run(dir.path(), &["main.test.ts"], 0);
    for (source, rule, detail) in [
        (
            policy.replace("[release]", "[]"),
            "LANG-27",
            "empty exchange rule set",
        ),
        (
            policy.replace("[release]", "[release,release]"),
            "LANG-27",
            "local owner",
        ),
    ] {
        fs::write(dir.path().join("policy.ts"), source).unwrap();
        let report: Value = serde_json::from_str(&run(
            dir.path(),
            &["--json", "--store-dir", "kept", "main.test.ts"],
            2,
        ))
        .unwrap();
        assert_eq!(report["kind"], "CompileFailed");
        assert_eq!(report["diagnostics"][0]["rule"], rule, "{report}");
        assert!(
            report["diagnostics"][0]["message"]
                .as_str()
                .unwrap()
                .contains(detail)
        );
        assert!(report["tests"].as_array().unwrap().is_empty());
        assert!(!dir.path().join("kept").exists());
    }
}

#[test]
fn module_reader_can_display_but_cannot_publish_a_private_message() {
    let dir = scenario(
        r#"import {cfcPattern, Confidential, Default, exchangeRule, exchangeRules, handler,
        MaxConfidentiality, pattern, PatternState, PolicyOf, THIS_POLICY, v} from "@commonfabric/pattern-language";
        export const read=exchangeRule({appliesTo:THIS_POLICY,
            pre:{integrity:[cfcPattern.hasRole(v("who"),THIS_POLICY.subject,"reader")]},
            post:{addAlternatives:[cfcPattern.user(v("who"))]}});
        export const rules=exchangeRules([read]);
        type State={ message: Confidential<Default<string,"secret">,readonly [PolicyOf<typeof rules>]>,
            output: MaxConfidentiality<Default<string,"">,readonly []> };
        const publish=handler<void,State>((_,s)=>{ s.output=s.message; });
        export default pattern((s:PatternState<State>)=>({message:s.message,output:s.output,publish:publish(s)}));"#,
        r#"import {test} from "@commonfabric/pattern-language/test";
        import App from "./main.tsx";
        export const read=test("reader",(t)=>{
            const alice=t.owner("Alice"); const bob=t.reader("Bob"); const page=App({});
            return [bob.sees(page.message,"secret"),alice.sends(page.publish,undefined).refused("policy"),bob.sees(page.output,"")];
        });"#,
    );
    assert!(run(dir.path(), &["main.test.ts"], 0).contains("PASS reader"));
}

#[test]
fn a_principal_binding_cannot_replace_a_transformation_clause() {
    let dir = scenario(
        r#"import {Confidential, CurrentPrincipal, Default, exchangeRule, exchangeRules,
            pattern, PatternState, PolicyOf, THIS_POLICY} from "@commonfabric/pattern-language";
        export function count(value:string):string { return value + "!"; }
        export const release = exchangeRule({
            appliesTo: THIS_POLICY,
            pre: {integrity:[{type:"https://commonfabric.org/cfc/atom/TransformedBy",
                identity:{kind:"verified",moduleIdentity:THIS_POLICY.moduleIdentity,symbol:"count"}}]},
            post: {dropClause:true}
        });
        export const rules = exchangeRules([release]);
        type State={message:Confidential<Default<string,"private">,readonly [
            {type:"https://commonfabric.org/cfc/atom/User";subject:CurrentPrincipal},
            PolicyOf<typeof rules>
        ]>};
        export default pattern((s:PatternState<State>)=>({message:s.message,result:count(s.message)}));"#,
        r#"import {test} from "@commonfabric/pattern-language/test";
        import App from "./main.tsx";
        export const raw=test("raw",t=>{
            const owner=t.owner("Ada"); const page=App({});
            return [owner.sees(page.message,"private")];
        });
        export const unendorsed=test("unendorsed",t=>{
            const owner=t.owner("Ada"); const page=App({});
            return [owner.sees(page.result,"private!")];
        });"#,
    );
    let report: Value =
        serde_json::from_str(&run(dir.path(), &["--json", "main.test.ts"], 1)).unwrap();
    let tests = report["tests"].as_array().unwrap();
    assert_eq!(tests.len(), 2);
    for test in tests {
        assert_eq!(test["failure"]["detail"], "query refused: Refused");
    }
}

#[test]
fn a_public_input_does_not_bypass_an_exported_module_policy() {
    let dir = scenario(
        r#"import {Confidential, Default, exchangeRule, exchangeRules, pattern,
            PolicyOf, THIS_POLICY} from "@commonfabric/pattern-language";
        export function count(value:string):string {return value+"!";}
        export const release = exchangeRule({
            appliesTo: THIS_POLICY,
            pre: {integrity:[{type:"https://commonfabric.org/cfc/atom/TransformedBy",
                identity:{kind:"verified",moduleIdentity:THIS_POLICY.moduleIdentity,symbol:"count"}}]},
            post: {dropClause:true}
        });
        export const rules=exchangeRules([release]);
        type State={message:Default<string,"private">};
        type Out={message:Confidential<string,readonly [PolicyOf<typeof rules>]>};
        export default pattern<State,Out>(s=>({message:s.message}));"#,
        r#"import {test} from "@commonfabric/pattern-language/test";
        import App from "./main.tsx";
        export const read=test("export floor",t=>{
            const owner=t.owner("Ada"); const reader=t.reader("Bob"); const page=App({});
            return [reader.sees(page.message,"private")];
        });"#,
    );
    let report: Value =
        serde_json::from_str(&run(dir.path(), &["--json", "main.test.ts"], 1)).unwrap();
    assert_eq!(
        report["tests"][0]["failure"]["detail"],
        "query refused: Refused"
    );
}

#[test]
fn t_lang_3_reaction_handler_and_optional_view() {
    let dir = scenario(
        r#"
        import {pattern, handler, type PatternState, type Default} from "@commonfabric/pattern-language";
        type S={ value:Default<number,0>; emoji:Default<boolean,false>; valid:Default<boolean,false> };
        const react=handler<{text:string; n:number},S>(({text,n},s)=>{
            s.emoji=/^\p{RGI_Emoji}$/v.test(text);
            const next=n/2;
            s.valid=Number.isFinite(next) && Number.isSafeInteger(next) && Number.isInteger(next) && !Number.isNaN(next);
            s.value=n;
        });
        export default pattern((s:PatternState<S>)=>({
            react:react(s),emoji:s.emoji,valid:s.valid,
            finite:Number.isFinite([s.value].at(1)), nan:Number.isNaN([s.value].at(1))
        }));
    "#,
        r#"
        import {test} from "@commonfabric/pattern-language/test";
        import App from "./main.tsx";
        export const reactions=test("one emoji",(t)=>{
            const ada=t.owner("ada");
            const app=App({});
            return [
                ada.sends(app.react,{text:"👨‍👩‍👧‍👦",n:2}),
                ada.sees(app.emoji,true),ada.sees(app.valid,true),
                ada.sees(app.finite,false),ada.sees(app.nan,false),
                ada.sends(app.react,{text:"😀😀",n:3}),
                ada.sees(app.emoji,false),ada.sees(app.valid,false)
            ];
        });
    "#,
    );
    assert!(run(dir.path(), &["main.test.ts"], 0).contains("PASS one emoji"));
}

#[test]
fn fabrifile_keeps_reference_identity_across_batches_and_removals() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../patterns/system/fabrifile");
    let report: Value = serde_json::from_str(&run(&dir, &["--json", "main.test.ts"], 0)).unwrap();
    let tests = report["tests"].as_array().unwrap();
    assert_eq!(tests.len(), 3);
    assert!(tests.iter().all(|test| test["passed"] == true));
}

#[test]
fn file_handlers_observe_byte_length_media_type_and_reference_equality() {
    let dir = scenario(
        r#"import { pattern, handler, type PatternState, type BlobRef, type Default } from "@commonfabric/pattern-language";
type State = {
    equal: Default<boolean, false>;
    type: Default<string, "">;
    size: Default<number, 0>;
    files: Default<BlobRef[], []>;
};
const store = handler<{ first: BlobRef, second: BlobRef }, State>(({ first, second }, s) => {
    s.equal = first === second;
    s.type = first.type;
    s.size = first.size;
    s.files = [first, second];
});
export default pattern((s: PatternState<State>) => ({
    files: s.files, store: store(s), equal: s.equal, media: s.type, size: s.size,
}));"#,
        r#"import { test, mockFile } from "@commonfabric/pattern-language/test";
import App from "./main.tsx";
export const refs = test("file metadata and equality", t => {
    const owner = t.owner("Ada");
    const entry = App({});
    return [
        owner.sends(entry.store, { first: mockFile("text/plain", "café"), second: mockFile("text/plain", "café") }),
        owner.sees(entry.equal, true),
        owner.sees(entry.media, "text/plain"),
        owner.sees(entry.size, 5),
        owner.sees(entry.files, [mockFile("text/plain", "café"), mockFile("text/plain", "café")]),
        owner.sends(entry.store, { first: mockFile("text/plain", "A"), second: mockFile("text/plain", "B") }),
        owner.sees(entry.equal, false),
    ];
});"#,
    );
    run(dir.path(), &["main.test.ts"], 0);
}

#[test]
fn t_lang_25_read_the_author_after_a_label_only_change() {
    let dir = scenario(
        r#"import {handler, pattern, principalOf, type AuthoredByCurrentUser, type WriteAuthorizedBy, type PatternState} from "@commonfabric/pattern-language";
type State = { message: WriteAuthorizedBy<AuthoredByCurrentUser<string>,typeof write> };
const write = handler<{body:string},State>(({body},s)=>{ s.message = body; });
export default pattern((s:PatternState<State>, {viewer})=>({
  write: write(s), mine: principalOf(s.message,"authored-by") === viewer,
}));"#,
        r#"import {test} from "@commonfabric/pattern-language/test";
import Room from "./main.tsx";
export const authors = test("message author", t=>{
  const a = t.owner("Ada");
  const b = t.writer("Ben");
  const room = Room({message:""});
  return [a.sends(room.write,{body:"same"}), a.sees(room.mine,true), b.sees(room.mine,false),
    b.sends(room.write,{body:"same"}), a.sees(room.mine,false), b.sees(room.mine,true)];
});"#,
    );
    assert_eq!(
        run(dir.path(), &["main.test.ts"], 0),
        "seed 0\nPASS message author\n"
    );
}

#[test]
fn t_lang_26_and_t_share_13_personalize_the_view_and_enforce_the_verb() {
    let dir = scenario(
        r#"import { type Default, handler, myRole, pattern, type PatternState, type RequiresOwner } from "@commonfabric/pattern-language";
type Room = { title: Default<string, "Old"> };
const rename = handler<RequiresOwner<{ title: string }>, Room>(({ title }, s) => { s.title = title; });
export default pattern((s: PatternState<Room>) => ({ role: myRole(), rename: rename(s), title: s.title }));"#,
        r#"import { test } from "@commonfabric/pattern-language/test";
import Room from "./main.tsx";
export const membership = test("room roles", t => {
  const owner = t.owner("Ada");
  const writer = t.writer("Ben");
  const room = Room({});
  return [
    owner.sees(room.role, "owner"),
    writer.sees(room.role, "writer"),
    writer.sends(room.rename, { title: "Wrong" }).refused("role"),
    owner.sees(room.title, "Old"),
    owner.sends(room.rename, { title: "New" }),
    writer.sees(room.title, "New"),
  ];
});"#,
    );
    assert_eq!(
        run(dir.path(), &["main.test.ts"], 0),
        "seed 0\nPASS room roles\n"
    );
}

#[test]
fn members_reads_the_grants_for_distinct_test_principals() {
    let pattern = r#"import {members, pattern, type PatternState} from "@commonfabric/pattern-language";
        export default pattern((s: PatternState<{}>) => ({
            roles: members().map(m => m.role), count: members().length
        }));"#;
    let test = r#"import {test} from "@commonfabric/pattern-language/test";
        import Room from "./main.tsx";
        export const roster = test("roster", t => {
            const owner = t.owner("Ada");
            const writer = t.writer("Ben");
            const reader = t.reader("Cat");
            const again = reader.session("second");
            const stranger = t.stranger("Dan");
            const room = Room({});
            return [
                owner.sees(room.count, 3),
                writer.sees(room.roles, ["owner", "writer", "reader"]),
                reader.sees(room.count, 3),
                again.sees(room.count, 3),
            ];
        });"#;
    let dir = scenario(pattern, test);
    assert!(run(dir.path(), &["main.test.ts"], 0).contains("PASS roster"));
    let denied = test.replace("again.sees(room.count, 3)", "stranger.sees(room.count, 3)");
    let dir = scenario(pattern, &denied);
    let failure = run(dir.path(), &["main.test.ts"], 1);
    assert!(
        failure.contains("stranger.sees(room.count, 3)\nread refused: not-found"),
        "{failure}"
    );
}

#[test]
fn handler_creates_a_linked_child_with_its_inputs() {
    use commonfabric_core_ir::identity::Id;
    use commonfabric_core_store::{instances::Source, schema::Value as Stored, space::AdminChange};

    let dir = scenario(
        r#"import {
            handler, isUnavailable, members, pattern, UI, type JSX, type Confidential,
            type Default, type PerUser, type InstanceRef, type PatternState
        } from "@commonfabric/pattern-language";
        type Private<T> = Confidential<T, readonly [{
            type: "https://commonfabric.org/cfc/atom/User"; subject: "alice"
        }]>;
        interface Card {preference: string; title: string; people: number; draft: string}
        type NoteState = {
            title: string;
            preference: PerUser<Default<string, "Fresh">>;
            secret: Private<Default<string, "secret">>;
        };
        export const Note = pattern((s: PatternState<NoteState>): {
            title: string; preference: string; people: number; draft: Private<string>; [UI]: JSX.Element;
        } => ({
            title: s.title, preference: s.preference, people: members().length,
            draft: s.secret, [UI]: <p>{s.title}</p>
        }));
        type State = {cards: Default<{item: InstanceRef<Card>}[], []>};
        const add = handler<{title: string}, State>(({title}, s) => {
            const item: InstanceRef<Card> = Note({title});
            s.cards.push({item});
            if (title === "") throw new Error("Title required");
        });
        export default pattern((s: PatternState<State>) => ({
            add: add(s), count: s.cards.length, titles: s.cards.map(c => c.item.title),
            preferences: s.cards.map(c => c.item.preference), sizes: s.cards.map(c => c.item.people),
            drafts: s.cards.map(c => isUnavailable(c.item.draft) ? "hidden" : c.item.draft)
        }));"#,
        r#"import {test} from "@commonfabric/pattern-language/test";
        import Board from "./main.tsx";
        export const create = test("create", t => {
            const owner = t.owner("Ada");
            const reader = t.reader("Ben");
            const board = Board({});
            return [
                owner.sends(board.add, {title: ""}).refused("handler"),
                owner.sees(board.count, 0),
                owner.sends(board.add, {title: "One"}),
                owner.sees(board.count, 1),
                reader.sees(board.titles, ["One"]),
                reader.sees(board.preferences, ["Fresh"]),
                reader.sees(board.sizes, [2]),
                reader.sees(board.drafts, ["hidden"])
            ];
        });"#,
    );
    let output = run(
        dir.path(),
        &["--json", "--store-dir", "kept", "main.test.ts"],
        0,
    );
    let report: Value = serde_json::from_str(&output).unwrap();
    let store = Store::open(Path::new(report["tests"][0]["store"].as_str().unwrap())).unwrap();
    let children = store
        .admin_changes(0)
        .unwrap()
        .into_iter()
        .filter_map(|(_, _, change)| {
            if let AdminChange::Instantiate { id, .. } = change {
                Some(Id::from_bytes(id))
            } else {
                None
            }
        })
        .collect::<Vec<_>>();
    assert_eq!(children.len(), 1);
    store
        .read(|snapshot| {
            let child = snapshot.instance(children[0])?.unwrap();
            let bindings = snapshot.bindings(child.id)?;
            assert_eq!(bindings.len(), 1);
            let Source::Value(title) = &bindings.values().next().unwrap().source else {
                panic!()
            };
            assert_eq!(title.value, Stored::text(&"One".into()));
            Ok(())
        })
        .unwrap();
}

#[test]
fn a_failed_value_of_a_child_leaves_the_rest_of_the_view() {
    let dir = scenario(
        r#"import {handler, isUnavailable, pattern, UI, type JSX, type Default, type InstanceRef, type PatternState} from "@commonfabric/pattern-language";
interface Order {name: string; price: number}
type OrderState = {name: string; loaves: number};
const priced = (loaves: number): number => {
  if (loaves < 0) throw new Error("negative");
  return loaves * 3;
};
export const Bread = pattern((s: PatternState<OrderState>): {name: string; price: number; [UI]: JSX.Element} => ({
  name: s.name, price: priced(s.loaves), [UI]: <p>{s.name}</p>,
}));
type State = {orders: Default<{item: InstanceRef<Order>}[], []>};
const add = handler<OrderState, State>(({name, loaves}, s) => {
  const item: InstanceRef<Order> = Bread({name, loaves});
  s.orders.push({item});
});
export default pattern((s: PatternState<State>) => ({
  add: add(s), names: s.orders.map((o) => o.item.name),
  prices: s.orders.map((o) => isUnavailable(o.item.price) ? "?" : `${o.item.price}`),
  [UI]: <main>
    <p role="status" aria-label="Count">{s.orders.length}</p>
    <ul>{s.orders.map((o) => <li>
      <b role="status" aria-label={`Name ${o.item.name}`}>{o.item.name}</b>
      <i role="status" aria-label={`Price ${o.item.name}`}>{o.item.price}</i>
    </li>)}</ul>
  </main>,
}));"#,
        r#"import { control, test } from "@commonfabric/pattern-language/test";
import P from "./main.tsx";
export const guarded = test("guarded", (t) => { const a = t.owner("Ada"); const p = P({}); return [
  a.sends(p.add, { name: "Rye", loaves: 2 }), a.sends(p.add, { name: "Oat", loaves: -1 }),
  a.sees(p.names, ["Rye", "Oat"]), a.sees(p.prices, ["6", "?"]) ]; });
export const plain = test("plain", (t) => { const a = t.owner("Ada"); const p = P({}); return [
  a.sends(p.add, { name: "Rye", loaves: 2 }), a.sends(p.add, { name: "Oat", loaves: -1 }),
  a.sees(control("status", "Count").textContent, "2"),
  a.sees(control("status", "Price Rye").textContent, "6"),
  a.sees(control("status", "Name Oat").textContent, "Oat"),
  a.sees(control("status", "Price Oat").textContent, "") ]; });"#,
    );
    run(dir.path(), &["main.test.ts"], 0);
}

#[test]
fn a_failed_value_of_a_child_given_as_an_input_leaves_the_rest_of_the_view() {
    let dir = scenario(
        r#"import {isUnavailable, pattern, UI, type InstanceRef, type PatternState} from "@commonfabric/pattern-language";
type Priced = { name: string; price: number };
export const Middle = pattern((s: PatternState<{ card: InstanceRef<Priced> }>) => ({
  title: s.card.name, twice: s.card.price * 2,
  [UI]: <main>
    <p role="status" aria-label="Name">{s.card.name}</p>
    <p role="status" aria-label="Price">{s.card.price}</p>
    <p role="status" aria-label="Guarded">{isUnavailable(s.card.price) ? "?" : `${s.card.price}`}</p>
    <p role="status" aria-label="Twice">{s.card.price * 2}</p>
  </main>,
}));
type Doubled = { title: string; twice: number };"#,
        r#"import { control, test } from "@commonfabric/pattern-language/test";
import { Bread } from "./bread.tsx";
import { Bare } from "./bare.tsx";
import { Middle } from "./main.tsx";
import { Rows } from "./rows.tsx";
export const direct = test("a direct child", (t) => {
  const a = t.owner("Ada");
  const card = Bread({ name: "Rye", loaves: 2 });
  const p = Middle({ card });
  return [
    a.sees(control("status", "Price", p).textContent, "6"), a.sees(control("status", "Guarded", p).textContent, "6"),
    a.sees(p.twice, 12), a.sends(card.change, { loaves: -1 }),
    a.sees(control("status", "Name", p).textContent, "Rye"), a.sees(p.title, "Rye"),
    a.sees(control("status", "Price", p).textContent, ""), a.sees(control("status", "Twice", p).textContent, ""),
    a.sees(control("status", "Guarded", p).textContent, "?"),
  ];
});
export const bare = test("a child that nothing guards", (t) => {
  const a = t.owner("Ada");
  const card = Bread({ name: "Rye", loaves: -1 });
  const p = Bare({ card });
  return [
    a.sees(control("status", "Name", p).textContent, "Rye"), a.sees(control("status", "Price", p).textContent, ""),
  ];
});
export const rows = test("a record", (t) => {
  const a = t.owner("Ada");
  const p = Rows({ orders: [{ name: "Rye", loaves: 2 }, { name: "Oat", loaves: -1 }] });
  return [
    a.sees(control("status", "Whole Rye", p).textContent, "Rye"), a.sees(control("status", "Part Rye", p).textContent, "6"),
    a.sees(control("status", "Whole Oat", p).textContent, "bad"), a.sees(control("status", "Part Oat", p).textContent, ""),
  ];
});"#,
    );
    let bread = r#"import {handler, pattern, type PatternState} from "@commonfabric/pattern-language";
type Order = { name: string; loaves: number };
const priced = (loaves: number): number => {
  if (loaves < 0) throw new Error("negative");
  return loaves * 3;
};
const change = handler<{ loaves: number }, Order>(({ loaves }, s) => { s.loaves = loaves; });
export const Bread = pattern((s: PatternState<Order>) => ({
  name: s.name, price: priced(s.loaves), change: change(s),
}));"#;
    fs::write(dir.path().join("bread.tsx"), bread).unwrap();
    let rows = r#"import {isUnavailable, pattern, UI, type Default, type PatternState} from "@commonfabric/pattern-language";
type Order = { name: string; loaves: number };
const priced = (loaves: number): number => {
  if (loaves < 0) throw new Error("negative");
  return loaves * 3;
};
export const Rows = pattern((s: PatternState<{ orders: Default<Order[], []> }>) => {
  const rows = s.orders.map((o) => ({ name: o.name, cost: priced(o.loaves) }));
  return { [UI]: <ul>{rows.map((r) => <li>
    <b role="status" aria-label={`Whole ${r.name}`}>{isUnavailable(r) ? "bad" : r.name}</b>
    <b role="status" aria-label={`Part ${r.name}`}>{r.cost}</b>
  </li>)}</ul> };
});"#;
    fs::write(dir.path().join("rows.tsx"), rows).unwrap();
    let bare = r#"import {pattern, UI, type InstanceRef, type PatternState} from "@commonfabric/pattern-language";
type Priced = { name: string; price: number };
export const Bare = pattern((s: PatternState<{ card: InstanceRef<Priced> }>) => ({
  [UI]: <main>
    <p role="status" aria-label="Name">{s.card.name}</p>
    <p role="status" aria-label="Price">{s.card.price}</p>
  </main>,
}));"#;
    fs::write(dir.path().join("bare.tsx"), bare).unwrap();
    run(dir.path(), &["main.test.ts"], 0);
}

#[test]
fn a_rule_does_not_run_on_a_value_of_which_a_part_failed() {
    let dir = scenario(
        r#"import {handler, once, pattern, type Default, type InstanceRef, type PatternState} from "@commonfabric/pattern-language";
type Card = { row: { title: string; phase: "draft" | "sent" } };
type State = { cards: { card: InstanceRef<Card> }[]; log: Default<{ by: string }[], []> };
const note = handler<{ by: string }, State>(({ by }, s) => { s.log.push({ by }); });
export default pattern((s: PatternState<State>) => {
  const send = note(s);
  return {
    send, log: s.log.map((l) => l.by),
    sent: s.cards.map((c) => once(send, c.card.row.phase !== "draft" ? { by: "rule" } : undefined)),
  };
});"#,
        r#"import { test, wait } from "@commonfabric/pattern-language/test";
import { Card } from "./card.tsx";
import App from "./main.tsx";
export const fine = test("fine", (t) => {
  const a = t.owner("Ada"); const card = Card({ text: "old" }); const p = App({ cards: [{ card }] });
  return [a.sends(p.send, { by: "me" }), wait({ hours: 1 }), a.sees(p.log, ["me", "rule"])];
});
export const failed = test("failed", (t) => {
  const a = t.owner("Ada"); const card = Card({ text: "" }); const p = App({ cards: [{ card }] });
  return [a.sends(p.send, { by: "me" }), wait({ hours: 1 }), a.sees(p.log, ["me"])];
});"#,
    );
    let card = r#"import {pattern, type PatternState} from "@commonfabric/pattern-language";
const good = (text: string): boolean => {
  if (text === "") throw new Error("empty");
  return text !== "new";
};
export const Card = pattern((s: PatternState<{ text: string }>) => ({
  row: { title: "card", phase: good(s.text) ? "sent" as const : "draft" as const },
}));"#;
    fs::write(dir.path().join("card.tsx"), card).unwrap();
    let report = run(dir.path(), &["main.test.ts"], 1);
    assert!(report.contains("PASS fine"), "{report}");
    let refused = "`once(send)` could not run because it could not compute a value that it needs";
    assert!(report.contains(refused), "{report}");
}

#[test]
fn loom_reads_applied_note_and_profile_instances_as_the_caller() {
    let dir = scenario(
        include_str!("../../../../patterns/system/loom/main.tsx"),
        r#"import { test } from "@commonfabric/pattern-language/test";
import { Loom } from "./main.tsx";
import { Note } from "./note.tsx";
import { Profile } from "./profile.tsx";
export const refs = test("instance arguments", t => {
    const ada = t.owner("Ada");
    const ben = t.writer("Ben");
    const eve = t.stranger("Eve");
    const sender = t.sender("Sender");
    const note = Note({title:"Reading"});
    const profile = Profile({});
    const loom = Loom({});
    return [
        ada.sends(profile.publish, {name:"Ada Lovelace"}),
        sender.sends(loom.join, {displayName:"Sender", profile}).refused("not-found"),
        ada.sends(loom.addPanel, {label:"Profile", piece:profile}),
        eve.sends(loom.addPanel, {label:"Denied", piece:note}).refused("not-found"),
        ben.sends(loom.addPanel, {label:"Book", piece:note}),
        ada.sees(loom.panels, [{label:"Profile", open:true}, {label:"Book", open:true}]),
        ben.sends(loom.join, {displayName:"Ben", profile}).refused("handler"),
        ada.sends(loom.join, {displayName:"A.", profile}),
        ben.sees(loom.roster, rows => rows.some(row => row.name === "Ada Lovelace")),
    ];
});"#,
    );
    fs::write(
        dir.path().join("note.tsx"),
        include_str!("../../../../patterns/system/loom/note.tsx"),
    )
    .unwrap();
    fs::write(
        dir.path().join("profile.tsx"),
        include_str!("fixtures/instance-refs/profile.tsx"),
    )
    .unwrap();
    assert!(run(dir.path(), &["main.test.ts"], 0).contains("PASS instance arguments"));
}

#[test]
fn inactive_scalar_columns_do_not_require_staff_clearance() {
    let main = r#"import {type Confidential, type Default, myRole, pattern, type PatternState,
  type Principal, type UserRole, UI} from "@commonfabric/pattern-language";
type Staff = readonly [UserRole<"staff">];
type State = {
  staff: Principal[];
  status: Default<string, "Open">;
  note: Confidential<Default<string, "Draft">, Staff>;
  reviewer?: Confidential<string, Staff>;
  rank: Confidential<Default<number, 7>, Staff>;
};
export default pattern((s: PatternState<State>) => {
  const editor = myRole() === "writer";
  const note = s.note;
  return { [UI]: <main>
    <div role="group" aria-label="Status">{s.status}</div>
    {editor && <section>
      <input aria-label="Note" value={s.note}/>
      <p role="group" aria-label="Reviewer">{s.reviewer}</p>
      {s.status === "Open" && <p role="group" aria-label="Preview">{note}</p>}
    </section>}
    {!editor ? <p>Welcome</p> : <p role="group" aria-label="Rank">{s.rank}</p>}
  </main> };
});"#;
    let test = r#"import {control, field, test} from "@commonfabric/pattern-language/test";
import Board from "./main.tsx";
export const status = test("staff editor", t => {
  const owner = t.owner("Founder");
  const sam = t.writer("Sam");
  const lin = t.reader("Lin");
  const board = Board({staff: [sam], reviewer: "Jules"});
  return [
    lin.sees(control("group", "Status").textContent, "Open"),
    lin.lacks(field("Note")),
    lin.lacks(control("group", "Reviewer")),
    lin.lacks(control("group", "Rank")),
    owner.sees(control("group", "Status").textContent, "Open"),
    owner.lacks(field("Note")),
    sam.sees(field("Note").value, "Draft"),
    sam.sees(control("group", "Reviewer").textContent, "Jules"),
    sam.sees(control("group", "Preview").textContent, "Draft"),
    sam.sees(control("group", "Rank").textContent, "7"),
  ];
});"#;
    let dir = scenario(main, test);
    run(dir.path(), &["main.test.ts"], 0);

    let absent = test
        .replace(r#", reviewer: "Jules""#, "")
        .replace("Jules", "");
    let dir = scenario(main, &absent);
    run(dir.path(), &["main.test.ts"], 0);

    // An active private column and a private selector each require clearance.
    for condition in [r#"myRole() === "reader""#, r#"s.note === "Closed""#] {
        let source = main.replace(r#"myRole() === "writer""#, condition);
        let dir = scenario(&source, test);
        let report: Value =
            serde_json::from_str(&run(dir.path(), &["--json", "main.test.ts"], 1)).unwrap();
        let failure = &report["tests"][0]["failure"];
        assert_eq!(failure["detail"], "projection refused: Refused", "{report}");
    }
}

#[test]
fn user_roles_limit_reads_to_the_bound_principal_or_roster() {
    let dir = scenario(
        r#"import { Confidential, pattern, PatternState, Principal, UserRole } from "@commonfabric/pattern-language";
type State = {
  recipient: Principal;
  team: Principal[];
  note: Confidential<string, readonly [UserRole<"recipient">]>;
  announcement: Confidential<string, readonly [UserRole<"team">]>;
};
export default pattern((s: PatternState<State>) => ({
  note: s.note, announcement: s.announcement
}));"#,
        r#"import { test } from "@commonfabric/pattern-language/test";
import Inbox from "./main.tsx";
export const access = test("only the recipient reads the note", t => {
  const ada = t.owner("Ada");
  const ben = t.reader("Ben");
  const inbox = Inbox({ recipient: ben, team: [ada, ben], note: "hello", announcement: "news" });
  return [
    ben.sees(inbox.note, "hello"),
    ada.sees(inbox.announcement, "news"),
    ben.sees(inbox.announcement, "news"),
    ada.sees(inbox.note, "hello"),
  ];
});
export const team = test("only the roster reads the announcement", t => {
  const ada = t.owner("Ada");
  const ben = t.reader("Ben");
  const cam = t.reader("Cam");
  const inbox = Inbox({ recipient: cam, team: [ada, ben], note: "hello", announcement: "news" });
  return [
    cam.sees(inbox.note, "hello"),
    cam.sees(inbox.announcement, "news"),
  ];
});"#,
    );
    let report: Value =
        serde_json::from_str(&run(dir.path(), &["--json", "main.test.ts"], 1)).unwrap();
    let tests = report["tests"].as_array().unwrap();
    assert_eq!(tests.len(), 2);
    for (test, denied) in tests.iter().zip([
        r#"ada.sees(inbox.note, "hello")"#,
        r#"cam.sees(inbox.announcement, "news")"#,
    ]) {
        assert_eq!(test["failure"]["step"], denied, "{report}");
        assert_eq!(test["failure"]["detail"], "query refused: Refused");
    }
}

#[test]
fn private_presence_must_flow_to_every_reader_in_the_room() {
    let dir = scenario(
        r#"import { Confidential, CurrentPrincipal, handler, pattern, PatternState, Presence, present, UI } from "@commonfabric/pattern-language";
type Private = readonly [
  { type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal },
  { type: "https://commonfabric.org/cfc/atom/DisplayableToUser"; subject: CurrentPrincipal }
];
type State = { status: Presence<Confidential<string, Private>> };
const publish = handler<void, State>((_, s) => { s.status = "Busy"; });
export default pattern((s: PatternState<State>) => ({
  [UI]: <div>
    <button onClick={publish(s)}>Publish</button>
    {present(s.status).map(entry => <p>{entry.value}</p>)}
  </div>
}));"#,
        r#"import { button, control, test } from "@commonfabric/pattern-language/test";
import Status from "./main.tsx";
export const access = test("private presence", t => {
  const ada = t.owner("Ada");
  const tab = ada.session("Other tab");
  const ben = t.reader("Ben");
  const app = Status({});
  return [
    ada.presses(button("Publish")),
    tab.sees(control("p", "").textContent, "Busy"),
    ben.sees(control("p", "").count, 0),
    tab.sees(control("p", "").count, 0),
    ada.presses(button("Publish")),
    tab.sees(control("p", "").count, 0),
    ada.sees(control("p", "").textContent, "Busy"),
  ];
});"#,
    );
    run(dir.path(), &["main.test.ts"], 0);
}

#[test]
fn user_role_revokes_a_reader_on_commit() {
    let dir = scenario(
        r#"import { Confidential, handler, pattern, PatternState, Principal, UserRole } from "@commonfabric/pattern-language";
type State = {
  recipient: Principal;
  next: Principal;
  note: Confidential<string, readonly [UserRole<"recipient">]>;
};
const transfer = handler<void, State>((_, s) => { s.recipient = s.next; });
export default pattern((s: PatternState<State>) => ({
  note: s.note, transfer: transfer(s)
}));"#,
        r#"import { test } from "@commonfabric/pattern-language/test";
import Inbox from "./main.tsx";
export const access = test("transfer the note", t => {
  const ada = t.owner("Ada");
  const ben = t.reader("Ben");
  const inbox = Inbox({ recipient: ben, next: ada, note: "hello" });
  return [
    ben.sees(inbox.note, "hello"),
    ada.sends(inbox.transfer, undefined),
    ada.sees(inbox.note, "hello"),
    ben.sees(inbox.note, "hello"),
  ];
});"#,
    );
    let report: Value =
        serde_json::from_str(&run(dir.path(), &["--json", "main.test.ts"], 1)).unwrap();
    let failure = &report["tests"][0]["failure"];
    assert_eq!(failure["line"], 11, "{report}");
    assert_eq!(
        failure["step"], r#"ben.sees(inbox.note, "hello")"#,
        "{report}"
    );
    assert_eq!(failure["detail"], "query refused: Refused");
}

#[test]
fn presence_defaults_publish_once_per_session_on_first_read() {
    let dir = scenario(
        r#"import { Default, handler, pattern, PatternState, Presence, present, UI } from "@commonfabric/pattern-language";
type State = { status: Presence<Default<string, "online">> };
const clear = handler<void, State>((_, s) => { s.status = undefined; });
export default pattern((s: PatternState<State>) => ({
  [UI]: <div>
    <button onClick={clear(s)}>Clear</button>
    {present(s.status).map(entry => <p>{entry.value}</p>)}
  </div>
}));"#,
        r#"import { button, control, test } from "@commonfabric/pattern-language/test";
import Status from "./main.tsx";
export const access = test("session defaults", t => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const app = Status({});
  return [
    ada.sees(control("p", "").all.textContent, ["online"]),
    ben.sees(control("p", "").all.textContent, ["online", "online"]),
    ada.sees(control("p", "").all.textContent, ["online", "online"]),
    ada.presses(button("Clear")),
    ada.sees(control("p", "").all.textContent, ["online"]),
    ben.sees(control("p", "").all.textContent, ["online"]),
  ];
});"#,
    );
    run(dir.path(), &["main.test.ts"], 0);
}

#[test]
fn presence_withholds_a_publication_without_the_required_integrity() {
    let dir = scenario(
        r#"import { Default, pattern, PatternState, Presence, present, RequiresIntegrity, UI } from "@commonfabric/pattern-language";
type State = { status: Presence<RequiresIntegrity<Default<string, "Busy">, ["Reviewed"]>> };
export default pattern((s: PatternState<State>) => ({
  [UI]: <div>
    {present(s.status).map(entry => <p>{entry.value}</p>)}
  </div>
}));"#,
        r#"import { control, test } from "@commonfabric/pattern-language/test";
import Status from "./main.tsx";
export const access = test("publisher integrity", t => {
  const ada = t.owner("Ada");
  const ben = t.reader("Ben");
  const app = Status({});
  return [
    ada.sees(control("p", "").textContent, "Busy"),
    ben.sees(control("p", "").all.textContent, ["Busy"]),
  ];
});"#,
    );
    run(dir.path(), &["main.test.ts"], 0);
}

#[test]
fn roster_changes_recheck_live_presence_grants() {
    let dir = scenario(
        r#"import { Confidential, Default, handler, pattern, PatternState, Presence, present, Principal, UI, UserRole } from "@commonfabric/pattern-language";
type State = {
  team: Principal[];
  next: Principal[];
  full: Principal[];
  status: Presence<Confidential<Default<string, "online">, readonly [UserRole<"team">]>>;
};
const restrict = handler<void, State>((_, s) => { s.team = s.next; });
const restore = handler<void, State>((_, s) => { s.team = s.full; });
export default pattern((s: PatternState<State>) => ({
  [UI]: <div>
    <button onClick={restrict(s)}>Restrict</button>
    <button onClick={restore(s)}>Restore</button>
    {present(s.status).map(entry => <p>{entry.value}</p>)}
  </div>
}));"#,
        r#"import { button, control, test } from "@commonfabric/pattern-language/test";
import Status from "./main.tsx";
export const access = test("remove a publisher", t => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const app = Status({ team: [ada, ben], next: [ada], full: [ada, ben] });
  return [
    ben.sees(control("p", "").count, 1),
    ada.sees(control("p", "").count, 2),
    ada.presses(button("Restrict")),
    ada.sees(control("p", "").count, 1),
  ];
});
export const reentry = test("restore a publisher's default presence", t => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const app = Status({ team: [ada, ben], next: [ada], full: [ada, ben] });
  return [
    ben.sees(control("p", "").textContent, "online"),
    ada.sees(control("p", "").all.textContent, ["online", "online"]),
    ada.presses(button("Restrict")),
    ada.sees(control("p", "").all.textContent, ["online"]),
    ada.presses(button("Restore")),
    ada.sees(control("p", "").all.textContent, ["online", "online"]),
  ];
});"#,
    );
    run(dir.path(), &["main.test.ts"], 0);
}

#[test]
fn find_projects_the_visible_row_or_undefined() {
    let dir = scenario(
        r#"import {pattern, type PatternState} from "@commonfabric/pattern-language";
type State = { featured: string; sets: {id: string; title: string}[] };
export default pattern((s: PatternState<State>) => ({
  spotlight: s.sets.find(r => r.id === s.featured)
}));"#,
        r#"import {test} from "@commonfabric/pattern-language/test";
import Catalog from "./main.tsx";
export const pick = test("spotlight", t => {
  const ada = t.owner("Ada");
  const hit = Catalog({featured:"b", sets:[{id:"a",title:"First"},{id:"b",title:"Second"}]});
  const miss = Catalog({featured:"c", sets:[{id:"a",title:"First"}]});
  return [ada.sees(hit.spotlight,{id:"b",title:"Second"}), ada.sees(miss.spotlight,undefined)];
});"#,
    );
    run(dir.path(), &["main.test.ts"], 0);
}

#[test]
fn generation_rejects_session_state_before_running_tests() {
    let dir = scenario(
        r#"import {pattern, generateText, type PatternState, type PerSession, type Default} from "@commonfabric/pattern-language";
export default pattern((s: PatternState<{draft: PerSession<Default<string,"hello">>}>) => {
  const reply = generateText({prompt:s.draft});
  return {answer:reply.result};
});"#,
        r#"import {test} from "@commonfabric/pattern-language/test";
import Draft from "./main.tsx";
export const draft = test("draft", t => {
  const ada = t.owner("Ada");
  const d = Draft({});
  return [ada.sees(d.answer,undefined)];
});"#,
    );
    let output = run(dir.path(), &["--json", "main.test.ts"], 2);
    for term in [
        "CompileFailed",
        "PerSession",
        "PerUser",
        "PerSpace",
        "across tabs",
    ] {
        assert!(output.contains(term), "{output}");
    }
}

#[test]
fn generation_from_per_user_state_follows_the_user_across_tabs() {
    let dir = scenario(
        r#"import { Default, generateText, handler, pattern, PatternState, PerSession, PerUser, UI } from "@commonfabric/pattern-language";
type State = {
  question: PerUser<Default<string, "">>;
  draft: PerSession<Default<string, "">>;
};
const edit = handler<{value: string}, State>((e, s) => { s.draft = e.value; });
const ask = handler<void, State>((_, s) => { s.question = "Which glaze goes with lemon cake?"; });
export default pattern((s: PatternState<State>) => {
  const reply = generateText({prompt: s.question});
  return {
    pending: reply.pending,
    answer: reply.result,
    [UI]: <div>
      <input aria-label="Draft" value={s.draft} onChange={edit(s)} />
      <button onClick={ask(s)}>Suggest a glaze</button>
      <p>{s.draft}</p>
    </div>
  };
});"#,
        r#"import { button, control, field, mock, test, wait } from "@commonfabric/pattern-language/test";
import Bakery from "./main.tsx";
export const drafts = test("a suggestion follows the baker but notes stay in each tab", t => {
  const ada = t.owner("Ada");
  const other = ada.session("Other tab");
  const ben = t.writer("Ben");
  const bakery = Bakery({});
  return [
    mock("model", {ok: "Vanilla"}),
    ada.presses(button("Suggest a glaze")),
    ada.sees(bakery.pending, true),
    other.sees(bakery.pending, true),
    ben.sees(bakery.pending, false),
    ada.fills(field("Draft"), "Lime"),
    other.sees(control("p", "").textContent, ""),
    other.fills(field("Draft"), "Maple"),
    ben.sees(control("p", "").textContent, ""),
    ben.fills(field("Draft"), "Honey"),
    wait(1),
    ada.sees(bakery.answer, "Vanilla"),
    other.sees(bakery.answer, "Vanilla"),
    ben.sees(bakery.answer, undefined),
    ada.sees(control("p", "").textContent, "Lime"),
    other.sees(control("p", "").textContent, "Maple"),
    ben.sees(control("p", "").textContent, "Honey"),
  ];
});"#,
    );
    run(dir.path(), &["main.test.ts"], 0);
}

#[test]
fn find_checks_each_projected_field_for_the_reader() {
    let dir = scenario(
        r#"import {pattern, type Confidential, type PatternState, type Principal, type UserRole} from "@commonfabric/pattern-language";
type Item = { id: string; title: Confidential<string, readonly [UserRole<"recipient">]> };
type State = { recipient: Principal; sets: Item[] };
export default pattern((s: PatternState<State>) => ({
  spotlight: s.sets.find(r => r.id === "a")
}));"#,
        r#"import {test} from "@commonfabric/pattern-language/test";
import Catalog from "./main.tsx";
export const pick = test("private title", t => {
  const ada = t.owner("Ada");
  const ben = t.reader("Ben");
  const item = Catalog({recipient:ada, sets:[{id:"a",title:"Secret"}]});
  return [ada.sees(item.spotlight,{id:"a",title:"Secret"}), ben.sees(item.spotlight,{id:"a",title:"Secret"})];
});"#,
    );
    let report: Value =
        serde_json::from_str(&run(dir.path(), &["--json", "main.test.ts"], 1)).unwrap();
    let failure = &report["tests"][0]["failure"];
    assert!(
        failure["step"].as_str().unwrap().starts_with("ben.sees"),
        "{report}"
    );
    assert!(
        failure["detail"].as_str().unwrap().contains("Refused"),
        "{report}"
    );
}

#[test]
fn reads_stored_rows_by_name_and_mapped_rows_as_values() {
    let dir = scenario(
        r#"import { pattern, type PatternState } from "@commonfabric/pattern-language";
type Item = { title: string; note?: string; mode: "open" | "closed"; info: { scores: number[] } };
type State = { items: Item[]; tags: { label: string }[] };
export default pattern((s: PatternState<State>) => ({
  items: s.items, tags: s.tags,
  first: s.items.filter(i => i.title === "A"), label: s.tags.filter(t => t.label === "work"),
  prefix: s.items.slice(0, 2),
  titles: s.items.map(i => i.title),
  labels: s.tags.map(t => ({ label: t.label })),
}));"#,
        r#"import { test } from "@commonfabric/pattern-language/test";
import List from "./main.tsx";
export const rows = test("stored rows", t => {
  const ada = t.owner("Ada");
  const empty = List({ items: [], tags: [] });
  const app = List({
    items: [
      { title: "A", mode: "open", info: { scores: [3, 5] } },
      { title: "B", note: "ready", mode: "closed", info: { scores: [] } },
    ],
    tags: [{ label: "work" }],
  });
  return [
    ada.sees(empty.items, []),
    ada.sees(app.titles, ["A", "B"]),
    ada.sees(app.labels, [{ label: "work" }]),
    ada.sees(app.tags, [{ label: "work" }]),
    ada.sees(app.label, [{ label: "work" }]),
    ada.sees(app.first, [{ info: { scores: [3, 5] }, mode: "open", title: "A" }]),
    ada.sees(app.prefix, [{ title: "A" }, { note: "ready", title: "B" }]),
    ada.sees(app.items, [
      { info: { scores: [3, 5] }, mode: "open", title: "A" },
      { info: { scores: [] }, mode: "closed", note: "ready", title: "B" },
    ]),
  ];
});"#,
    );
    assert_eq!(
        run(dir.path(), &["main.test.ts"], 0),
        "seed 0\nPASS stored rows\n"
    );
}

#[test]
fn mapped_records_keep_fields_after_an_undefined_value() {
    let dir = scenario(
        r#"import { pattern, type PatternState } from "@commonfabric/pattern-language";
type State = { items: { b: string; c: string }[] };
export default pattern((s: PatternState<State>) => ({
  records: s.items.map(i => ({ a: undefined, b: i.b, c: i.c })),
  first: s.items.map(i => ({ a: undefined, b: i.b, c: i.c })).slice(0, 1),
  empty: s.items.map(i => ({ a: undefined })).slice(0, 1),
}));"#,
        r#"import { test } from "@commonfabric/pattern-language/test";
import List from "./main.tsx";
export const rows = test("mapped records", t => {
  const ada = t.owner("Ada");
  const app = List({ items: [{ b: "B", c: "C" }, { b: "D", c: "E" }] });
  return [
    ada.sees(app.records, [{ a: undefined, b: "B", c: "C" }, { a: undefined, b: "D", c: "E" }]),
    ada.sees(app.first, [{ a: undefined, b: "B", c: "C" }]),
    ada.sees(app.empty, [{ a: undefined }]),
  ];
});"#,
    );
    run(dir.path(), &["main.test.ts"], 0);
}

#[test]
fn widens_a_local_record_enum_to_a_string_on_push() {
    let dir = scenario(
        r#"import { handler, pattern, PatternState } from "@commonfabric/pattern-language";
type State = { items: { title: string }[] };
const add = handler<{}, State>((_, s) => {
  const draft: { mode: "open" | "closed" } = { mode: "open" };
  s.items.push({ title: draft.mode });
});
export default pattern((s: PatternState<State>) => ({ add: add(s), items: s.items }));"#,
        r#"import { test } from "@commonfabric/pattern-language/test";
import List from "./main.tsx";
export const rows = test("enum title", t => {
  const ada = t.owner("Ada");
  const app = List({ items: [] });
  return [
    ada.sends(app.add, {}),
    ada.sees(app.items, [{ title: "open" }]),
  ];
});"#,
    );
    run(dir.path(), &["main.test.ts"], 0);
}

#[test]
fn widens_a_draft_enum_to_an_optional_string_on_push() {
    let dir = scenario(
        r#"import { handler, pattern, PatternState } from "@commonfabric/pattern-language";
type State = { items: { title?: string }[] };
const add = handler<{}, State>((_, s) => {
  const draft: { mode: "open" | "closed" } = { mode: "closed" };
  s.items.push({ title: draft.mode });
});
const present = handler<{}, State>((_, s) => {
  const draft: { mode?: "open" | "closed" } = { mode: "open" };
  s.items.push({ title: draft.mode });
});
const absent = handler<{}, State>((_, s) => {
  const draft: { mode?: "open" | "closed" } = {};
  s.items.push({ title: draft.mode });
});
export default pattern((s: PatternState<State>) => ({
  add: add(s), present: present(s), absent: absent(s), items: s.items,
}));"#,
        r#"import { test } from "@commonfabric/pattern-language/test";
import List from "./main.tsx";
export const rows = test("optional title", t => {
  const ada = t.owner("Ada");
  const app = List({ items: [] });
  return [
    ada.sends(app.add, {}),
    ada.sends(app.present, {}),
    ada.sends(app.absent, {}),
    ada.sees(app.items, [{ title: "closed" }, { title: "open" }, { title: undefined }]),
  ];
});"#,
    );
    run(dir.path(), &["main.test.ts"], 0);
}

#[test]
fn initializes_an_optional_draft_enum_from_a_literal_local() {
    let dir = scenario(
        r#"import { handler, pattern, PatternState } from "@commonfabric/pattern-language";
type State = { items: { title?: string }[] };
const add = handler<{}, State>((_, s) => {
  const mode = "open";
  const draft: { mode?: "open" | "closed" } = { mode };
  s.items.push({ title: draft.mode });
});
export default pattern((s: PatternState<State>) => ({ add: add(s), items: s.items }));"#,
        r#"import { test } from "@commonfabric/pattern-language/test";
import List from "./main.tsx";
export const rows = test("optional draft mode", t => {
  const ada = t.owner("Ada");
  const app = List({ items: [] });
  return [
    ada.sends(app.add, {}),
    ada.sees(app.items, [{ title: "open" }]),
  ];
});"#,
    );
    run(dir.path(), &["main.test.ts"], 0);
}

#[test]
fn record_push_widens_a_present_enum_and_defaults_an_absent_one() {
    let dir = scenario(
        r#"import { Default, handler, pattern, PatternState } from "@commonfabric/pattern-language";
type State = { items: { title: Default<string, "fallback"> }[] };
const add = handler<{ title?: "open" | "closed" }, State>(
  (event, s) => { s.items.push(event); }
);
export default pattern((s: PatternState<State>) => ({ add: add(s), items: s.items }));"#,
        r#"import { test } from "@commonfabric/pattern-language/test";
import List from "./main.tsx";
export const rows = test("default title", t => {
  const ada = t.owner("Ada");
  const app = List({ items: [] });
  return [
    ada.sends(app.add, { title: "open" }),
    ada.sends(app.add, {}),
    ada.sees(app.items, [{ title: "open" }, { title: "fallback" }]),
  ];
});"#,
    );
    run(dir.path(), &["main.test.ts"], 0);
}

#[test]
fn compares_a_draft_enum_with_string_locals_in_both_orders() {
    let dir = scenario(
        r#"import { handler, pattern, PatternState } from "@commonfabric/pattern-language";
type State = { items: { same: boolean; reverse: boolean; different: boolean; unequal: boolean }[] };
const add = handler<{ other: string }, State>(({ other }, s) => {
  const mode = "open";
  const draft: { mode: "open" | "closed" } = { mode };
  s.items.push({
    same: draft.mode === mode,
    reverse: other === draft.mode,
    different: draft.mode !== other,
    unequal: mode !== draft.mode,
  });
});
export default pattern((s: PatternState<State>) => ({ add: add(s), items: s.items }));"#,
        r#"import { test } from "@commonfabric/pattern-language/test";
import List from "./main.tsx";
export const rows = test("compare modes", t => {
  const ada = t.owner("Ada");
  const app = List({ items: [] });
  return [
    ada.sends(app.add, { other: "archived" }),
    ada.sends(app.add, { other: "open" }),
    ada.sees(app.items, [
      { same: true, reverse: false, different: true, unequal: false },
      { same: true, reverse: true, different: false, unequal: false },
    ]),
  ];
});"#,
    );
    run(dir.path(), &["main.test.ts"], 0);
}

#[test]
fn initializes_draft_enums_from_literal_locals_and_narrower_expressions() {
    let dir = scenario(
        r#"import { handler, pattern, PatternState } from "@commonfabric/pattern-language";
type State = { items: { title: string }[] };
const add = handler<{}, State>((_, s) => {
  const mode = "open";
  const draft: { mode: "open" | "closed" } = { mode };
  s.items.push({ title: draft.mode });
});
const choose = handler<{ choice: "open" | "closed" }, State>(({ choice }, s) => {
  const next: { mode: "archived" | "closed" | "open" } = { mode: choice };
  s.items.push({ title: next.mode });
});
export default pattern((s: PatternState<State>) => ({ add: add(s), choose: choose(s), items: s.items }));"#,
        r#"import { test } from "@commonfabric/pattern-language/test";
import List from "./main.tsx";
export const rows = test("draft modes", t => {
  const ada = t.owner("Ada");
  const app = List({ items: [] });
  return [
    ada.sends(app.add, {}),
    ada.sends(app.choose, { choice: "closed" }),
    ada.sees(app.items, [{ title: "open" }, { title: "closed" }]),
  ];
});"#,
    );
    run(dir.path(), &["main.test.ts"], 0);
}

#[test]
fn reads_an_appended_row_with_typed_literals_and_a_default() {
    let dir = scenario(
        r#"import { BlobRef, Default, handler, pattern, PatternState } from "@commonfabric/pattern-language";
type Detail = { kind: "text"; title: string } | { kind: "score"; n: number };
type Draft = { mode: "open" | "closed"; detail: Detail; file: BlobRef; note?: string };
type State = { items: Default<{ mode: "open" | "closed"; detail: Detail; file: BlobRef; note?: string; priority: Default<number, 1> }[], []> };
const add = handler<{ file: BlobRef; note: string }, State>(({ file, note }, s) => {
  const next: Draft = { mode: "open", detail: { kind: "score", n: 2 }, file, note };
  s.items.push(next);
});
export default pattern((s: PatternState<State>) => ({ add: add(s), items: s.items }));"#,
        r#"import { mockFile, test } from "@commonfabric/pattern-language/test";
import List from "./main.tsx";
export const rows = test("typed row", t => {
  const ada = t.owner("Ada");
  const app = List({});
  return [
    ada.sends(app.add, { file: mockFile("text/plain", "abc"), note: "draft" }),
    ada.sees(app.items, [{ mode: "open", detail: { kind: "score", n: 2 }, file: mockFile("text/plain", "abc"), note: "draft", priority: 1 }]),
  ];
});"#,
    );
    assert_eq!(
        run(dir.path(), &["main.test.ts"], 0),
        "seed 0\nPASS typed row\n"
    );
}

#[test]
fn a_delivered_row_reference_does_not_grant_access_to_its_fields() {
    let dir = scenario(
        r#"import { Confidential, pattern, PatternState, Principal, UserRole } from "@commonfabric/pattern-language";
type State = {
  recipient: Principal;
  items: { label: Confidential<string, readonly [UserRole<"recipient">]> }[];
};
export default pattern((s: PatternState<State>) => ({ items: s.items, count: s.items.length }));"#,
        r#"import { test } from "@commonfabric/pattern-language/test";
import List from "./main.tsx";
export const access = test("field access", t => {
  const ada = t.owner("Ada");
  const ben = t.reader("Ben");
  const app = List({ recipient: ada, items: [{ label: "private" }] });
  return [
    ada.sees(app.items, [{ label: "private" }]),
    ben.sees(app.count, 1),
    ben.sees(app.items, []),
  ];
});"#,
    );
    let report: Value =
        serde_json::from_str(&run(dir.path(), &["--json", "main.test.ts"], 1)).unwrap();
    let failure = &report["tests"][0]["failure"];
    assert_eq!(failure["detail"], "Refused");
    assert_eq!(failure["step"], "ben.sees(app.items, [])");
}

#[test]
fn direct_exports_protect_optional_field_presence() {
    for row in [r#"{ title: "A" }"#, r#"{ title: "A", note: "private" }"#] {
        let dir = scenario(
            r#"import { Confidential, pattern, PatternState, Principal, UserRole } from "@commonfabric/pattern-language";
type State = {
  recipient: Principal;
  items: { title: string; note?: Confidential<string, readonly [UserRole<"recipient">]> }[];
};
export default pattern((s: PatternState<State>) => ({ items: s.items, count: s.items.length }));"#,
            &r#"import { test } from "@commonfabric/pattern-language/test";
import List from "./main.tsx";
export const access = test("optional field access", t => {
  const ada = t.owner("Ada");
  const ben = t.reader("Ben");
  const app = List({ recipient: ada, items: [ROW] });
  return [
    ada.sees(app.items, [ROW]),
    ben.sees(app.count, 1),
    ben.sees(app.items, []),
  ];
});"#
                .replace("ROW", row),
        );
        let report: Value =
            serde_json::from_str(&run(dir.path(), &["--json", "main.test.ts"], 1)).unwrap();
        let failure = &report["tests"][0]["failure"];
        assert_eq!(failure["detail"], "Refused", "{report}");
        assert_eq!(failure["step"], "ben.sees(app.items, [])");
    }
}

#[test]
fn direct_exports_refuse_unresolved_absent_fields_on_shared_rows() {
    for scope in ["PerUser", "PerSession"] {
        let dir = scenario(
            &r#"import { pattern, PatternState, SCOPE } from "@commonfabric/pattern-language";
type State = { items: { title: string; note?: SCOPE<string> }[] };
export default pattern((s: PatternState<State>) => ({ items: s.items, count: s.items.length }));"#
                .replace("SCOPE", scope),
            r#"import { test } from "@commonfabric/pattern-language/test";
import List from "./main.tsx";
export const access = test("unresolved notes", t => {
  const ada = t.owner("Ada");
  const app = List({ items: [{ title: "shared" }] });
  return [
    ada.sees(app.count, 1),
    ada.sees(app.items, [{ title: "shared" }]),
  ];
});"#,
        );
        let report: Value =
            serde_json::from_str(&run(dir.path(), &["--json", "main.test.ts"], 1)).unwrap();
        let failure = &report["tests"][0]["failure"];
        assert_eq!(failure["detail"], "Refused", "{scope}: {report}");
        assert_eq!(
            failure["step"],
            r#"ada.sees(app.items, [{ title: "shared" }])"#
        );
    }
}

#[test]
fn direct_exports_follow_user_and_session_partitions() {
    let dir = scenario(
        r#"import { Default, handler, pattern, PatternState, PerSession, PerUser } from "@commonfabric/pattern-language";
type Items = Default<{ title: string }[], []>;
type State = { saved: PerUser<Items>; drafts: PerSession<Items> };
const add = handler<{ title: string }, State>(({ title }, s) => {
  s.saved.push({ title });
  s.drafts.push({ title });
});
export default pattern((s: PatternState<State>) => ({
  add: add(s), saved: s.saved, drafts: s.drafts,
}));"#,
        r#"import { test } from "@commonfabric/pattern-language/test";
import List from "./main.tsx";
export const partitions = test("private lists", t => {
  const ada = t.owner("Ada");
  const second = ada.session("second");
  const ben = t.writer("Ben");
  const app = List({});
  return [
    ada.sends(app.add, { title: "A" }),
    ada.sees(app.saved, [{ title: "A" }]),
    ada.sees(app.drafts, [{ title: "A" }]),
    second.sees(app.saved, [{ title: "A" }]),
    second.sees(app.drafts, []),
    ben.sees(app.saved, []),
    ben.sees(app.drafts, []),
  ];
});"#,
    );
    run(dir.path(), &["main.test.ts"], 0);
}

#[test]
fn guarded_windows_always_export_arrays() {
    let dir = scenario(
        r#"import { pattern, PatternState } from "@commonfabric/pattern-language";
type State = { items: { title: string; rank: number }[]; shown: number; enabled: boolean };
export default pattern((s: PatternState<State>) => {
  const cards = s.items.map(i => ({ title: i.title, rank: i.rank }));
  const best = s.enabled ? cards.toSorted((a, b) => b.rank - a.rank).slice(0, s.shown) : [];
  return { best };
});"#,
        r#"import { test } from "@commonfabric/pattern-language/test";
import List from "./main.tsx";
export const windows = test("guarded windows", t => {
  const ada = t.owner("Ada");
  const empty = List({ items: [{ title: "A", rank: 1 }, { title: "B", rank: 2 }], shown: 2, enabled: false });
  const one = List({ items: [{ title: "A", rank: 1 }, { title: "B", rank: 2 }], shown: 1, enabled: true });
  const both = List({ items: [{ title: "A", rank: 1 }, { title: "B", rank: 2 }], shown: 2, enabled: true });
  return [
    ada.sees(empty.best, []),
    ada.sees(one.best, [{ title: "B", rank: 2 }]),
    ada.sees(both.best, [{ title: "B", rank: 2 }, { title: "A", rank: 1 }]),
  ];
});"#,
    );
    run(dir.path(), &["main.test.ts"], 0);
}

#[test]
fn record_push_defaults_only_absent_event_fields() {
    let dir = scenario(
        r#"import { Default, handler, pattern, PatternState } from "@commonfabric/pattern-language";
type State = { items: Default<{ title: string; priority: Default<number, 1> }[], []> };
type Draft = { title: string; priority?: number };
const add = handler<Draft, State>((event, s) => { s.items.push(event); });
const inline = handler<Draft, State>(({ title, priority }, s) => {
  s.items.push({ title, priority });
});
export default pattern((s: PatternState<State>) => ({
  add: add(s), inline: inline(s), items: s.items,
}));"#,
        r#"import { test } from "@commonfabric/pattern-language/test";
import List from "./main.tsx";
export const priorities = test("optional priority", t => {
  const ada = t.owner("Ada");
  const app = List({});
  return [
    ada.sends(app.add, { title: "A" }),
    ada.sends(app.add, { title: "B", priority: 0 }),
    ada.sends(app.inline, { title: "C" }),
    ada.sees(app.items, [
      { title: "A", priority: 1 }, { title: "B", priority: 0 }, { title: "C", priority: 1 },
    ]),
  ];
});"#,
    );
    run(dir.path(), &["main.test.ts"], 0);
}

#[test]
fn record_push_checks_restricted_fields_only_when_initialized() {
    let dir = scenario(
        r#"import { Default, handler, pattern, PatternState, WriteAuthorizedBy } from "@commonfabric/pattern-language";
type Draft = { title: string; note?: string };
type State = { items: Default<{ title: string; note?: WriteAuthorizedBy<string, typeof approve> }[], []> };
function make(title: string): Draft { return { title }; }
const approve = handler<Draft, State>((event, s) => { s.items.push(event); });
const inline = handler<Draft, State>(({ title }, s) => { s.items.push({ title }); });
const helper = handler<Draft, State>(({ title }, s) => { s.items.push(make(title)); });
const copy = handler<Draft, State>((event, s) => { s.items.push(event); });
export default pattern((s: PatternState<State>) => ({
  approve: approve(s), inline: inline(s), helper: helper(s), copy: copy(s), items: s.items,
}));"#,
        r#"import { test } from "@commonfabric/pattern-language/test";
import List from "./main.tsx";
export const writes = test("optional write policy", t => {
  const ada = t.owner("Ada");
  const app = List({});
  return [
    ada.sends(app.inline, { title: "A" }),
    ada.sends(app.helper, { title: "B" }),
    ada.sends(app.copy, { title: "C" }),
    ada.sends(app.copy, { title: "D", note: "signed" }).refused("policy"),
    ada.sends(app.approve, { title: "D", note: "signed" }),
    ada.sees(app.items, [{ title: "A" }, { title: "B" }, { title: "C" }, { title: "D", note: "signed" }]),
  ];
});"#,
    );
    run(dir.path(), &["main.test.ts"], 0);
}

#[test]
fn coalesces_an_optional_draft_enum_with_a_string() {
    let dir = scenario(
        r#"import { handler, pattern, PatternState } from "@commonfabric/pattern-language";
type State = { items: { title: string }[] };
const add = handler<{}, State>((_, s) => {
  const mode = "open";
  const draft: { mode?: "open" | "closed" } = { mode };
  s.items.push({ title: draft.mode ?? "fallback" });
});
const absent = handler<{}, State>((_, s) => {
  const draft: { mode?: "open" | "closed" } = {};
  s.items.push({ title: draft.mode ?? "fallback" });
});
export default pattern((s: PatternState<State>) => ({
  add: add(s), absent: absent(s), items: s.items,
}));"#,
        r#"import { test } from "@commonfabric/pattern-language/test";
import List from "./main.tsx";
export const rows = test("draft defaults", t => {
  const ada = t.owner("Ada");
  const app = List({ items: [] });
  return [
    ada.sends(app.add, {}),
    ada.sends(app.absent, {}),
    ada.sees(app.items, [{ title: "open" }, { title: "fallback" }]),
  ];
});"#,
    );
    run(dir.path(), &["main.test.ts"], 0);
}

#[test]
fn compares_distinct_enums_by_their_strings() {
    let dir = scenario(
        r#"import { handler, pattern, PatternState } from "@commonfabric/pattern-language";
type State = { items: {
  same: boolean; different: boolean; sameClosed: boolean; differentClosed: boolean;
}[] };
const add = handler<{}, State>((_, s) => {
  const a: { mode: "open" | "closed" } = { mode: "open" };
  const b: { mode: "archived" | "open" | "closed" } = { mode: "open" };
  const c: { mode: "archived" | "open" | "closed" } = { mode: "closed" };
  s.items.push({
    same: a.mode === b.mode,
    different: b.mode !== a.mode,
    sameClosed: a.mode === c.mode,
    differentClosed: c.mode !== a.mode,
  });
});
export default pattern((s: PatternState<State>) => ({ add: add(s), items: s.items }));"#,
        r#"import { test } from "@commonfabric/pattern-language/test";
import List from "./main.tsx";
export const rows = test("distinct modes", t => {
  const ada = t.owner("Ada");
  const app = List({ items: [] });
  return [
    ada.sends(app.add, {}),
    ada.sees(app.items, [{
      same: true, different: false, sameClosed: false, differentClosed: true,
    }]),
  ];
});"#,
    );
    run(dir.path(), &["main.test.ts"], 0);
}

#[test]
fn string_operations_use_the_enum_case_text() {
    let dir = scenario(
        r#"import { handler, pattern, PatternState } from "@commonfabric/pattern-language";
type State = { items: {
  found: boolean; contains: boolean; size: number; title: string; prefix: string;
  template: string; replaced: string; padded: string; matched: boolean;
}[] };
const add = handler<{}, State>((_, s) => {
  const a: { mode: "open" | "closed" } = { mode: "open" };
  s.items.push({
    found: "open".includes(a.mode),
    contains: a.mode.includes("pen"),
    size: a.mode.length,
    title: a.mode + "!",
    prefix: "!" + a.mode,
    template: `[${a.mode}]`,
    replaced: a.mode.replace(a.mode, "done"),
    padded: a.mode.padEnd(6, a.mode),
    matched: /^op/.test(a.mode),
  });
});
export default pattern((s: PatternState<State>) => ({ add: add(s), items: s.items }));"#,
        r#"import { test } from "@commonfabric/pattern-language/test";
import List from "./main.tsx";
export const rows = test("string operands", t => {
  const ada = t.owner("Ada");
  const app = List({ items: [] });
  return [
    ada.sends(app.add, {}),
    ada.sees(app.items, [{
      found: true, contains: true, size: 4, title: "open!", prefix: "!open",
      template: "[open]", replaced: "done", padded: "openop", matched: true,
    }]),
  ];
});"#,
    );
    run(dir.path(), &["main.test.ts"], 0);
}

#[test]
fn copied_row_references_preserve_optional_fields() {
    let dir = scenario(
        r#"import { pattern, PatternState } from "@commonfabric/pattern-language";
type State = { items: { note?: string }[] };
export default pattern((s: PatternState<State>) => ({ copies: [...s.items] }));"#,
        r#"import { test } from "@commonfabric/pattern-language/test";
import List from "./main.tsx";
export const rows = test("copied rows", t => {
  const ada = t.owner("Ada");
  const app = List({ items: [{ note: "A" }] });
  return [
    ada.sees(app.copies, [{ note: "A" }]),
    ada.sees(app.copies, [{ note: undefined }]),
  ];
});"#,
    );
    let report: Value =
        serde_json::from_str(&run(dir.path(), &["--json", "main.test.ts"], 1)).unwrap();
    let failure = &report["tests"][0]["failure"];
    assert_eq!(
        failure["step"],
        "ada.sees(app.copies, [{ note: undefined }])"
    );
    assert!(
        failure["detail"]
            .as_str()
            .unwrap()
            .contains(r#"[0].note: stated undefined, read "A""#),
        "{report}"
    );
}

#[test]
fn copied_row_references_protect_optional_field_presence() {
    let dir = scenario(
        r#"import { Confidential, pattern, PatternState, Principal, UserRole } from "@commonfabric/pattern-language";
type State = {
  recipient: Principal;
  items: { note?: Confidential<string, readonly [UserRole<"recipient">]> }[];
};
export default pattern((s: PatternState<State>) => ({ copies: [...s.items] }));"#,
        r#"import { test } from "@commonfabric/pattern-language/test";
import List from "./main.tsx";
export const access = test("copied row access", t => {
  const ada = t.owner("Ada");
  const ben = t.reader("Ben");
  const app = List({ recipient: ada, items: [{ note: "private" }] });
  return [
    ada.sees(app.copies, [{ note: "private" }]),
    ben.sees(app.copies, [{ note: undefined }]),
  ];
});"#,
    );
    let report: Value =
        serde_json::from_str(&run(dir.path(), &["--json", "main.test.ts"], 1)).unwrap();
    let failure = &report["tests"][0]["failure"];
    assert_eq!(failure["detail"], "Refused", "{report}");
    assert_eq!(
        failure["step"],
        "ben.sees(app.copies, [{ note: undefined }])"
    );
}

#[test]
fn record_push_matches_enum_cases_by_text_and_defaults_only_absent_values() {
    let dir = scenario(
        r#"import { Default, handler, pattern, PatternState } from "@commonfabric/pattern-language";
type Mode = "archived" | "closed" | "open";
type State = { items: { mode: Mode }[]; optional: { mode?: Mode }[]; saved: { mode: Default<Mode, "archived"> }[] };
const add = handler<{}, State>((_, s) => {
  const draft: { mode: "closed" | "open" } = { mode: "open" };
  s.items.push(draft);
});
const save = handler<{ mode?: "closed" | "open" }, State>((event, s) => {
  const draft: { mode?: "closed" | "open" } = { mode: event.mode };
  s.optional.push(draft);
  s.saved.push(draft);
});
export default pattern((s: PatternState<State>) => ({
  add: add(s), save: save(s), items: s.items, optional: s.optional, saved: s.saved,
}));"#,
        r#"import { test } from "@commonfabric/pattern-language/test";
import List from "./main.tsx";
export const rows = test("enum columns", t => {
  const ada = t.owner("Ada");
  const app = List({ items: [], optional: [], saved: [] });
  return [
    ada.sends(app.add, {}),
    ada.sends(app.save, { mode: "closed" }),
    ada.sends(app.save, {}),
    ada.sees(app.items, [{ mode: "open" }]),
    ada.sees(app.optional, [{ mode: "closed" }, { mode: undefined }]),
    ada.sees(app.saved, [{ mode: "closed" }, { mode: "archived" }]),
  ];
});"#,
    );
    run(dir.path(), &["main.test.ts"], 0);
}

#[test]
fn draft_enum_truthiness_uses_the_case_text() {
    let dir = scenario(
        r#"import { handler, pattern, PatternState } from "@commonfabric/pattern-language";
type State = { items: { active: boolean }[]; titles: { title: string }[] };
const add = handler<{}, State>((_, s) => {
  const draft: { mode: "" | "open" } = { mode: "" };
  s.items.push({ active: !draft.mode });
  s.titles.push({ title: draft.mode ? "yes" : "no" });
});
const open = handler<{}, State>((_, s) => {
  const draft: { mode: "" | "open" } = { mode: "open" };
  s.items.push({ active: !draft.mode });
  s.titles.push({ title: draft.mode ? "yes" : "no" });
});
export default pattern((s: PatternState<State>) => ({
  add: add(s), open: open(s), items: s.items, titles: s.titles,
}));"#,
        r#"import { test } from "@commonfabric/pattern-language/test";
import List from "./main.tsx";
export const rows = test("enum truthiness", t => {
  const ada = t.owner("Ada");
  const app = List({ items: [], titles: [] });
  return [
    ada.sends(app.add, {}),
    ada.sends(app.open, {}),
    ada.sees(app.items, [{ active: true }, { active: false }]),
    ada.sees(app.titles, [{ title: "no" }, { title: "yes" }]),
  ];
});"#,
    );
    run(dir.path(), &["main.test.ts"], 0);
}

#[test]
fn interpolates_narrowed_optional_strings_and_enums() {
    let dir = scenario(
        r#"import { handler, pattern, PatternState } from "@commonfabric/pattern-language";
type State = { items: { title: string }[] };
const add = handler<{}, State>((_, s) => {
  const draft: { note?: string } = { note: "A" };
  s.items.push({ title: draft.note ? `${draft.note}` : "fallback" });
});
const save = handler<{ mode?: "" | "open" }, State>(({ mode }, s) => {
  const draft: { mode?: "" | "open" } = { mode };
  s.items.push({ title: draft.mode ? `[${draft.mode}]` : "fallback" });
});
export default pattern((s: PatternState<State>) => ({ add: add(s), save: save(s), items: s.items }));"#,
        r#"import { test } from "@commonfabric/pattern-language/test";
import List from "./main.tsx";
export const rows = test("narrowed templates", t => {
  const ada = t.owner("Ada");
  const app = List({ items: [] });
  return [
    ada.sends(app.add, {}),
    ada.sends(app.save, { mode: "open" }),
    ada.sends(app.save, { mode: "" }),
    ada.sends(app.save, {}),
    ada.sees(app.items, [{ title: "A" }, { title: "[open]" }, { title: "fallback" }, { title: "fallback" }]),
  ];
});"#,
    );
    run(dir.path(), &["main.test.ts"], 0);
}

#[test]
fn local_collections_store_enum_values_as_strings() {
    let dir = scenario(
        r#"import { handler, pattern, PatternState } from "@commonfabric/pattern-language";
type State = { items: { title: string; found: boolean; list: string }[] };
const add = handler<{}, State>((_, s) => {
  const draft: { mode: "open" | "closed" } = { mode: "open" };
  const m = new Map<string, string>();
  m.set("mode", draft.mode);
  const modes = new Set<string>();
  modes.add(draft.mode);
  const titles: string[] = [];
  titles.push(draft.mode);
  s.items.push({ title: m.get("mode") ?? "missing", found: modes.has("open"), list: titles.join(",") });
});
export default pattern((s: PatternState<State>) => ({ add: add(s), items: s.items }));"#,
        r#"import { test } from "@commonfabric/pattern-language/test";
import List from "./main.tsx";
export const rows = test("string collections", t => {
  const ada = t.owner("Ada");
  const app = List({ items: [] });
  return [
    ada.sends(app.add, {}),
    ada.sees(app.items, [{ title: "open", found: true, list: "open" }]),
  ];
});"#,
    );
    run(dir.path(), &["main.test.ts"], 0);
}

#[test]
fn pushes_guarded_optional_strings_directly_and_through_string() {
    let dir = scenario(
        r#"import { handler, pattern, PatternState } from "@commonfabric/pattern-language";
type State = { items: { title: string }[] };
const add = handler<{}, State>((_, s) => {
  const draft: { note?: string } = { note: "A" };
  s.items.push({ title: draft.note ? draft.note : "fallback" });
});
const convert = handler<{ note?: string }, State>(({ note }, s) => {
  const draft: { note?: string } = { note };
  s.items.push({ title: draft.note ? String(draft.note) : "fallback" });
});
export default pattern((s: PatternState<State>) => ({
  add: add(s), convert: convert(s), items: s.items,
}));"#,
        r#"import { test } from "@commonfabric/pattern-language/test";
import List from "./main.tsx";
export const rows = test("guarded strings", t => {
  const ada = t.owner("Ada");
  const app = List({ items: [] });
  return [
    ada.sends(app.add, {}),
    ada.sends(app.convert, { note: "B" }),
    ada.sends(app.convert, {}),
    ada.sees(app.items, [{ title: "A" }, { title: "B" }, { title: "fallback" }]),
  ];
});"#,
    );
    run(dir.path(), &["main.test.ts"], 0);
}

#[test]
fn pushes_a_singleton_string_field_into_an_enum_column() {
    let dir = scenario(
        r#"import { handler, pattern, PatternState } from "@commonfabric/pattern-language";
type State = { items: { mode: "closed" | "open" }[] };
const add = handler<{}, State>((_, s) => {
  const draft: { mode: "open" } = { mode: "open" };
  s.items.push(draft);
});
export default pattern((s: PatternState<State>) => ({ add: add(s), items: s.items }));"#,
        r#"import { test } from "@commonfabric/pattern-language/test";
import List from "./main.tsx";
export const rows = test("singleton case", t => {
  const ada = t.owner("Ada");
  const app = List({ items: [] });
  return [
    ada.sends(app.add, {}),
    ada.sees(app.items, [{ mode: "open" }]),
  ];
});"#,
    );
    run(dir.path(), &["main.test.ts"], 0);
}

#[test]
fn pushes_optional_singleton_fields_into_enum_columns() {
    let dir = scenario(
        r#"import { handler, pattern, PatternState } from "@commonfabric/pattern-language";
type State = { items: { mode?: "closed" | "open" }[] };
const add = handler<{}, State>((_, s) => {
  const draft: { mode?: "open" } = { mode: "open" };
  s.items.push({ mode: draft.mode });
});
const empty = handler<{}, State>((_, s) => {
  const draft: { mode?: "open" } = {};
  s.items.push({ mode: draft.mode });
});
export default pattern((s: PatternState<State>) => ({ add: add(s), empty: empty(s), items: s.items }));"#,
        r#"import { test } from "@commonfabric/pattern-language/test";
import List from "./main.tsx";
export const rows = test("optional singleton case", t => {
  const ada = t.owner("Ada");
  const app = List({ items: [] });
  return [
    ada.sends(app.add, {}),
    ada.sends(app.empty, {}),
    ada.sees(app.items, [{ mode: "open" }, { mode: undefined }]),
  ];
});"#,
    );
    run(dir.path(), &["main.test.ts"], 0);
}

#[test]
fn regression_loop_return() {
    loop_change("return;", "", "[true, false]");
}

#[test]
fn regression_loop_throw() {
    loop_change(
        "throw new Error('stop');",
        ".refused(\"handler\")",
        "[false, false]",
    );
}

fn loop_change(exit: &str, outcome: &str, done: &str) {
    let dir = scenario(
        &format!(
            r#"import {{handler,pattern,type PatternState}} from "@commonfabric/pattern-language";
type State = {{ items: {{done:boolean}}[] }};
const change = handler<void, State>((_, s) => {{ for (const r of s.items) {{ r.done = true; {exit} }} }});
export default pattern((s: PatternState<State>) => ({{ change: change(s), done: s.items.map(r => r.done) }}));"#
        ),
        &format!(
            r#"import {{test}} from "@commonfabric/pattern-language/test";
import List from "./main.tsx";
export const change = test("change", t => {{
  const ada = t.owner("Ada");
  const app = List({{items:[{{done:false}},{{done:false}}]}});
  return [ada.sends(app.change, undefined){outcome}, ada.sees(app.done, {done})];
}});"#
        ),
    );
    run(dir.path(), &["main.test.ts"], 0);
}

#[test]
fn regression_first_loop_value() {
    let dir = scenario(
        r#"import {pattern,type PatternState} from "@commonfabric/pattern-language";
function first(xs: string[]): string { for (const x of xs) { return x; } return "none"; }
export default pattern((s: PatternState<{items:{name:string}[]}>) => ({ first: first(s.items.map(r => r.name)) }));"#,
        r#"import {test} from "@commonfabric/pattern-language/test";
import List from "./main.tsx";
export const check = test("first", t => {
  const ada = t.owner("Ada");
  const app = List({items:[{name:"plum"},{name:"fig"}]});
  const empty = List({items:[]});
  return [ada.sees(app.first, "plum"), ada.sees(empty.first, "none")];
});"#,
    );
    run(dir.path(), &["main.test.ts"], 0);
}

#[test]
fn regression_optional_chain() {
    let dir = scenario(
        r#"import {pattern,type PatternState} from "@commonfabric/pattern-language";
type State = { a?: { b?: { c:string; nested?: { d:string } } } };
export default pattern((s: PatternState<State>) => ({
  indexed: s.a?.["b"]?.c ?? "absent",
  upper: (s.a?.b?.c ?? "absent").toUpperCase(),
  short: s.a?.b?.c ?? "absent", deep: s.a?.b?.nested?.d ?? "absent"
}));"#,
        r#"import {test} from "@commonfabric/pattern-language/test";
import App from "./main.tsx";
export const check = test("optional", t => {
  const ada = t.owner("Ada");
  const empty = App({});
  const missing = App({a:{}});
  const full = App({a:{b:{c:"plum",nested:{d:"fig"}}}});
  return [
    ada.sees(empty.indexed, "absent"), ada.sees(full.indexed, "plum"),
    ada.sees(empty.upper, "ABSENT"), ada.sees(full.upper, "PLUM"),
    ada.sees(empty.short, "absent"), ada.sees(empty.deep, "absent"),
    ada.sees(missing.short, "absent"), ada.sees(missing.deep, "absent"),
    ada.sees(full.short, "plum"), ada.sees(full.deep, "fig")
  ];
});"#,
    );
    run(dir.path(), &["main.test.ts"], 0);
}

/// A press and a named writer hold from the first value of an instance on.
/// The author's own default needs neither.
#[test]
fn first_values_of_an_instance_pass_the_checks_of_their_field() {
    let dir = scenario(
        r#"import {
  type Default, handler, type InstanceRef, pattern, type PatternState,
  type TrustedActionUiContract, UI, type WriteAuthorizedBy,
} from "@commonfabric/pattern-language";
type CardState = {
  level: TrustedActionUiContract<Default<number, 3>, "Raise", "Card">;
  note: WriteAuthorizedBy<Default<string, "none">, typeof sign>;
  title: Default<string, "card">;
};
const sign = handler<void, CardState>((_, s) => { s.note = "signed"; });
const Card = pattern((s: PatternState<CardState>) => ({
  level: s.level, note: s.note, title: s.title, sign: sign(s),
  [UI]: <p>{s.title}</p>,
}));
type Shown = { level: number; note: string; title: string };
type State = { cards: Default<{ piece: InstanceRef<Shown> }[], []> };
const plain = handler<void, State>((_, s) => {
  const piece: InstanceRef<Shown> = Card({ title: "plain" });
  s.cards.push({ piece });
});
const levelled = handler<void, State>((_, s) => {
  const piece: InstanceRef<Shown> = Card({ level: 7 });
  s.cards.push({ piece });
});
const noted = handler<void, State>((_, s) => {
  const piece: InstanceRef<Shown> = Card({ note: "forged" });
  s.cards.push({ piece });
});
export default pattern((s: PatternState<State>) => ({
  levels: s.cards.map((c) => c.piece.level),
  notes: s.cards.map((c) => c.piece.note),
  plain: plain(s), levelled: levelled(s), noted: noted(s),
  [UI]: (
    <section data-ui-pattern="Card" data-ui-event-integrity="Card">
      <button data-ui-action="Raise" onClick={levelled(s)}>Make</button>
    </section>
  ),
}));"#,
        r#"import { button, test } from "@commonfabric/pattern-language/test";
import Page from "./main.tsx";
export const press = test("a press", (t) => {
  const ada = t.owner("Ada");
  const page = Page({});
  return [ada.sends(page.levelled, undefined).refused("policy"), ada.sees(page.levels, [])];
});
export const writer = test("a writer", (t) => {
  const ada = t.owner("Ada");
  const page = Page({});
  return [ada.sends(page.noted, undefined).refused("policy"), ada.sees(page.notes, [])];
});
export const declared = test("the declared default", (t) => {
  const ada = t.owner("Ada");
  const page = Page({});
  return [
    ada.sends(page.plain, undefined),
    ada.sees(page.levels, [3]),
    ada.sees(page.notes, ["none"]),
  ];
});
export const reviewed = test("the reviewed press", (t) => {
  const ada = t.owner("Ada");
  const page = Page({});
  return [ada.presses(button("Make")), ada.sees(page.levels, [7])];
});"#,
    );
    assert_eq!(
        run(dir.path(), &["main.test.ts"], 0),
        "seed 0\nPASS a press\nPASS a writer\nPASS the declared default\nPASS the reviewed press\n"
    );
}

/// The handler that a field names can create the instance with a value for it.
/// Each other way to give the first value says what to change.
#[test]
fn a_refused_first_value_says_what_to_change() {
    let dir = scenario(
        r#"import {
  type Default, handler, type InstanceRef, pattern, type PatternState,
  type TrustedActionUiContract, UI, type WriteAuthorizedBy,
} from "@commonfabric/pattern-language";
type CardState = {
  title: WriteAuthorizedBy<Default<string, "untitled">, typeof make>;
  stars: TrustedActionUiContract<Default<number, 0>, "Rate", "Card">;
  hint: Default<string, "">;
};
export const Card = pattern((s: PatternState<CardState>) => ({
  title: s.title, stars: s.stars, hint: s.hint, [UI]: <p>{s.title}</p>,
}));
type Shown = { title: string };
type State = { cards: Default<{ piece: InstanceRef<Shown> }[], []> };
const make = handler<void, State>((_, s) => {
  const piece: InstanceRef<Shown> = Card({ title: "made", hint: "a hint" });
  s.cards.push({ piece });
});
const forge = handler<void, State>((_, s) => {
  const piece: InstanceRef<Shown> = Card({ title: "forged" });
  s.cards.push({ piece });
});
export default pattern((s: PatternState<State>) => ({
  titles: s.cards.map((c) => c.piece.title),
  make: make(s), forge: forge(s), [UI]: <p>cards</p>,
}));"#,
        r#"import { test } from "@commonfabric/pattern-language/test";
import Page, { Card } from "./main.tsx";
export const named = test("named", (t) => {
  const ada = t.owner("Ada");
  const page = Page({});
  return [ada.sends(page.make, undefined), ada.sees(page.titles, ["made"])];
});
export const forged = test("forged", (t) => {
  const ada = t.owner("Ada");
  const page = Page({});
  return [ada.sends(page.forge, undefined)];
});
export const start = test("start", (t) => {
  const ada = t.owner("Ada");
  const card = Card({ stars: 5 });
  return [ada.sees(card.stars, 5)];
});"#,
    );
    let report = run(dir.path(), &["main.test.ts"], 1);
    assert!(report.contains("PASS named\n"), "{report}");
    for expected in [
        "A new instance cannot start with a value for entry#Card.title, because only entry#make \
         may write it. Leave the value out, so that the field starts with its default, and write \
         it afterwards, or pass it in a field without this protection, such as entry#Card.hint.",
        "A new instance cannot start with a value for entry#Card.stars, because only a person's \
         press may set it: the control \"Rate\" on the surface \"Card\". Leave the value out, so \
         that the field starts with its default, and let the person press the control, or declare an ordinary \
         input for the first value.",
    ] {
        assert!(report.contains(expected), "{report}");
    }
    assert!(
        report.contains("A test can press the control in a step"),
        "{report}"
    );
}

#[test]
fn mixed_optional_chain() {
    let dir = scenario(
        r#"import {pattern,type PatternState} from "@commonfabric/pattern-language";
type State = { a?: { b: { c: { d:string } } } };
export default pattern((s: PatternState<State>) => ({ value: s.a?.b.c.d ?? "absent" }));"#,
        r#"import {test} from "@commonfabric/pattern-language/test";
import App from "./main.tsx";
export const check = test("mixed chain", t => {
  const ada = t.owner("Ada");
  const empty = App({});
  const full = App({a:{b:{c:{d:"plum"}}}});
  return [ada.sees(empty.value,"absent"), ada.sees(full.value,"plum")];
});"#,
    );
    run(dir.path(), &["main.test.ts"], 0);
}

/// A value that a handler gives a new row needs the press or the writer that the
/// field names. The author's own default needs neither.
#[test]
fn first_values_of_a_row_pass_the_checks_of_their_field() {
    let dir = scenario(
        r#"import {
  type Default, handler, pattern, type PatternState,
  type TrustedActionUiContract, type WriteAuthorizedBy,
} from "@commonfabric/pattern-language";
type Card = {
  title: string;
  level: TrustedActionUiContract<Default<number, 3>, "Raise", "Card">;
  note: WriteAuthorizedBy<Default<string, "none">, typeof sign>;
};
type State = { cards: Default<Card[], []> };
const sign = handler<void, State>((_, s) => {
  for (const card of s.cards) card.note = "signed";
});
const plain = handler<void, State>((_, s) => { s.cards.push({ title: "plain" }); });
const levelled = handler<void, State>((_, s) => { s.cards.push({ title: "a", level: 7 }); });
const noted = handler<void, State>((_, s) => { s.cards.push({ title: "b", note: "forged" }); });
const later = handler<void, State>((_, s) => {
  s.cards.push({ title: "c" });
  for (const card of s.cards) card.level = 7;
});
export default pattern((s: PatternState<State>) => ({
  cards: s.cards, sign: sign(s), plain: plain(s), levelled: levelled(s), noted: noted(s),
  later: later(s),
}));"#,
        r#"import { test } from "@commonfabric/pattern-language/test";
import Page from "./main.tsx";
export const press = test("a press", (t) => {
  const ada = t.owner("Ada");
  const page = Page({});
  return [ada.sends(page.levelled, undefined).refused("policy"), ada.sees(page.cards, [])];
});
export const writer = test("a writer", (t) => {
  const ada = t.owner("Ada");
  const page = Page({});
  return [ada.sends(page.noted, undefined).refused("policy"), ada.sees(page.cards, [])];
});
export const after = test("a write after the creation", (t) => {
  const ada = t.owner("Ada");
  const page = Page({});
  return [ada.sends(page.later, undefined).refused("policy"), ada.sees(page.cards, [])];
});
export const declared = test("the declared default", (t) => {
  const ada = t.owner("Ada");
  const page = Page({});
  return [
    ada.sends(page.plain, undefined),
    ada.sees(page.cards, [{ title: "plain", level: 3, note: "none" }]),
  ];
});"#,
    );
    assert_eq!(
        run(dir.path(), &["main.test.ts"], 0),
        "seed 0\nPASS a press\nPASS a writer\nPASS a write after the creation\nPASS the declared default\n"
    );
}

/// The author's name on a field needs the press that it declares, also when the
/// new row takes the default.
#[test]
fn a_default_in_a_new_row_names_no_author() {
    let dir = scenario(
        r#"import {
  type AuthoredByCurrentUser, type Default, handler, pattern,
  type PatternState, type TrustedActionUiContract,
} from "@commonfabric/pattern-language";
type Note = {
  title: string;
  text: AuthoredByCurrentUser<TrustedActionUiContract<Default<string, "">, "Post", "Desk">>;
};
type State = { notes: Default<Note[], []> };
const note = handler<void, State>((_, s) => { s.notes.push({ title: "plain" }); });
export default pattern((s: PatternState<State>) => ({ notes: s.notes, note: note(s) }));"#,
        r#"import { test } from "@commonfabric/pattern-language/test";
import Page from "./main.tsx";
export const author = test("no author", (t) => {
  const ada = t.owner("Ada");
  const bea = t.writer("Bea");
  const page = Page({});
  return [
    bea.sends(page.note, undefined).refused("policy"),
    ada.sees(page.notes, []),
  ];
});"#,
    );
    assert_eq!(
        run(dir.path(), &["main.test.ts"], 0),
        "seed 0\nPASS no author\n"
    );
}

/// A field that only one person may write stays with that person when somebody
/// else adds the row.
#[test]
fn a_default_leaves_the_field_to_its_owner() {
    let dir = scenario(
        r#"import {
  type Cfc, type CurrentPrincipal, type Default, handler, pattern,
  type PatternState,
} from "@commonfabric/pattern-language";
type Item = {
  title: string;
  approval: Cfc<Default<string, "nobody yet">, { ownerPrincipal: CurrentPrincipal }>;
};
type State = { items: Default<Item[], []> };
const add = handler<void, State>((_, s) => { s.items.push({ title: "plain" }); });
const forge = handler<{ approval: string }, State>(({ approval }, s) => {
  s.items.push({ title: "forged", approval });
});
const approve = handler<void, State>((_, s) => {
  for (const item of s.items) item.approval = "approved";
});
const both = handler<void, State>((_, s) => {
  s.items.push({ title: "both" });
  for (const item of s.items) item.approval = "approved";
});
export default pattern((s: PatternState<State>) => ({
  items: s.items, add: add(s), forge: forge(s), approve: approve(s), both: both(s),
}));"#,
        r#"import { test } from "@commonfabric/pattern-language/test";
import Page from "./main.tsx";
export const owner = test("the owner", (t) => {
  const ada = t.owner("Ada");
  const bea = t.writer("Bea");
  const page = Page({});
  return [
    bea.sends(page.forge, { approval: "approved" }).refused("policy"),
    bea.sends(page.forge, { approval: "nobody yet" }).refused("policy"),
    bea.sends(page.both, undefined).refused("policy"),
    ada.sees(page.items, []),
    bea.sends(page.add, undefined),
    ada.sees(page.items, [{ title: "plain", approval: "nobody yet" }]),
    bea.sends(page.approve, undefined).refused("policy"),
    ada.sees(page.items, [{ approval: "nobody yet" }]),
    ada.sends(page.approve, undefined),
    bea.sees(page.items, [{ title: "plain", approval: "approved" }]),
  ];
});"#,
    );
    assert_eq!(
        run(dir.path(), &["main.test.ts"], 0),
        "seed 0\nPASS the owner\n"
    );
}
