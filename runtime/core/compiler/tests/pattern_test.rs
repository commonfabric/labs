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
fn a_press_has_a_place_inside_the_control() {
    use commonfabric_core_ir::pattern_test::{Action, Activation, Expr};
    let press = |place: &str| {
        let step = format!("ada.presses(button(\"Add flavor\"), {place}),\n    wait(");
        let source = SOURCE.replacen("wait(", &step, 1);
        compile_test_bundle(&request(source))
    };
    let actions = |place: &str| {
        let plan = press(place).unwrap();
        let steps = plan.tests.into_iter().next().unwrap().steps;
        steps
            .into_iter()
            .map(|step| step.action)
            .collect::<Vec<_>>()
    };
    assert!(actions("{ at: [0.25, 1] }").iter().any(|action| matches!(
        action,
        Action::Activate(_, _, Activation::Press(Some([x, y]))) if (*x, *y) == (0.25, 1.0)
    )));
    // A press that is refused goes with the control's selector.
    let refused = actions("{ at: [0, 0.5] }).refused(\"handler\"");
    assert!(refused.iter().any(|action| matches!(
        action,
        Action::Send(_, _, Expr::Record(selector), ..)
            if selector.contains_key("x") && selector.contains_key("y")
    )));
    for place in [
        "0.5",
        "{}",
        "{ at: 0.5 }",
        "{ at: [0.5] }",
        "{ at: [0.5, 1.5] }",
        "{ at: [0.5, half] }",
        "{ from: [0.5, 0.5] }",
        "{ at: [0.5, 0.5], count: 2 }",
    ] {
        let errors = press(place).unwrap_err();
        assert!(
            errors[0].message.contains("write the place"),
            "{place}: {errors:?}"
        );
    }
}

#[test]
fn a_mocked_answer_has_a_status_and_headers() {
    use commonfabric_core_ir::pattern_test::{Action, Reply};
    let mocked = |answer: &str| {
        let source = SOURCE.replacen("wait(", &format!("mock(\"http\", {answer}),\n    wait("), 1);
        let source = source.replace("import {", "import { mock,");
        compile_test_bundle(&request(source))
    };
    let reply = |answer: &str| {
        let plan = mocked(answer).unwrap();
        let steps = plan.tests.into_iter().flat_map(|test| test.steps);
        steps
            .map(|step| step.action)
            .find_map(|action| match action {
                Action::Mock(sink, reply) => Some((sink, reply)),
                _ => None,
            })
            .unwrap()
    };
    let sent = |body: &str, status, headers: &[(&str, &str)]| {
        let headers = headers.iter().map(|(k, v)| (k.to_string(), v.to_string()));
        let reply = Reply {
            body: body.into(),
            status,
            headers: headers.collect(),
        };
        ("http".to_string(), Ok(reply))
    };
    assert_eq!(reply(r#"{ ok: "yes" }"#), sent("yes", 200, &[]));
    assert_eq!(
        reply(r#"{ ok: "", status: 429, headers: { "Retry-After": "30", link: "</2>" } }"#),
        sent("", 429, &[("link", "</2>"), ("retry-after", "30")]),
    );
    assert_eq!(
        reply(r#"{ error: "Timeout" }"#),
        ("http".to_string(), Err("Timeout".to_string())),
    );
    let shape = "expected `ok` with an optional `status` and `headers`, or `error`";
    for (answer, message) in [
        ("{}", shape),
        ("{ ok: 'a', error: 'b' }", shape),
        ("{ ok: 'a', ok: 'b' }", shape),
        ("{ ok: 'a', other: 'b' }", shape),
        ("{ ...{ ok: 'a' } }", shape),
        ("{ ['o' + 'k']: 'a' }", shape),
        ("{ ok: 'a', headers: { ...{} } }", shape),
        ("{ ok: 'a', status: 99 }", "a status from 200 to 599"),
        ("{ ok: 'a', status: 200.5 }", "a status from 200 to 599"),
        ("{ ok: 'a', headers: 'b' }", "expected the headers by name"),
        (
            "{ ok: 'a', headers: { a: 'b\\n' } }",
            "a header is one line",
        ),
        (
            "{ ok: 'a', headers: { a: 'b', A: 'c' } }",
            "case does not matter",
        ),
    ] {
        let errors = mocked(answer).unwrap_err();
        assert!(errors[0].message.contains(message), "{answer}: {errors:?}");
    }
}
