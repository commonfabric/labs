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
