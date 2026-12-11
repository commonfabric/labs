use commonfabric_core_engine::{CompiledPlan, evaluate};
use serde_json::{Value, json};

fn plan() -> Value {
    json!({
        "tables": {
            "notes": {"fields":{"issuer":"string", "body":"string", "rank":"integer"},
                      "write":"issuer", "read":"issuer"},
            "items":{"fields":{"label":"string", "score":"integer"},"write":"owner"}
        },
        "initial": {"items":{"a":{"label":"green","score":4},
                             "b":{"label":"green","score":2},
                             "c":{"label":"red","score":2}}},
        "events": {
            "write": [{
                "op":"put","table":"notes",
                "key":{"$":"key","parts":[{"$":"actor"},{"$":"eventId"}]},
                "fields":{"body":{"$":"trim","value":{"$":"arg","name":"body"}},"rank":1}
            }],
            "unsafeDelete": [{
                "op":"delete","table":"notes","key":{"$":"arg","name":"key"}
            }],
            "atomicFailure": [
                {"op":"put","table":"items","key":"new","fields":{"label":"green","score":12}},
                {"op":"require","test":false}
            ]
        },
        "view":{
            "notes":{"$":"rows","table":"notes","project":["$key","body","issuer"]},
            "groups":{"$":"groupCount","rows":{"$":"rows","table":"items"},"field":"label"},
            "ranked":{"$":"sort","sort":[{"field":"score","desc":true}],"rows":{
                "$":"map","rows":{"$":"rows","table":"items"},"value":{
                    "score":{"$":"item","field":"score"},"id":{"$":"item","field":"$key"}
                }
            }}
        }
    })
}

fn request(op: &str, plan: Value, snapshot: Value, actor: &str, role: &str) -> Value {
    json!({
        "op": op, "plan":plan,"snapshot":snapshot,
        "actor":{"id":actor,"role":role}
    })
}

#[test]
fn authored_reasons_require_a_request_only_execution_prefix() {
    let run = |steps| {
        let mut plan = plan();
        plan["events"]["check"] = steps;
        let mut call = request("event", plan, json!({}), "ada", "writer");
        call["event"] = json!("check");
        call["id"] = json!("request");
        call["args"] = json!({"accept":false});
        evaluate(call)
    };
    let guard =
        json!({"op":"require","test":{"$":"arg","name":"accept"},"reason":"Choose a destination"});
    let direct = run(json!([guard]));
    assert_eq!(
        direct["error"],
        json!({"code":"refused","message":"Choose a destination"})
    );
    let read = json!({"op":"require","test":{"$":"not","value":{"$":"exists","table":"notes","key":"missing"}}});
    for steps in [
        json!([read, guard]),
        json!([{"op":"if","test":true,"then":[guard],"else":[]}]),
    ] {
        assert_eq!(
            run(steps)["error"],
            json!({"code":"refused","message":"Event precondition failed"})
        );
    }
    for reason in [
        Value::Null,
        json!(""),
        json!({"$":"arg","name":"accept"}),
        json!("💙".repeat(129)),
    ] {
        assert_eq!(
            run(json!([{"op":"require","test":false,"reason":reason}]))["error"]["code"],
            "invalid_plan"
        );
    }
}

#[test]
fn initializes_and_orders_projected_rows_and_counts() {
    let result = evaluate(request("initialize", plan(), json!({}), "ada", "owner"));
    assert_eq!(result["ok"], true);
    assert_eq!(result["patches"].as_array().unwrap().len(), 3);
    assert_eq!(
        result["view"]["groups"],
        json!([{"key":"green","count":2},{"key":"red","count":1}])
    );
    assert_eq!(
        result["view"]["ranked"],
        json!([{"id":"a","score":4},{"id":"b","score":2},{"id":"c","score":2}])
    );
}

#[test]
fn stamps_issuer_and_filters_private_rows() {
    let mut create = request("event", plan(), json!({}), "ada", "writer");
    create["event"] = json!("write");
    create["id"] = json!("id1");
    create["args"] = json!({"body":" hello ","issuer":"bea"});
    let reply = evaluate(create);
    assert_eq!(reply["ok"], true);
    let key = "[\"ada\",\"id1\"]";
    let row = json!({"body":"hello","issuer":"ada","rank":1});
    assert_eq!(
        reply["patches"],
        json!([{"table":"notes","key":key,"row":row}])
    );
    let snapshot = json!({"notes":{key:row}});
    let read = evaluate(request("read", plan(), snapshot.clone(), "bea", "writer"));
    let absent = evaluate(request("read", plan(), json!({}), "bea", "writer"));
    assert_eq!(read["snapshot"], json!({"items":{}, "notes":{}}));
    assert_eq!(read, absent);
    assert_eq!(read["view"]["notes"], json!([]));

    for state in [snapshot, json!({})] {
        let mut remove = request("event", plan(), state, "bea", "writer");
        remove["event"] = json!("unsafeDelete");
        remove["args"] = json!({"key":key});
        let reply = evaluate(remove);
        assert_eq!(reply["error"]["code"], "refused");
        assert!(reply.get("patches").is_none());
    }
}

#[test]
fn refuses_readers_and_discards_earlier_patches_when_event_fails() {
    for role in ["owner", "writer", "reader"] {
        let mut dispatch = request("event", plan(), json!({}), "ada", role);
        dispatch["event"] = json!("atomicFailure");
        let reply = evaluate(dispatch);
        assert_eq!(reply["error"]["code"], "refused");
        assert!(reply.get("patches").is_none());
        assert!(reply.get("snapshot").is_none());
    }
}

#[test]
fn rejects_invalid_branches_and_issuer_spoofs_before_use() {
    let mut invalid = plan();
    invalid["events"]["unused"] = json!([{
        "op":"if","test":true,"then":[],"else":[{
            "op":"put","table":"notes","key":"unused","fields":{"issuer":"spoof"}
        }]
    }]);
    let reply = evaluate(request("read", invalid, json!({}), "ada", "owner"));
    assert_eq!(reply["error"]["code"], "invalid_plan");
    let mut invalid = plan();
    invalid["view"]["notes"]["project"] = json!(["unknown"]);
    let reply = evaluate(request("read", invalid, json!({}), "ada", "owner"));
    assert_eq!(reply["error"]["code"], "invalid_plan");
}

#[test]
fn installs_once_and_matches_one_shot_for_each_actor() {
    let program = CompiledPlan::compile(plan()).unwrap();
    assert!(!program.all_rows_visible());
    let mut open = plan();
    open["tables"]["notes"]["read"] = json!("all");
    assert!(CompiledPlan::compile(open).unwrap().all_rows_visible());

    for role in ["owner", "writer", "reader"] {
        let complete = request("initialize", plan(), json!({}), "ada", role);
        let mut turn = complete.clone();
        turn.as_object_mut().unwrap().remove("plan");
        assert_eq!(program.evaluate(turn), evaluate(complete));
    }
}

#[test]
fn emits_only_final_changes_for_each_row() {
    let mut program = plan();
    program["events"]["roundTrip"] = json!([
        {"op":"put","table":"items","key":"a","fields":{"label":"green","score":4}},
        {"op":"delete","table":"items","key":"absent"},
        {"op":"delete","table":"items","key":"a"},
        {"op":"put","table":"items","key":"a","fields":{"label":"green","score":4}},
        {"op":"put","table":"items","key":"temporary","fields":{"label":"red","score":1}},
        {"op":"delete","table":"items","key":"temporary"}
    ]);
    let snapshot = program["initial"].clone();
    let mut turn = request("event", program.clone(), snapshot.clone(), "ada", "owner");
    turn["event"] = json!("roundTrip");
    let reply = evaluate(turn);
    assert_eq!(reply["ok"], true);
    assert_eq!(reply["patches"], json!([]));
    assert_eq!(reply["snapshot"]["items"], snapshot["items"]);

    program["events"]["roundTrip"]
        .as_array_mut()
        .unwrap()
        .extend([
            json!({"op":"put","table":"items","key":"a","fields":{"score":5}}),
            json!({"op":"put","table":"items","key":"a","fields":{"score":6}}),
        ]);
    let mut turn = request("event", program, snapshot, "ada", "owner");
    turn["event"] = json!("roundTrip");
    let reply = evaluate(turn);
    assert_eq!(reply["ok"], true);
    assert_eq!(
        reply["patches"],
        json!([{"table":"items","key":"a","row":{"label":"green","score":6}}])
    );
}

#[test]
fn public_exports_require_an_executable_bounded_storage_window() {
    let mut plan = json!({
        "tables":{"rows":{"fields":{"label":"string","number":"integer"},"read":"all","write":"writer"}},
        "events":{},
        "view":{"rows":{"$":"rows","table":"rows","project":["label","number"],
                 "sort":[{"field":"number"}],"limit":2}}
    });
    let installed = |value: &Value| CompiledPlan::compile(value.clone()).unwrap();
    assert!(installed(&plan).public_export_schema("rows").is_some());
    plan["view"]["rows"]["sort"][0]["field"] = json!("label");
    assert!(installed(&plan).public_export_schema("rows").is_none());
    plan["view"]["rows"]["sort"][0]["field"] = json!("number");
    plan["view"]["rows"]
        .as_object_mut()
        .unwrap()
        .remove("limit");
    assert!(installed(&plan).public_export_schema("rows").is_none());
}

#[test]
fn scheduled_intent_exists_only_after_a_successful_public_handler() {
    let proposal = json!({"op":"schedule","sink":"loopback","site":"a".repeat(64),"payload":{"$":"arg","name":"text"}});
    let mut plan = json!({
        "tables":{"messages":{"fields":{"text":"string"},"read":"all","write":"writer"}},
        "events":{"send":[proposal.clone(),{"op":"require","test":{"$":"arg","name":"ok"}}]},
        "view":{"$":"rows","table":"messages"}
    });
    let mut turn = request("event", plan.clone(), json!({}), "ada", "writer");
    turn["event"] = json!("send");
    turn["args"] = json!({"ok":true,"text":"explicit"});
    assert_eq!(
        evaluate(turn.clone())["scheduledEffect"],
        json!({"site":"a".repeat(64),"payload":"explicit"})
    );
    let mut typed = turn.clone();
    typed["plan"]["events"]["send"][0]["sink"] = json!("loopback-record");
    assert_eq!(
        evaluate(typed.clone())["scheduledEffect"],
        json!({"site":"a".repeat(64),"payload":"explicit","sink":"loopback-record"})
    );
    typed["plan"]["events"]["send"][0]["sink"] = json!("unknown");
    assert!(CompiledPlan::compile(typed["plan"].take()).is_err());
    for (okay, text) in [(false, json!("explicit")), (true, json!(15))] {
        turn["args"] = json!({"ok":okay,"text":text});
        let refused = evaluate(turn.clone());
        assert_eq!(refused["ok"], false);
        assert!(refused.get("scheduledEffect").is_none());
    }
    let valid = plan.clone();
    plan["tables"]["messages"]["read"] = json!("issuer");
    assert!(CompiledPlan::compile(plan).is_err());
    let mut plan = valid.clone();
    plan["events"]["send"] = json!([{"op":"if","test":true,"then":[proposal.clone()],"else":[]}]);
    assert!(CompiledPlan::compile(plan).is_err());
    let mut plan = valid;
    plan["events"]["send"][0]["payload"] = json!({"$":"actor"});
    assert!(CompiledPlan::compile(plan).is_err());
}

#[test]
fn admission_time_is_available_only_to_timed_events_with_a_valid_host_value() {
    let mut untimed_view = plan();
    untimed_view["view"]["nested"] = json!({"record":[{"$":"time"}]});
    assert_eq!(
        CompiledPlan::compile(untimed_view).err().as_deref(),
        Some("Admission time is available only in events"),
    );

    let mut timed = plan();
    timed["events"]["write"][0]["fields"]["rank"] = json!({"$":"time"});
    let installed = CompiledPlan::compile(timed.clone()).unwrap();
    assert!(installed.event_uses_admission_time("write"));
    assert!(!installed.event_uses_admission_time("unsafeDelete"));
    assert!(!installed.event_uses_admission_time("absent"));

    let mut event = request("event", timed, json!({}), "ada", "writer");
    event["event"] = json!("write");
    event["id"] = json!("id1");
    event["args"] = json!({"body":"time witness"});
    assert_eq!(
        evaluate(event.clone())["error"],
        json!({"code":"invalid_value","message":"Trusted admission time is required"}),
    );
    for invalid in [-1, 1_i64 << 53] {
        event["time"] = json!(invalid);
        assert_eq!(evaluate(event.clone())["error"]["code"], "invalid_value");
    }
    struct EmptyRows;
    impl commonfabric_core_engine::RowSource for EmptyRows {
        fn seek(&self, _: &str, _: &str) -> Result<Option<serde_json::Map<String, Value>>, String> {
            Ok(None)
        }

        fn scan(
            &self,
            _: &str,
        ) -> Result<std::collections::BTreeMap<String, serde_json::Map<String, Value>>, String>
        {
            panic!("the timed point write must not scan")
        }
    }
    let args = json!({"body":"time witness","time":123});
    let args = args.as_object().unwrap();
    let run_with_stamp = |time| {
        installed.event_on(
            &EmptyRows,
            "ada",
            "writer",
            "write",
            args,
            commonfabric_core_engine::EventStamp {
                allocation: "id1",
                time,
                random_seed: None,
            },
        )
    };
    assert_eq!(run_with_stamp(None)["error"]["code"], "invalid_value");
    for time in [0, 1_734_000_000_000i64] {
        event["time"] = json!(time);
        let first = evaluate(event.clone());
        assert_eq!(first["ok"], true);
        assert_eq!(first["patches"][0]["row"]["rank"], time);
        assert_eq!(first, evaluate(event.clone()));
        assert_eq!(run_with_stamp(Some(time))["patches"], first["patches"]);
    }
}

#[test]
fn stored_patch_comparison_keeps_signed_zero_without_changing_language_equality() {
    let plan = json!({
        "tables":{"measurements":{"write":"writer","fields":{"data":"json"}}},
        "initial":{},
        "events":{"save":[{"op":"put","table":"measurements","key":"same",
            "fields":{"data":{"$":"arg","name":"data"}}}]},
        "view":{"sameNumber":{"$":"eq","left":-0.0,"right":0.0}}
    });
    for (previous, next) in [(-0.0f64, 0.0f64), (0.0, -0.0)] {
        let mut turn = request(
            "event",
            plan.clone(),
            json!({
                "measurements":{"same":{"data":{"sample":[{"n":previous}]}}}
            }),
            "writer",
            "writer",
        );
        turn["event"] = json!("save");
        turn["args"] = json!({"data":{"sample":[{"n":next}]}});
        let changed = evaluate(turn.clone());
        assert_eq!(changed["ok"], true, "{changed}");
        assert_eq!(changed["view"]["sameNumber"], true);
        assert_eq!(
            changed["patches"][0]["row"]["data"]["sample"][0]["n"]
                .as_f64()
                .unwrap()
                .to_bits(),
            next.to_bits(),
        );
        turn["args"]["data"]["sample"][0]["n"] = json!(previous);
        assert_eq!(evaluate(turn)["patches"], json!([]));
    }
}

#[test]
fn utc_day_requires_a_valid_host_stamp_and_accepts_the_unix_epoch() {
    let mut source = plan();
    source["view"]["day"] = json!({"$":"utcDay"});
    source["events"]["write"][0]["fields"]["rank"] = json!({"$":"utcDay"});
    let installed = std::sync::Arc::new(CompiledPlan::compile(source.clone()).unwrap());
    assert!(installed.event_uses_admission_time("write"));
    assert!(installed.view_inputs().time_bucket);

    for (op, role) in [
        ("initialize", "owner"),
        ("read", "writer"),
        ("event", "writer"),
    ] {
        let mut turn = request(op, source.clone(), json!({}), "ada", role);
        if op == "event" {
            turn["event"] = json!("write");
            turn["id"] = json!("stamped");
            turn["args"] = json!({"body":"clock witness","time":0});
        }
        for time in [
            None,
            Some(Value::Null),
            Some(json!(-1)),
            Some(json!(1_i64 << 53)),
        ] {
            if let Some(time) = time {
                turn["time"] = time;
            }
            let reply = evaluate(turn.clone());
            assert_eq!(reply["error"]["code"], "invalid_value", "{reply}");
            assert!(reply.get("patches").is_none());
        }
        for time in [json!("0"), json!(true), json!(0.5)] {
            turn["time"] = time;
            assert_eq!(evaluate(turn.clone())["error"]["code"], "invalid_request");
        }
        for (time, day) in [(0, 0), (86_399_999, 0), (86_400_000, 1)] {
            turn["time"] = json!(time);
            let reply = evaluate(turn.clone());
            assert_eq!(reply["ok"], true, "{reply}");
            assert_eq!(reply["view"]["day"], day);
            if op == "event" {
                assert_eq!(reply["patches"][0]["row"]["rank"], day);
            }
        }
    }

    let missing = installed.prepare_view(json!({}), "writer").unwrap();
    assert_eq!(
        missing.read("ada", "writer", false)["error"]["code"],
        "invalid_value"
    );
    let epoch = installed
        .prepare_timed_view(json!({}), "writer", Some(0))
        .unwrap();
    assert_eq!(epoch.read("ada", "writer", false)["view"]["day"], 0);
}

#[test]
fn numeric_folds_share_fuel_within_an_event_but_not_across_events() {
    let fold = |field| {
        json!({
            "$":"numberSum", "rows":{"$":"rows","table":"ledger"}, "field":field,
        })
    };
    let require_fold = |field| {
        json!({
            "op":"require",
            "test":{"$":"eq","left":{"$":"eq","left":fold(field),"right":0},"right":false},
        })
    };
    let plan = json!({
        "tables":{
            "ledger":{"fields":{"credit":"integer","debit":"integer"},"write":"writer","read":"all"},
            "marks":{"fields":{"set":"boolean"},"write":"writer","read":"all"}
        },
        "events":{"burn":[
            {"op":"put","table":"marks","key":"mark","fields":{"set":true}},
            require_fold("credit"), require_fold("debit")
        ]},
        "view":{"credit":fold("credit"),"debit":fold("debit")}
    });
    let snapshot = |count| {
        let ledger = (0..count)
            .map(|key| (format!("row{key}"), json!({"credit":1,"debit":1})))
            .collect::<serde_json::Map<String, Value>>();
        json!({"ledger":ledger})
    };
    // A reducer step uses 20 units including its charge and the
    // interpreter's entry, instruction, 16-byte addition, and exit.
    for (count, succeeds) in [(3_276, true), (3_277, false), (3_276, true)] {
        let mut run = request("event", plan.clone(), snapshot(count), "ada", "writer");
        run["event"] = json!("burn");
        let reply = evaluate(run);
        assert_eq!(reply["ok"], succeeds, "{reply}");
        if succeeds {
            assert_eq!(reply["patches"][0]["row"]["set"], true, "{reply}");
        } else {
            assert_eq!(reply["error"]["code"], "fuel_exhausted", "{reply}");
            assert!(reply.get("patches").is_none());
        }
    }
    let view = evaluate(request("read", plan, snapshot(4_096), "ada", "writer"));
    assert_eq!(view["view"], json!({"credit":4096.0,"debit":4096.0}));
}

#[test]
fn rollup_is_bounded_and_aggregates_only_the_viewers_rows() {
    let mut authored = plan();
    authored["events"] = json!({});
    authored["tables"]["notes"]["fields"]["ordinal"] = json!("integer");
    authored["view"]["rollup"] = json!({
        "$":"rollup","rows":{"$":"rows","table":"notes"},
        "key":"body","totals":["rank"],"sort":[{"field":"count","desc":true},{"field":"rank","desc":true}],
        "tie":"ordinal","inputLimit":5,"limit":3
    });
    let stored = json!({"notes":{
        "[\"ada\",\"a\"]":{"issuer":"ada","body":"red","rank":4,"ordinal":5},
        "[\"ada\",\"b\"]":{"issuer":"ada","body":"red","rank":1,"ordinal":3},
        "[\"ada\",\"c\"]":{"issuer":"ada","body":"blue","rank":5,"ordinal":2},
        "[\"ada\",\"d\"]":{"issuer":"ada","body":"green","rank":5,"ordinal":1},
        "[\"bea\",\"e\"]":{"issuer":"bea","body":"red","rank":100,"ordinal":0}
    }});
    let reply = evaluate(request(
        "read",
        authored.clone(),
        stored.clone(),
        "ada",
        "reader",
    ));
    assert_eq!(reply["ok"], true, "{reply}");
    assert_eq!(
        reply["view"]["rollup"],
        json!([
            {"$key":"red","count":2,"rank":5},
            {"$key":"green","count":1,"rank":5},
            {"$key":"blue","count":1,"rank":5}
        ])
    );
    assert_eq!(
        evaluate(request(
            "read",
            authored.clone(),
            stored.clone(),
            "bea",
            "reader"
        ))["view"]["rollup"],
        json!([{"$key":"red","count":1,"rank":100}])
    );
    assert_eq!(
        evaluate(request(
            "read",
            authored.clone(),
            stored.clone(),
            "elsewhere",
            "reader"
        ))["view"]["rollup"],
        json!([])
    );
    authored["view"]["rollup"]["inputLimit"] = json!(3);
    assert_eq!(
        evaluate(request(
            "read",
            authored.clone(),
            stored.clone(),
            "ada",
            "reader"
        ))["error"]["code"],
        "range_error"
    );
    authored["view"]["rollup"]["totals"] = json!(["body"]);
    assert!(CompiledPlan::compile(authored).is_err());
}

#[test]
fn relation_quantifiers_use_only_visible_rows_and_check_inputs() {
    let quantified = json!({
        "tables":{
            "audits":{"write":"issuer","read":"issuer",
                "fields":{"issuer":"string","flag":"boolean"}},
            "labels":{"write":"writer","fields":{"issuer":"string"}}
        },
        "events":{},
        "view":{
            "some":{"$":"quantify","table":"audits","field":"flag","value":true,"all":false,"unequal":false},
            "every":{"$":"quantify","table":"audits","field":"flag","value":false,"all":true,"unequal":true},
            "mine":{"$":"quantify","table":"audits","field":"issuer","value":{"$":"actor"},"all":false,"unequal":false},
            "label":{"$":"quantify","table":"labels","field":"issuer","value":"ordinary string","all":false,"unequal":false}
        },
        "viewInputs":{"relations":{"audits":"issuer","labels":"public"},"timeBucket":false,"request":false,"viewer":true}
    });
    let rows = json!({
        "audits":{"[\"ada\",1]":{"issuer":"ada","flag":true},
                  "[\"bea\",1]":{"issuer":"bea","flag":false}},
        "labels":{"gauge":{"issuer":"ordinary string"}}
    });
    for (actor, expected) in [
        (
            "ada",
            json!({"some":true,"every":true,"mine":true,"label":true}),
        ),
        (
            "bea",
            json!({"some":false,"every":false,"mine":true,"label":true}),
        ),
        (
            "cy",
            json!({"some":false,"every":true,"mine":false,"label":true}),
        ),
    ] {
        assert_eq!(
            evaluate(request(
                "read",
                quantified.clone(),
                rows.clone(),
                actor,
                "reader"
            ))["view"],
            expected
        );
    }
    let mut missing = quantified.clone();
    missing["viewInputs"]["relations"]
        .as_object_mut()
        .unwrap()
        .remove("audits");
    let mut incompatible = quantified.clone();
    incompatible["view"]["some"]["value"] = json!("true");
    let mut mistaken_principal = quantified;
    mistaken_principal["view"]["mine"]["value"] = json!("ada");
    for refused in [missing, incompatible, mistaken_principal] {
        assert_eq!(
            evaluate(request("read", refused, rows.clone(), "ada", "reader"))["error"]["code"],
            json!("invalid_plan")
        );
    }
}

#[test]
fn string_scalars_follow_utf16_and_reject_invalid_operands() {
    let mut source = plan();
    source["view"] = json!({
        "length": {"$":"stringLength", "value":"a🪴b"},
        "offset": {"$":"stringMatch", "method":"indexOf", "value":"a🪴b", "needle":"b", "position":2},
        "clampedEmpty": {"$":"stringMatch", "method":"indexOf", "value":"a🪴b", "needle":"", "position":2},
        "prefix": {"$":"stringMatch", "method":"startsWith", "value":"a🪴b", "needle":"🪴", "position":1.9},
        "suffix": {"$":"stringMatch", "method":"endsWith", "value":"a🪴b", "needle":"🪴", "position":2}
    });
    let read = |plan| evaluate(request("read", plan, json!({}), "ada", "reader"));
    let valid = read(source.clone());
    assert_eq!(
        valid["view"],
        json!({"length":4, "offset":3, "clampedEmpty":2, "prefix":true, "suffix":false})
    );
    source["view"]["offset"]["position"] = json!("2");
    assert_eq!(read(source.clone())["error"]["code"], "invalid_value");
    source["view"]["offset"]["method"] = json!("localeCompare");
    assert_eq!(read(source)["error"]["code"], "invalid_plan");
}

#[test]
fn handler_captures_read_staged_writes_without_reloading_the_prior_value() {
    use commonfabric_core_engine::{EventStamp, RowSource};
    use serde_json::Map;
    use std::{cell::Cell, collections::BTreeMap};

    struct Stock(Cell<usize>);
    impl RowSource for Stock {
        fn seek(&self, table: &str, key: &str) -> Result<Option<Map<String, Value>>, String> {
            Ok(if (table, key) == ("stock", "notebook") {
                self.0.set(self.0.get() + 1);
                Some(Map::from_iter([("units".into(), json!(4))]))
            } else {
                None
            })
        }

        fn scan(&self, _: &str) -> Result<BTreeMap<String, Map<String, Value>>, String> {
            panic!("a point capture must not scan")
        }
    }

    let get = json!({"$":"get","table":"stock","key":"notebook","field":"units"});
    let before = json!({"$":"local","slot":0});
    let after = json!({"$":"local","slot":1});
    let source = json!({
        "tables": {
            "stock":{"fields":{"units":"integer"},"write":"writer"},
            "history":{"fields":{"before":"integer","after":"integer"},"write":"writer"}
        },
        "events":{"restock":[
            {"op":"capture","value":get},
            {"op":"put","table":"stock","key":"notebook","fields":{"units":{"$":"arg","name":"units"}}},
            {"op":"if","test":true,"then":[
                {"op":"capture","value":get},
                {"op":"require","test":{"$":"not","value":{"$":"lt","left":after,"right":0}}},
                {"op":"put","table":"history","key":"inbound","fields":{"before":before,"after":after}}
            ],"else":[]}
        ]},
        "view":{}
    });
    let program = CompiledPlan::compile(source.clone()).expect("valid slots");
    let run = |role, units| {
        let rows = Stock(Cell::new(0));
        let reply = program.event_on(
            &rows,
            "ada",
            role,
            "restock",
            json!({"units":units}).as_object().unwrap(),
            EventStamp {
                allocation: "a",
                random_seed: None,
                time: None,
            },
        );
        (reply, rows.0.get())
    };

    let (applied, seeks) = run("writer", 10);
    assert_eq!(applied["ok"], true);
    assert_eq!(seeks, 2, "capture plus the put's before-image");
    assert_eq!(applied["patches"][0]["row"], json!({"before":4,"after":10}));
    assert_eq!(applied["patches"][1]["row"], json!({"units":10}));
    let (refused, _) = run("writer", -1);
    assert_eq!(refused["error"]["code"], "refused");
    assert!(refused.get("patches").is_none());
    let (reader, seeks) = run("reader", 10);
    assert_eq!(reader["error"]["code"], "refused");
    assert_eq!(seeks, 0);

    let mut future_slot = source.clone();
    future_slot["events"]["restock"][0]["value"] = before.clone();
    assert!(CompiledPlan::compile(future_slot).is_err());
    let mut view_slot = source.clone();
    view_slot["view"]["invalid"] = before;
    assert!(CompiledPlan::compile(view_slot).is_err());
    let mut escaped_slot = source;
    escaped_slot["events"]["restock"]
        .as_array_mut()
        .unwrap()
        .push(json!({
            "op":"require","test":{"$":"eq","left":after,"right":10}
        }));
    assert!(CompiledPlan::compile(escaped_slot).is_err());
}

#[test]
fn mutation_decoder_requires_exact_operation_fields() {
    let valid = [
        json!({"op":"capture","value":"old"}),
        json!({"op":"put","table":"items","key":"a","fields":{"label":"green"},"when":null}),
        json!({"op":"delete","table":"items","key":"a","when":false}),
        json!({"op":"require","test":true}),
        json!({"op":"if","test":true,"then":[],"else":[]}),
        json!({"op":"schedule","sink":"loopback","payload":"hello","site":"a".repeat(64)}),
    ];
    for (index, operation) in valid.into_iter().enumerate() {
        let program = |operation| {
            json!({
                "tables":{"items":{"fields":{"label":"string"},"write":"writer"}},
                "events":{"write":[operation]},
                "view":{}
            })
        };
        assert!(CompiledPlan::compile(program(operation.clone())).is_ok());
        let mut unknown = operation.clone();
        unknown["extra"] = Value::Null;
        assert!(
            CompiledPlan::compile(program(unknown)).is_err(),
            "op {index}"
        );
        let mut missing = operation;
        missing
            .as_object_mut()
            .unwrap()
            .remove(["value", "fields", "key", "test", "else", "payload"][index]);
        assert!(
            CompiledPlan::compile(program(missing)).is_err(),
            "op {index}"
        );
    }
}

#[test]
fn iteration_processes_the_entire_bound_or_refuses_with_no_partial_patches() {
    let plan = json!({
        "tables": {"bins":{"fields":{"held":"integer"},"write":"writer"}},
        "events": {"clear":[{"op":"each","table":"bins","steps":[
            {"op":"put","table":"bins","key":{"$":"item","field":"$key"},"fields":{"held":0}}
        ]}]},
        "view":{}
    });
    let make_snapshot = |count: usize| {
        let rows = (0..count)
            .map(|index| (format!("{index:05}"), json!({"held":1})))
            .collect::<serde_json::Map<_, _>>();
        json!({"bins":rows})
    };
    let run = |plan, snapshot, role| {
        let mut event = request("event", plan, snapshot, "writer-a", role);
        event["event"] = json!("clear");
        event["id"] = json!("batch-1");
        evaluate(event)
    };
    let full = run(plan.clone(), make_snapshot(1024), "writer");
    assert_eq!(full["ok"], true);
    let patches = full["patches"].as_array().unwrap();
    assert_eq!(patches.len(), 1024);
    assert!(patches.iter().all(|patch| patch["row"]["held"] == 0));
    for size in [1025, 10_000] {
        let refused = run(plan.clone(), make_snapshot(size), "writer");
        assert_eq!(refused["error"]["code"], "refused");
        assert!(refused.get("patches").is_none());
    }
    let denied = run(plan.clone(), make_snapshot(1), "reader");
    assert_eq!(denied["error"]["code"], "refused");

    struct Bounded;
    impl commonfabric_core_engine::RowSource for Bounded {
        fn seek(&self, _: &str, _: &str) -> Result<Option<serde_json::Map<String, Value>>, String> {
            panic!("a loop must reuse its captured before-image")
        }
        fn scan(
            &self,
            _: &str,
        ) -> Result<std::collections::BTreeMap<String, serde_json::Map<String, Value>>, String>
        {
            panic!("a loop must use the bounded source route")
        }
        fn scan_for_iteration(
            &self,
            table: &str,
            max_rows: usize,
            max_bytes: usize,
        ) -> Result<
            Option<std::collections::BTreeMap<String, serde_json::Map<String, Value>>>,
            String,
        > {
            assert_eq!(
                (table, max_rows, max_bytes),
                ("bins", 1024, 8 * 1024 * 1024)
            );
            Ok(Some(std::collections::BTreeMap::from([(
                "bound".to_owned(),
                serde_json::Map::from_iter([("held".to_owned(), json!(7))]),
            )])))
        }
    }

    let installed = CompiledPlan::compile(plan.clone()).unwrap();
    let reached = installed.event_on(
        &Bounded,
        "writer-a",
        "writer",
        "clear",
        &serde_json::Map::new(),
        commonfabric_core_engine::EventStamp {
            allocation: "loop",
            random_seed: None,
            time: None,
        },
    );
    assert_eq!(
        reached["patches"],
        json!([{"table":"bins","key":"bound","row":{"held":0}}])
    );

    let mut hidden = plan.clone();
    hidden["tables"]["bins"]["read"] = json!("self");
    assert!(CompiledPlan::compile(hidden).is_err());
    let mut unsafe_key = plan.clone();
    unsafe_key["events"]["clear"][0]["steps"][0]["key"] = json!("different");
    assert!(CompiledPlan::compile(unsafe_key).is_err());
    let mut truncated = plan.clone();
    truncated["events"]["clear"][0]["limit"] = json!(1024);
    assert!(CompiledPlan::compile(truncated).is_err());
    let mut escape = plan.clone();
    escape["view"]["invalid"] = json!({"$":"item","field":"held"});
    assert!(CompiledPlan::compile(escape).is_err());
}

#[test]
fn structured_event_paths_are_verified_and_failed_batches_leave_no_patches() {
    let key = json!({"$":"input","path":["key"]});
    let plan = json!({
        "tables":{"items":{"fields":{"count":"integer","memo":"string"},"write":"writer"}},
        "eventInputs":{"apply":{"changes":{"required":true,"shape":{"type":"array","items":{
            "type":"record","fields":{
                "key":{"required":true,"shape":{"type":"string"}},
                "count":{"required":true,"shape":{"type":"integer"}},
                "memo":{"required":false,"shape":{"type":"string"}}
            }
        }}}}},
        "events":{"apply":[{"op":"eachInput","source":{"$":"input","arg":"changes","path":[]},"steps":[
            {"op":"put","table":"items","key":key,"fields":{
                "count":{"$":"input","path":["count"]},
                "memo":{"$":"if","test":{"$":"inputPresent","path":["memo"]},
                    "then":{"$":"input","path":["memo"]},"else":{"$":"get","table":"items","key":key,"field":"memo"}}
            }}
        ]}]},
        "view":{"items":{"$":"rows","table":"items"}}
    });
    let run = |changes| {
        let mut event = request(
            "event",
            plan.clone(),
            json!({"items":{"a":{"count":7,"memo":"keep"},"b":{"count":1,"memo":"clear"}}}),
            "ada",
            "writer",
        );
        event["event"] = json!("apply");
        event["id"] = json!("batch");
        event["args"] = json!({"changes":changes});
        evaluate(event)
    };
    let valid = run(json!([
        {"key":"a","count":0}, {"key":"b","count":2,"memo":""}, {"key":"b","count":3}
    ]));
    assert_eq!(valid["ok"], true);
    assert_eq!(
        valid["snapshot"]["items"]["a"],
        json!({"count":0,"memo":"keep"})
    );
    assert_eq!(
        valid["snapshot"]["items"]["b"],
        json!({"count":3,"memo":""})
    );
    let denied = run(json!([{"key":"a","count":0},{"key":"absent","count":1}]));
    assert_eq!(denied["error"]["code"], "refused");
    assert!(denied.get("patches").is_none());
    let malformed = run(json!([{"key":"a","count":0},{"key":"b","count":1,"memo":null}]));
    assert_eq!(malformed["error"]["code"], "invalid_args");
    assert!(malformed.get("patches").is_none());

    let oversized = run(json!([{"key":"a","count":0,"memo":"x".repeat(256 * 1024)}]));
    assert_eq!(oversized["error"]["code"], "invalid_args");
    assert!(oversized.get("patches").is_none());

    let mut missing = plan.clone();
    missing.as_object_mut().unwrap().remove("eventInputs");
    assert!(CompiledPlan::compile(missing).is_err());
    let mut typo = plan.clone();
    typo["events"]["apply"][0]["steps"][0]["fields"]["count"]["path"] = json!(["absent"]);
    assert!(CompiledPlan::compile(typo).is_err());
    let mut scalar_source = plan.clone();
    scalar_source["events"]["apply"][0]["source"]["path"] = json!(["count"]);
    assert!(CompiledPlan::compile(scalar_source).is_err());
    let mut nullable_key = plan.clone();
    nullable_key["eventInputs"]["apply"]["changes"]["shape"]["items"]["fields"]["key"]["shape"]["nullable"] =
        json!(true);
    assert!(CompiledPlan::compile(nullable_key).is_err());
    let mut extra_scan = plan;
    extra_scan["events"]["apply"][0]["steps"][0]["fields"]["count"] = json!({
        "$":"count","rows":{"$":"rows","table":"items"}
    });
    assert!(CompiledPlan::compile(extra_scan).is_err());
}

#[test]
fn nullable_argument_values_do_not_satisfy_a_missing_required_field() {
    let plan = json!({
        "tables": {},
        "events": {"note":[]},
        "view": {},
        "eventInputs": {"note": {
            "memo": {"required":true,"shape":{"type":"string","nullable":true}},
            "count": {"required":false,"shape":{"type":"integer","nullable":true}},
            "checked": {"required":false,"shape":{"type":"boolean","nullable":true}}
        }}
    });
    let run = |args| {
        let mut event = request("event", plan.clone(), json!({}), "ada", "writer");
        event["event"] = json!("note");
        event["id"] = json!("event");
        event["args"] = args;
        evaluate(event)
    };
    for args in [
        json!({"memo":null}),
        json!({"memo":null,"count":null,"checked":null}),
        json!({"memo":"","count":0,"checked":false}),
    ] {
        assert_eq!(run(args)["ok"], true);
    }
    for args in [
        json!({}),
        json!({"memo":null,"count":false}),
        json!({"memo":null,"checked":0}),
    ] {
        assert_eq!(run(args)["error"]["code"], "invalid_args");
    }
}

#[test]
fn tagged_arguments_validate_and_resolve_paths_only_in_the_selected_branch() {
    let input = |field| json!({"$":"input","arg":"change","path":[field]});
    let plan = json!({
        "tables": {},
        "events": {"update":[{"op":"if","test":{"$":"eq","left":input("kind"),"right":"label"},
            "then":[{"op":"require","test":{"$":"eq","left":input("memo"),"right":"good"}}],
            "else":[{"op":"if","test":{"$":"eq","left":"recount","right":input("kind")},
                "then":[{"op":"require","test":{"$":"eq","left":input("units"),"right":5}}],
                "else":[]}]
        }]},
        "view": {},
        "eventInputs": {"update":{"change":{"required":true,"shape":{
            "type":"tagged","tag":"kind","variants":{
                "label":{"memo":{"required":true,"shape":{"type":"string"}}},
                "recount":{"units":{"required":true,"shape":{"type":"integer"}}}
            }
        }}}}
    });
    let run = |change| {
        let mut event = request("event", plan.clone(), json!({}), "ada", "writer");
        event["event"] = json!("update");
        event["id"] = json!("event");
        event["args"] = json!({"change":change});
        evaluate(event)
    };
    assert_eq!(run(json!({"kind":"label","memo":"good"}))["ok"], true);
    assert_eq!(run(json!({"kind":"recount","units":5}))["ok"], true);
    for malformed in [
        json!({"kind":"label","units":5}),
        json!({"kind":"label","memo":"good","units":5}),
        json!({"kind":"recount","units":"5"}),
        json!({"kind":"unknown","memo":"good"}),
        json!({"memo":"good"}),
    ] {
        assert_eq!(run(malformed)["error"]["code"], "invalid_args");
    }

    let mut unchecked = plan.clone();
    unchecked["events"]["update"][0]["then"][0]["test"]["left"] = input("units");
    assert!(CompiledPlan::compile(unchecked).is_err());
    let mut unchecked = plan.clone();
    unchecked["events"]["update"][0]["test"]["right"] = json!("unknown");
    assert!(CompiledPlan::compile(unchecked).is_err());
    let mut unchecked = plan;
    unchecked["events"]["update"][0]["else"] =
        json!([{"op":"require","test":{"$":"eq","left":input("memo"),"right":"good"}}]);
    assert!(CompiledPlan::compile(unchecked).is_err());
}

#[test]
fn utf16_ranges_keep_boundaries_and_backward_search_keeps_the_start_inclusive() {
    let mut source = plan();
    source["view"] = json!({
        "emptyInsidePair": {"$":"stringSlice","value":"A🙂","start":2,"end":2},
        "negative": {"$":"stringSlice","value":"A🙂B🙂C","start":-3,"end":-1},
        "swapped": {"$":"stringSubstring","value":"A🙂B","start":3,"end":-4},
        "whole": {"$":"stringSlice","value":"A🙂B","start":0},
        "last": {"$":"stringMatch","method":"lastIndexOf","value":"A🙂B🙂C","needle":"🙂"},
        "insidePair": {"$":"stringMatch","method":"lastIndexOf","value":"A🙂🙂","needle":"🙂","position":2},
        "insideEmpty": {"$":"stringMatch","method":"lastIndexOf","value":"A🙂🙂","needle":"","position":2},
        "noMatch": {"$":"stringMatch","method":"lastIndexOf","value":"A🙂B","needle":"missing"},
        "trim": {"$":"trim","value":"\u{feff}a\u{85}"}
    });
    let read = |plan| evaluate(request("read", plan, json!({}), "ada", "reader"));
    assert_eq!(
        read(source.clone())["view"],
        json!({"emptyInsidePair":"","negative":"🙂","swapped":"A🙂","whole":"A🙂B","last":4,"insidePair":1,"insideEmpty":2,"noMatch":-1,"trim":"a\u{85}"})
    );
    source["view"]["emptyInsidePair"]["end"] = json!(3);
    assert_eq!(read(source.clone())["error"]["code"], "invalid_value");
    source["view"]["emptyInsidePair"]["end"] = Value::Null;
    assert_eq!(read(source.clone())["error"]["code"], "invalid_value");
    source["view"]["emptyInsidePair"]["position"] = json!(1);
    assert_eq!(read(source)["error"]["code"], "invalid_plan");
}

#[test]
fn binary64_locals_preserve_nonfinite_values_and_signed_zero_until_the_boundary() {
    let op = |method, args| json!({"$":"numberMath","method":method,"args":args});
    let div = |left, right| op("div", json!([left, right]));
    let minus_zero = op("round", json!([div(-1, 2)]));
    let nan = div(0, 0);
    let infinity = div(1, 0);
    let local = json!({"$":"local","slot":1});
    let mut plan = json!({
        "tables":{"rows":{"fields":{"units":"integer"},"write":"writer"}},
        "view":{
            "negative":minus_zero,
            "positive":op("max", json!([0, minus_zero])),
            "least":op("min", json!([0, minus_zero])),
            "same":op("eq", json!([minus_zero, 0])),
            "half":div(1, 2),
            "belowHalf":op("round", json!([{"$":"numberBits","bits":"3fdfffffffffffff"}])),
            "nan":op("isNaN", json!([nan])),
            "unordered":op("le", json!([nan, 0])),
            "infinite":op("isFinite", json!([infinity]))
        },
        "events":{"run":[
            {"op":"capture","value":infinity},
            {"op":"capture","value":{"$":"local","slot":0}},
            {"op":"put","table":"rows","key":"r","fields":{"units":op("min", json!([local, 7]))}}
        ]}
    });
    let read = |plan| evaluate(request("read", plan, json!({}), "ada", "reader"));
    let view = read(plan.clone())["view"].clone();
    assert!(view["negative"].as_f64().unwrap().is_sign_negative());
    assert!(view["least"].as_f64().unwrap().is_sign_negative());
    assert!(view["positive"].as_f64().unwrap().is_sign_positive());
    assert_eq!(view["same"], true);
    assert_eq!(view["half"], 0.5);
    assert_eq!(view["belowHalf"], 0);
    assert_eq!(view["nan"], true);
    assert_eq!(view["unordered"], false);
    assert_eq!(view["infinite"], false);

    let event = |plan| {
        let mut call = request("event", plan, json!({}), "ada", "writer");
        call["event"] = json!("run");
        call["id"] = json!("numeric");
        evaluate(call)
    };
    assert_eq!(event(plan.clone())["patches"][0]["row"]["units"], 7);

    for unrepresentable in [
        div(1, 2),
        minus_zero,
        local,
        op("add", json!([9007199254740991_i64, 1])),
    ] {
        plan["events"]["run"][2]["fields"]["units"] = unrepresentable;
        let refused = event(plan.clone());
        assert_eq!(refused["ok"], false, "{refused}");
        assert!(refused.get("patches").is_none());
    }
    for bits in ["+000000000000000", "7ff0000000000000", "3FDFFFFFFFFFFFFF"] {
        plan["view"] = json!({"test":{"$":"numberBits","bits":bits}});
        assert_eq!(read(plan.clone())["error"]["code"], "invalid_plan");
    }
    plan["view"] = json!({"test":op("min", json!([nan, "bad operand"]))});
    assert_eq!(read(plan)["error"]["message"], "Expected a numeric operand");
}

#[test]
fn text_access_preserves_code_units_and_explicit_absence() {
    let access = |method, position| {
        json!({
            "$":"stringAccess","method":method,"value":"A🙂B","position":position
        })
    };
    let point = |position, fallback| {
        let mut operation = access("codePointAt", position);
        operation["fallback"] = fallback;
        operation
    };
    let mut source = plan();
    source["view"] = json!({
        "character": access("charAt", json!(3)),
        "empty": access("charAt", json!(-1)),
        "high": access("charCodeAt", json!(1.9)),
        "low": access("charCodeAt", json!(2)),
        "point": point(json!(1), json!({"$":"rem","left":1,"right":0})),
        "lowPoint": point(json!(2), json!(-1)),
        "missing": point(json!(4), json!(-1)),
        "nan": access("isNaNCharCodeAt", json!(4)),
        "notNan": access("isNaNCharCodeAt", json!(2)),
        "first": {"$":"trimStart","value":"\u{feff}\u{85}B "},
        "last": {"$":"trimEnd","value":" \u{85}B\u{2029}"}
    });
    let read = |plan| evaluate(request("read", plan, json!({}), "ada", "reader"));
    assert_eq!(
        read(source.clone())["view"],
        json!({
            "character":"B","empty":"","high":0xd83d,"low":0xde42,"point":0x1f642,
            "lowPoint":0xde42,"missing":-1,"nan":true,"notNan":false,
            "first":"\u{85}B ","last":" \u{85}B"
        })
    );
    for (operation, error) in [
        (access("charAt", json!(2)), "invalid_value"),
        (access("charCodeAt", json!(4)), "invalid_value"),
        (access("charCodeAt", json!("1")), "invalid_value"),
        (access("codePointAt", json!(1)), "invalid_plan"),
        (
            point(json!(4), json!({"$":"rem","left":1,"right":0})),
            "invalid_value",
        ),
    ] {
        source["view"] = json!({"output": operation});
        assert_eq!(read(source.clone())["error"]["code"], error);
    }
}

#[test]
fn array_membership_distinguishes_missing_null_and_signed_zero() {
    let candidate = json!({"$":"input","arg":"candidate","path":[]});
    let plan = json!({
        "tables":{"result":{"fields":{"matched":"boolean"},"write":"writer"}},
        "view":{},
        "events":{"test":[{"op":"put","table":"result","key":"result","fields":{
            "matched":{"$":"arrayIncludes","arg":"values","path":[],"needle":candidate}
        }}]},
        "eventInputs":{"test":{
            "values":{"required":true,"shape":{"type":"array","items":{"type":"integer","nullable":true}}},
            "candidate":{"required":false,"shape":{"type":"integer","nullable":true}}
        }}
    });
    let check = |plan, args, matched| {
        let mut event = request("event", plan, json!({}), "ada", "writer");
        event["event"] = json!("test");
        event["id"] = json!("array");
        event["args"] = args;
        let result = evaluate(event);
        assert_eq!(result["ok"], true, "{result}");
        assert_eq!(result["patches"][0]["row"]["matched"], matched);
    };
    check(plan.clone(), json!({"values":[null]}), false);
    check(
        plan.clone(),
        json!({"values":[null],"candidate":null}),
        true,
    );
    check(plan.clone(), json!({"values":[],"candidate":null}), false);

    let mut numeric = plan.clone();
    numeric["events"]["test"][0]["fields"]["matched"]["needle"] = json!(-0.0);
    check(numeric, json!({"values":[0]}), true);

    let mut offset_plan = plan.clone();
    for (offset, matched) in [
        (-99.0, true),
        (-1.75, false),
        (0.75, true),
        (1.75, false),
        (99.0, false),
    ] {
        offset_plan["events"]["test"][0]["fields"]["matched"]["position"] = json!(offset);
        check(
            offset_plan.clone(),
            json!({"values":[1,2],"candidate":1}),
            matched,
        );
    }
    offset_plan["events"]["test"][0]["fields"]["matched"]["position"] = json!("1");
    let mut invalid_offset = request("event", offset_plan, json!({}), "ada", "writer");
    invalid_offset["event"] = json!("test");
    invalid_offset["id"] = json!("array");
    invalid_offset["args"] = json!({"values":[1,2],"candidate":1});
    assert_eq!(evaluate(invalid_offset)["error"]["code"], "invalid_value");

    let mut oversized = request("event", plan.clone(), json!({}), "ada", "writer");
    oversized["event"] = json!("test");
    oversized["id"] = json!("array");
    oversized["args"] = json!({"values": vec![0; 129]});
    assert_eq!(evaluate(oversized.clone())["error"]["code"], "invalid_args");
    oversized["plan"]["eventInputs"]["test"]["values"]["shape"]["items"]["type"] = json!("string");
    oversized["args"] = json!({"values":["x".repeat(256 * 1024)]});
    assert_eq!(evaluate(oversized)["error"]["code"], "invalid_args");

    let mut nullable_source = plan.clone();
    nullable_source["eventInputs"]["test"]["values"]["required"] = json!(false);
    assert!(CompiledPlan::compile(nullable_source).is_err());
    let mut record_items = plan;
    record_items["eventInputs"]["test"]["values"]["shape"]["items"] =
        json!({"type":"record","fields":{}});
    assert!(CompiledPlan::compile(record_items).is_err());
}

#[test]
fn mapped_and_filtered_arrays_capture_order_and_refuse_invalid_outputs() {
    let local = |slot| json!({"$":"local","slot":slot});
    let element = json!({"$":"input","callback":0,"path":[]});
    let mut plan = json!({
        "tables":{"rows":{"fields":{"first":"integer","size":"integer"},"write":"writer"}},
        "view":{},
        "events":{"run":[
            {"op":"capture","value":[3, 0, 1]},
            {"op":"capture","value":{"$":"arrayMap","source":local(0),
                "predicate":{"$":"numberMath","method":"add","args":[element,1]}}},
            {"op":"capture","value":{"$":"arrayFilter","source":local(1),
                "predicate":{"$":"lt","left":1,"right":element}}},
            {"op":"put","table":"rows","key":"row","fields":{
                "first":{"$":"arrayIndex","source":local(2),"index":0,"fallback":-1},
                "size":{"$":"arrayLength","source":local(2)}
            }}
        ]}
    });
    let attempt = |plan| {
        let mut event = request("event", plan, json!({}), "ada", "writer");
        event["event"] = json!("run");
        event["id"] = json!("array");
        evaluate(event)
    };
    assert_eq!(
        attempt(plan.clone())["patches"][0]["row"],
        json!({"first":4,"size":2})
    );
    plan["events"]["run"][2]["value"]["predicate"] = json!(1);
    assert_eq!(attempt(plan.clone())["error"]["code"], "invalid_value");
    plan["events"]["run"][2]["value"]["predicate"] = json!(true);
    plan["events"]["run"][1]["value"]["predicate"] = json!({"bad":"object"});
    assert_eq!(attempt(plan.clone())["error"]["code"], "invalid_plan");
    plan["events"]["run"][1]["value"]["predicate"] = json!("x".repeat(24_000));
    let exhausted = attempt(plan);
    assert_eq!(exhausted["error"]["code"], "fuel_exhausted");
    assert!(exhausted.get("patches").is_none());
}

#[test]
fn dense_array_locals_require_bounded_scalars_and_handle_missing_indices() {
    let source = json!({"$":"local","slot":0});
    let access =
        |index| json!({"$":"arrayIndex","source":source,"index":index,"fallback":"missing"});
    let mut plan = json!({
        "tables":{"rows":{"fields":{"choice":"string","count":"integer"},"write":"writer"}},
        "view":{},
        "events":{"pick":[
            {"op":"capture","value":["before",null,"after"]},
            {"op":"put","table":"rows","key":"row","fields":{
                "choice": access(json!({"$":"arg","name":"position"})),
                "count":{"$":"arrayLength","source":source}
            }}
        ]}
    });
    let attempt = |plan, position| {
        let mut event = request("event", plan, json!({}), "ada", "writer");
        event["event"] = json!("pick");
        event["id"] = json!("array");
        event["args"] = json!({"position": position});
        evaluate(event)
    };
    for (position, result) in [
        (json!(0), "before"),
        (json!(1), "missing"),
        (json!(2), "after"),
        (json!(9), "missing"),
        (json!(-1), "missing"),
        (json!(0.5), "missing"),
    ] {
        assert_eq!(
            attempt(plan.clone(), position)["patches"][0]["row"],
            json!({"choice":result,"count":3})
        );
    }
    assert_eq!(
        attempt(plan.clone(), json!("0"))["error"]["code"],
        "invalid_value"
    );
    plan["events"]["pick"][1]["fields"]["choice"]["source"]["slot"] = json!(1);
    assert_eq!(
        attempt(plan.clone(), json!(0))["error"]["code"],
        "invalid_plan"
    );
    plan["events"]["pick"][1]["fields"]["choice"]["source"] = source;
    plan["events"]["pick"][0]["value"] = json!([["nested"]]);
    assert_eq!(
        attempt(plan.clone(), json!(0))["error"]["code"],
        "invalid_value"
    );
    plan["events"]["pick"][0]["value"] = json!(vec!["prior"; 129]);
    assert_eq!(attempt(plan, json!(0))["error"]["code"], "invalid_plan");
}

#[test]
fn local_array_predicates_short_circuit_and_share_callback_fuel() {
    let scalar = json!({"$":"input","callback":0,"path":[]});
    let source = json!({"$":"input","arg":"values","path":[]});
    let predicate = |method, value| json!({"$":method,"source":source,"predicate":value});
    let mut plan = json!({
        "tables":{"result":{"fields":{"matched":"boolean"},"write":"writer"}},
        "view":{},
        "events":{"run":[{"op":"put","table":"result","key":"result","fields":{"matched":true}}]},
        "eventInputs":{"run":{"values":{"required":true,"shape":{
            "type":"array","items":{"type":"integer"}
        }}}}
    });
    let attempt = |plan, values| {
        let mut event = request("event", plan, json!({}), "ada", "writer");
        event["event"] = json!("run");
        event["id"] = json!("array");
        event["args"] = json!({"values":values});
        evaluate(event)
    };

    for (method, stop) in [("arraySome", true), ("arrayEvery", false)] {
        // The failing calculation is unreachable if the first element determines the result.
        let result = predicate(
            method,
            json!({
                "$":"if",
                "test":{"$":"eq","left":scalar,"right":1},
                "then":stop,
                "else":{"$":"eq","left":{"$":"rem","left":1,"right":0},"right":0}
            }),
        );
        plan["events"]["run"][0]["fields"]["matched"] = result;
        assert_eq!(
            attempt(plan.clone(), json!([1, 2]))["patches"][0]["row"]["matched"],
            stop
        );
        assert_eq!(
            attempt(plan.clone(), json!([2, 1]))["error"]["code"],
            "invalid_value"
        );
        assert_eq!(
            attempt(plan.clone(), json!([]))["patches"][0]["row"]["matched"],
            !stop
        );
    }
    let nested = predicate(
        "arrayEvery",
        predicate("arrayEvery", predicate("arrayEvery", json!(true))),
    );
    plan["events"]["run"][0]["fields"]["matched"] = nested;
    let exhausted = attempt(plan.clone(), json!(vec![0; 128]));
    assert_eq!(exhausted["error"]["code"], "fuel_exhausted");
    assert!(exhausted.get("patches").is_none());
    assert_eq!(
        attempt(plan.clone(), json!([0, 1]))["patches"][0]["row"]["matched"],
        true
    );

    // Repeated string comparisons spend fuel even when the event itself is small.
    let long = "x".repeat(2048);
    plan["events"]["run"][0]["fields"]["matched"] =
        predicate("arrayEvery", json!({"$":"eq","left":long,"right":long}));
    assert_eq!(
        attempt(plan.clone(), json!(vec![0; 128]))["error"]["code"],
        "fuel_exhausted"
    );

    for bad in [
        predicate("arrayEvery", json!({"$":"input","callback":1,"path":[]})),
        predicate(
            "arrayEvery",
            json!({"$":"input","callback":0,"arg":"values","path":[]}),
        ),
        predicate(
            "arrayEvery",
            json!({"$":"get","table":"result","key":"result","field":"matched"}),
        ),
        json!({"$":"arraySome","source":[],"predicate":true}),
        scalar,
    ] {
        plan["events"]["run"][0]["fields"]["matched"] = bad;
        assert_eq!(
            attempt(plan.clone(), json!([1]))["error"]["code"],
            "invalid_plan"
        );
    }
}

#[test]
fn delimited_text_checks_limits_surrogates_and_array_sources() {
    let split = json!({"$":"stringSplit","value":{"$":"arg","name":"body"},
        "separator":{"$":"arg","name":"delim"},"limit":{"$":"arg","name":"limit"}});
    let join = json!({"$":"arrayJoin","source":split,"separator":"|"});
    let input = |kind| json!({"shape":{"type":kind},"required":true});
    let mut plan = json!({
        "tables":{"rows":{"fields":{"body":"string"},"write":"writer"}},
        "eventInputs":{"write":{"body":input("string"),"delim":input("string"),
            "limit":input("integer")}},
        "events":{"write":[{"op":"put","table":"rows","key":"row","fields":{"body":join}}]},
        "view":{}
    });
    let run = |body: &str, delim, limit| {
        let mut event = request("event", plan.clone(), json!({}), "ada", "writer");
        event["event"] = json!("write");
        event["id"] = json!("parse");
        event["args"] = json!({"body":body,"delim":delim,"limit":limit});
        evaluate(event)
    };
    assert_eq!(
        run("🛶a🛶🛶", "🛶", -1)["patches"][0]["row"]["body"],
        "|a||"
    );
    assert_eq!(
        run("a,b", ",", 4_294_967_297i64)["patches"][0]["row"]["body"],
        "a"
    );
    assert_eq!(run("🛶", "", 0)["patches"][0]["row"]["body"], "");
    assert_eq!(run("", "", 90)["patches"][0]["row"]["body"], "");
    for reply in [run("🛶", "", 1), run(&"x,".repeat(128), ",", 129)] {
        assert_eq!(reply["error"]["code"], "invalid_value");
        assert!(reply.get("patches").is_none());
    }
    let pieces = json!({"$":"local","slot":0});
    let item = json!({"$":"input","callback":0,"path":[]});
    let text = plan["events"]["write"][0]["fields"]["body"]["source"].clone();
    plan["events"]["write"] = json!([
        {"op":"capture","value":text},
        {"op":"capture","value":{"$":"arrayMap","source":pieces,
          "predicate":{"$":"trim","value":item}}},
        {"op":"capture","value":{"$":"arrayFilter","source":{"$":"local","slot":1},
          "predicate":{"$":"not","value":{"$":"eq","left":item,"right":""}}}},
        {"op":"capture","value":{"$":"arrayIndex","source":{"$":"local","slot":2},"index":0,"fallback":""}},
        {"op":"capture","value":{"$":"arrayIndex","source":{"$":"local","slot":2},"index":1,"fallback":""}},
        {"op":"capture","value":[{"$":"local","slot":3},{"$":"local","slot":4}]},
        {"op":"put","table":"rows","key":"row","fields":{"body":{
          "$":"arrayJoin","source":{"$":"local","slot":5},"separator":""
        }}}
    ]);
    plan["tables"]["rows"]["fields"]["unit"] = json!("integer");
    plan["events"]["write"][6]["fields"]["unit"] = json!({
        "$":"stringAccess","method":"charCodeAt","value":{"$":"local","slot":3},"position":0
    });
    let event = request("event", plan.clone(), json!({}), "ada", "writer");
    let mut verify = event;
    verify["event"] = json!("write");
    verify["id"] = json!("pair");
    verify["args"] = json!({"body":" 🛶 ","delim":"","limit":4});
    let accepted = evaluate(verify.clone());
    assert_eq!(
        accepted["patches"][0]["row"],
        json!({"body":"🛶","unit":0xd83d})
    );

    verify["plan"]["events"]["write"][6]["fields"]["body"]["separator"] = json!("/");
    let reply = evaluate(verify.clone());
    assert_eq!(reply["error"]["code"], "invalid_value");
    assert!(reply.get("patches").is_none());
    verify["plan"]["events"]["write"][6]["fields"]["body"] = json!({"$":"local","slot":3});
    let reply = evaluate(verify);
    assert_eq!(reply["error"]["code"], "invalid_value");
    assert!(reply.get("patches").is_none());

    plan["events"]["write"][6]["fields"]["body"]["source"] = json!({"$":"actor"});
    assert!(CompiledPlan::compile(plan).is_err());
}
