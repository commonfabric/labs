#![cfg(not(target_arch = "wasm32"))]

use commonfabric_core_compiler::{
    CompileRequest, CompileResponse, LockMode, compile_in_process, compile_test_bundle,
    compile_test_file,
};

const SOURCE: &str = include_str!("fixtures/pattern-test/main.test.ts");
fn request(text: String) -> CompileRequest {
    CompileRequest {
        entry: "main.test.tsx".into(),
        modules: [
            ("main.test.tsx".into(), text),
            (
                "main.tsx".into(),
                include_str!("fixtures/pattern-test/main.tsx").into(),
            ),
        ]
        .into(),
        lock: None,
        edits: Default::default(),
        lock_mode: LockMode::Init,
        limits: Default::default(),
    }
}

#[test]
fn source_locations_and_save_boundary() {
    let plan = compile_test_file("tests/fixtures/pattern-test/main.test.ts").unwrap();
    let steps = &plan.tests[0].steps;
    assert_eq!(steps[3].line, 13);
    assert_eq!(
        steps[3].source,
        "ben.sends(tasting.vote, ({ read }) => ({\n      flavor: read(tasting.flavors)[0],\n    }))"
    );
    assert_eq!(plan.patterns["main.tsx"].modules.len(), 1);
    assert!(matches!(
        compile_in_process(&request(SOURCE.into())),
        CompileResponse::Rejected(_)
    ));
}

fn vote_with_choice(choice: &str) -> CompileRequest {
    let mut source = request(
        SOURCE
            .replace("flavor: read", &format!("choice: {choice}, flavor: read"))
            .replace(
                r#"{ flavor: "fig" }"#,
                r#"{ flavor: "fig", choice: "skip" } as const"#,
            ),
    );
    let main = source.modules.get_mut("main.tsx").unwrap();
    *main = main.replace("Vote = {", r#"Vote = { choice: "pick" | "skip";"#);
    source
}

#[test]
fn a_const_literal_in_a_read_callback_keeps_its_union_case() {
    use commonfabric_core_ir::pattern_test::{Action, Expr};
    let plan = compile_test_bundle(&vote_with_choice("'pick' as const")).unwrap();
    let steps = &plan.tests[0].steps;
    let Action::Send(_, _, Expr::Record(event), ..) = &steps[3].action else {
        panic!("expected a vote");
    };
    assert!(matches!(&event["choice"], Expr::String(s) if s == "pick"));
    assert!(matches!(&event["flavor"], Expr::Index(..)));
    let errors = compile_test_bundle(&vote_with_choice("'typo' as const")).unwrap_err();
    assert_eq!(errors[0].rule, "LIFE-78");
    assert!(errors[0].message.contains("pick"), "{errors:?}");
}

#[test]
fn const_literals_in_expectations_keep_their_context() {
    for value in [
        "[{ votes: 1 }] as const",
        "[{ votes: 1 as const }]",
        "[{ votes: -1 as const }]",
        "[{ votes: -1 }] as const",
        "rows => (-0 as const) === 0",
        "rows => (false as const) || rows.length === (1 as const)",
    ] {
        let source = SOURCE.replace(r#"[{ name: "plum", votes: 1 }]"#, value);
        compile_test_bundle(&request(source)).unwrap();
    }
}

#[test]
fn a_deep_const_literal_still_hits_the_nesting_limit() {
    let nested = format!("{}1{} as const", "[".repeat(129), "]".repeat(129));
    let errors = compile_test_bundle(&vote_with_choice(&nested)).unwrap_err();
    assert_eq!(errors[0].rule, "D16");
}

#[test]
fn rejected_before_execution() {
    for (from, to, line, message) in [
        ("countedOnce =", "countedOnce: number =", 4, "omit"),
        ("(t) =>", "(t: string) =>", 4, "test parameter"),
        ("(t) =>", "(t): string =>", 4, "test function"),
        ("ada =", "ada: number =", 5, "omit"),
        ("tasting =", "tasting: number =", 7, "omit"),
        ("({ read }) =>", "({ read }: number) =>", 13, "unannotated"),
        ("({ read }) =>", "({ read }): number =>", 13, "Number"),
        (
            "[{ name: \"plum\", votes: 1 }]",
            "(rows: string) => true",
            17,
            "unannotated",
        ),
        (
            "[{ name: \"plum\", votes: 1 }]",
            "rows => rows.every((row: number) => true)",
            17,
            "unannotated",
        ),
        (
            "[{ name: \"plum\", votes: 1 }]",
            "rows => rows.every((row): string => true)",
            17,
            "String",
        ),
        ("votes: 1", "votes: (1 as string)", 17, "pure"),
        ("votes: 1", "votes: false as const", 17, "Number"),
        ("votes: 1", "votes: (1 + 1) as const", 17, "literal"),
        ("votes: 1", "votes: -(1 + 1) as const", 17, "literal"),
        ("votes: 1", "votes: +1 as const", 17, "literal"),
        ("flavor: \"fig\"", "flavor: -1 as const", 16, "String"),
        ("votes: 1", "votes: (1 as const) as string", 17, "pure"),
        ("votes: 1", "votes: (1 as string) as const", 17, "literal"),
        ("votes: 1", "votes: 1 as any", 17, "pure"),
        ("votes: 1", "votes: 1 as const<string>", 17, "pure"),
        ("votes: 1", "votes: 1 as const as const", 17, "literal"),
        (
            "read(tasting.flavors)[0]",
            "read(tasting.flavors)[0] as const",
            14,
            "literal",
        ),
        ("{ flavor: \"fig\" }", "{} as const", 16, "missing field"),
        (
            "{ flavor: \"fig\" }",
            "{ flavor: undefined } as const",
            16,
            "literal",
        ),
        (
            "{ flavor: \"fig\" }",
            "{ other: 'fig' } as const",
            16,
            "unknown field",
        ),
        (
            "[{ name: \"plum\", votes: 1 }]",
            "rows => (-1 as const) === (1 as const)",
            17,
            "no overlap",
        ),
        (
            "[{ name: \"plum\", votes: 1 }]",
            "rows => 1 === 2",
            17,
            "no overlap",
        ),
        (
            "[{ name: \"plum\", votes: 1 }]",
            "rows => true !== false",
            17,
            "no overlap",
        ),
        (
            "[{ name: \"plum\", votes: 1 }]",
            "rows => 'one' === 'two'",
            17,
            "no overlap",
        ),
        (
            "tasting.tally, [{ name: \"plum\", votes: 1 }]",
            "button('Add flavor').authorshipState, 'verfied'",
            17,
            "verified",
        ),
        ("hours: 25", "hours: 25, hours: 1", 18, "duplicate"),
        (".vote,", ".vtoe,", 13, "vtoe"),
        ("flavor: \"fig\"", "flavor: 42", 16, "String"),
        ("flavor: \"fig\"", "taste: \"fig\"", 16, "taste"),
        ("tasting.tally", "tasting.counts", 17, "counts"),
        ("votes: 1 }])", "votes: 1 }]).given({x:1})", 17, "given"),
        ("./main.tsx", "npm:fake", 2, "import only"),
        ("hours: 25", "weeks: 1", 18, "duration"),
        ("votes: 1", "votes: false", 17, "Number"),
        (
            "read(tasting.flavors)[0]",
            "read(tasting.tally)[0].votes",
            14,
            "String",
        ),
        (
            "read(tasting.flavors)[0]",
            "fetch('https://example.org')",
            14,
            "pure",
        ),
        (
            "tasting.vote, { flavor: \"fig\" }",
            "tasting.vote, {}",
            16,
            "missing field",
        ),
        ("tasting.tally", "tasting.suggest", 17, "not readable"),
    ] {
        let errors = compile_test_bundle(&request(SOURCE.replacen(from, to, 1))).unwrap_err();
        let d = &errors[0];
        assert_eq!((&*d.file, d.line), ("main.test.tsx", line), "{d:?}");
        assert!(d.column > 0 && d.message.contains(message), "{d:?}");
    }
}

#[test]
fn a_local_test_bounds_each_pattern_and_the_combined_work() {
    use commonfabric_core_compiler::pattern_test::compile_test_sources;
    // Expanding one long calculation into many outputs costs more than
    // sharing the source text of a handful of small tests.
    let scenario = |patterns: usize, outputs: usize| {
        let mut source = String::from(
            r#"import { pattern, type PatternState } from '@commonfabric/pattern-language';
export default pattern((s: PatternState<{ n: number }>) => {
  const k0 = s.n + 1;
"#,
        );
        for i in 1..=150 {
            source.push_str(&format!("  const k{i} = k{} + 1;\n", i - 1));
        }
        source.push_str("  return {");
        for i in 0..outputs {
            source.push_str(&format!("out{i}: k150,"));
        }
        source.push_str("};\n});");
        let mut test = String::from("import {test} from '@commonfabric/pattern-language/test';\n");
        let mut modules = std::collections::BTreeMap::new();
        for i in 0..patterns {
            modules.insert(format!("app{i}.ts"), source.clone());
            test.push_str(&format!("import App{i} from './app{i}.ts';\n"));
        }
        test.push_str(
            r#"export const check = test("shared", t => {
          const owner = t.owner("Ada");
          const app = App0({n: 0});
          return [owner.sees(app.out0, 151)];
        });"#,
        );
        modules.insert("main.test.ts".into(), test);
        compile_test_sources("main.test.ts".into(), modules)
    };
    scenario(2, 135).unwrap();
    for errors in [scenario(1, 280).unwrap_err(), scenario(4, 135).unwrap_err()] {
        assert_eq!(errors[0].message, "work budget exhausted");
    }
}
