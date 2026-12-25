//! Compares the encoder and decoder with the committed bytes in `vectors/plan`.

use super::*;
use serde_json::Value;

/// The variable that makes a native test run rewrite the vectors from the
/// encoder.
const UPDATE: &str = "PLAN_VECTORS_UPDATE";

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn bytes(lines: &Value) -> Vec<u8> {
    let lines = lines.as_array().unwrap();
    lines
        .iter()
        .flat_map(|line| line.as_str().unwrap().as_bytes().chunks(2))
        .map(|digits| u8::from_str_radix(std::str::from_utf8(digits).unwrap(), 16).unwrap())
        .collect()
}

/// The plans whose bytes are committed, by the name of their case.
fn plans() -> [(&'static str, Plan); 2] {
    [("generated", generated_plan(0)), ("extended", extended())]
}

/// Adds to a generated plan the wire forms that few plans use. These are the
/// JSON shapes, input and interface extensions, presence and collaborative
/// text fields, room reads, blobs, the names in a component property and guest
/// event arguments.
fn extended() -> Plan {
    let mut plan = generated_plan(1);
    plan.debug = Some(debug_info());
    let executable = &mut plan.executable;
    let blob = TypeId(executable.types.len() as u32);
    executable.types.push(TypeDef::Blob);

    let shape = ConstantId(0);
    let named = |name: &str| JsonField {
        name: name.into(),
        shape,
    };
    executable.constants.extend(
        [
            JsonShape::Scalar,
            JsonShape::Literals {
                values: vec![Literal::Bool { value: true }],
            },
            JsonShape::Array { element: shape },
            JsonShape::Optional { value: shape },
            JsonShape::Record {
                fields: vec![named("a"), named("b")],
            },
            JsonShape::Tuple {
                elements: vec![shape; 2],
            },
            JsonShape::Union {
                cases: vec![shape; 2],
            },
            JsonShape::Tagged {
                tag: "kind".into(),
                cases: vec![shape; 2],
            },
        ]
        .map(|shape| Constant::Json { ty: blob, shape }),
    );

    let input = executable.inputs.get_mut(&InputId(1)).unwrap();
    input.wish = Some(WishSpec {
        source: WishSource::Home,
        name: "profile".into(),
    });
    input.scope = Some(Scope::PerUser);

    let fields = &mut executable.relations.get_mut(&RELATION).unwrap().fields;
    fields.get_mut(&FIELD).unwrap().storage = StorageClass::Presence;
    fields.get_mut(&FieldId(2)).unwrap().storage = StorageClass::CollaborativeText;

    let query = executable.queries.get_mut(&QUERY).unwrap();
    query.nodes[0].operator = Operator::Present { field: use_field() };
    query.nodes[1].operator = Operator::FirstRows {
        from: edge(0),
        key: FunctionId(0),
        compare: Some(FunctionId(1)),
        site: SITE,
    };

    let value = ValueId(0);
    let operations = [
        Operation::BlobType { value },
        Operation::BlobSize { value },
        Operation::BlobEq {
            left: value,
            right: value,
        },
        Operation::PrincipalOf {
            kind: 0,
            values: vec![value],
        },
        Operation::RowProbe {
            relation: RELATION,
            row: value,
            field: FIELD,
            reason: Some(UnavailableReason::Pending),
        },
        Operation::MyRole {
            viewer: value,
            reference: Some(value),
        },
        Operation::RowSeek {
            relation: RELATION,
            index: SearchIndexId(1),
            values: vec![value, ValueId(1)],
            first: true,
        },
        Operation::Issue {
            rule: RuleId(0),
            event: value,
            key: ValueId(1),
            options: IssueOptions::default(),
        },
        Operation::Issue {
            rule: RuleId(0),
            event: value,
            key: ValueId(1),
            options: IssueOptions {
                owner: Some(value),
                at: Some(ValueId(1)),
            },
        },
        Operation::Request {
            rule: RuleId(0),
            arguments: vec![value, ValueId(1)],
            owner: Some(value),
        },
    ];
    executable.functions[0]
        .body
        .instructions
        .extend(operations.map(|operation| Instruction {
            result: Some(TypeId(0)),
            operation,
        }));

    let template = executable.templates.get_mut(&TemplateId(0)).unwrap();
    template.holes.insert(
        HoleId(1),
        Hole {
            field: FIELD,
            ty: blob,
            sink: SinkClass::BlobSource,
        },
    );
    let TemplateNode::Element {
        attributes, events, ..
    } = &mut template.root
    else {
        panic!("expected an element");
    };
    let shape = |name: &str, kind: &str, fields| ValueShape {
        name: name.into(),
        kind: kind.into(),
        fields,
    };
    attributes.insert(
        "theme".into(),
        Attribute::Named {
            hole: HoleId(0),
            shape: Box::new(shape(
                "",
                "record",
                vec![
                    shape("accent", "optional", vec![shape("", "string", vec![])]),
                    shape(
                        "density",
                        "literal",
                        vec![shape("compact", "string", vec![])],
                    ),
                ],
            )),
        },
    );
    events.insert(
        "select".into(),
        EventBinding {
            target: EventBindingTarget::Handler { handler: HANDLER },
            argument_row_type: ROW,
            arguments: PlanTable::from([(
                FIELD,
                EventArgument::GuestRow {
                    name: "item".into(),
                    collection: FIELD,
                },
            )]),
            lookups: vec![],
            session_reads: PlanKeys::new(),
            prediction: Prediction::ConfirmedOnly,
        },
    );
    for (_, extend, _) in interface_extensions() {
        extend(&mut executable.interface);
    }
    plan
}

type Extend = fn(&mut InterfaceDef);

/// Each optional part of the interface in wire order, with its bytes and the
/// number of empty tables that spell it out without any entry.
fn interface_extensions() -> [(Vec<u8>, Extend, usize); 16] {
    let site = [5; 32];
    [
        (
            [&[0xfe, 1][..], &site, &[1, 0]].concat(),
            |interface| {
                interface
                    .collection_read_sites
                    .insert(SITE, CollectionRead::Point);
            },
            2,
        ),
        (
            vec![0xfd, 2, 0, 1],
            |interface| interface.sender_handlers = PlanKeys::from([HandlerId(1), HANDLER]),
            1,
        ),
        (
            vec![0xfc, 1, 0, 1, 0, 0],
            |interface| {
                interface.text_exports.insert(VIEW, InputId(1));
            },
            3,
        ),
        (
            vec![0xfb, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0],
            |interface| {
                interface.listing_relations.insert(RELATION);
            },
            10,
        ),
        (
            [&[0xfa, 1][..], &site, &site, &[1, b'p', 0, 0]].concat(),
            |interface| {
                interface.module_policies.insert(
                    [5; 32],
                    ModulePolicy {
                        module: [5; 32],
                        symbol: "p".into(),
                        rules: vec![],
                    },
                );
            },
            2,
        ),
        (
            vec![0xf9, 1, 0, 0, 1, 0, 7, 0],
            |interface| {
                interface.reviewed_writers.insert(HANDLER);
                interface
                    .ref_outputs
                    .insert(SubPlanUseId(0), ExportFieldId(7));
            },
            4,
        ),
        (
            vec![0xf8, 2, 0, 1],
            |interface| interface.owner_handlers = PlanKeys::from([HandlerId(1), HANDLER]),
            1,
        ),
        (
            vec![0xf7, 1, 0, 1, 1],
            |interface| {
                interface.index_reads.insert(
                    QUERY,
                    IndexRead {
                        relation: RELATION,
                        index: SearchIndexId(1),
                    },
                );
            },
            1,
        ),
        (
            vec![0xf6, 1, 0],
            |interface| {
                interface.opened_handlers.insert(HANDLER);
            },
            1,
        ),
        (
            vec![0xf5, 1, 3, 4, 1, 12, 1, 5, 1, 1],
            |interface| {
                interface.collection_defaults.insert(
                    RelationId(3),
                    CollectionDefault {
                        input: InputId(4),
                        rows: vec![Literal::Record {
                            fields: vec![LiteralField {
                                field: 5,
                                value: Literal::Bool { value: true },
                            }],
                        }],
                    },
                );
            },
            1,
        ),
        (
            [&[0xf4, 1, 0, 8][..], b"[UI.web]"].concat(),
            |interface| {
                let web = UiTarget::from_export(UiTarget::WEB).unwrap();
                interface.presentations.insert(VIEW, web);
            },
            1,
        ),
        (
            vec![0xf3, 1, 0],
            |interface| interface.delegate = Some(InputId(1)),
            0,
        ),
        (
            vec![0xf2, 1, 7, 1, 1, b'n', 1, 0],
            |interface| {
                interface.record_names.insert(ROW, vec!["n".into()]);
                interface.sequences.insert(VIEW);
            },
            2,
        ),
        (
            vec![0xf1, 1, 3, 4, 5],
            |interface| {
                interface.member_inputs.insert(
                    InputId(3),
                    MemberInput {
                        instance: InputId(4),
                        export: ExportFieldId(5),
                    },
                );
            },
            1,
        ),
        (
            vec![0xf0, 1, 0, 1, b'x', 1, b'y', 1, 1, b'z', 1, 1, 1],
            |interface| {
                let column = FieldUse {
                    relation: RELATION,
                    field: FIELD,
                };
                let control = CommandControl {
                    handler: HANDLER,
                    action: "x".into(),
                    surface: "y".into(),
                    integrity: vec!["z".into()],
                };
                interface.commands.insert(control, PlanKeys::from([column]));
            },
            1,
        ),
        (
            vec![0xef, 1, 6, 1, 1, b'n', 1, 2, 1, 6, 1, 1, b'm'],
            |interface| {
                interface.verb_arguments.insert(VerbId(6), vec!["n".into()]);
                interface
                    .member_arguments
                    .insert(InterfaceId(2), [(VerbId(6), vec!["m".into()])].into());
            },
            2,
        ),
    ]
}

/// Reports the first differing byte instead of printing both frames.
fn assert_bytes(actual: &[u8], expected: &[u8], what: &str) {
    if actual == expected {
        return;
    }
    let offset = actual
        .iter()
        .zip(expected)
        .take_while(|(a, b)| a == b)
        .count();
    let around = |bytes: &[u8]| hex(&bytes[offset..bytes.len().min(offset + 16)]);
    panic!(
        "{what} differs from vectors/plan/v1.json at byte {offset}: encoded {} ({} bytes), \
         committed {} ({} bytes). See vectors/plan/README.md for an intended format change.",
        around(actual),
        actual.len(),
        around(expected),
        expected.len(),
    );
}

#[test]
fn committed_plan_bytes_and_hashes_match_the_encoder_and_decode_to_the_same_plans() {
    #[cfg(not(target_arch = "wasm32"))]
    if std::env::var_os(UPDATE).is_some() {
        return write_vectors();
    }
    let vectors: Value = serde_json::from_str(include_str!("../../../vectors/plan/v1.json"))
        .unwrap_or_else(|error| panic!("Set {UPDATE}=1 to write the vectors ({error})"));
    let cases = vectors["cases"].as_array().unwrap();
    assert_eq!(cases.len(), plans().len());
    for ((name, plan), case) in plans().into_iter().zip(cases) {
        assert_eq!(case["name"], name);
        let executable = bytes(&case["executable"]);
        let debug = bytes(&case["debug"]);
        let complete = [executable.as_slice(), &debug].concat();
        assert_bytes(
            &encode_executable(&plan.executable).unwrap(),
            &executable,
            &format!("{name} executable"),
        );
        assert_bytes(
            &encode_plan(&plan).unwrap(),
            &complete,
            &format!("{name} plan"),
        );
        assert_eq!(case["planHash"], hex(&plan_hash(&plan).unwrap().0));
        assert_eq!(case["debugHash"], hex(&debug[debug.len() - 32..]));

        let (decoded, hash) = decode_hashed_executable(&executable).unwrap();
        assert_eq!(decoded, plan.executable, "{name}");
        assert_eq!(case["planHash"], hex(&hash.0));
        assert_eq!(decode_plan(&complete).unwrap(), plan, "{name}");
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn write_vectors() {
    let hex_lines = |bytes: &[u8]| bytes.chunks(32).map(hex).collect::<Vec<_>>();
    let cases: Vec<_> = plans()
        .into_iter()
        .map(|(name, plan)| {
            let executable = encode_executable(&plan.executable).unwrap();
            let complete = encode_plan(&plan).unwrap();
            let debug = &complete[executable.len()..];
            serde_json::json!({
                "debug": hex_lines(debug),
                "debugHash": hex(&debug[debug.len() - 32..]),
                "executable": hex_lines(&executable),
                "name": name,
                "planHash": hex(&plan_hash(&plan).unwrap().0),
            })
        })
        .collect();
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/vectors/plan/v1.json");
    let json = serde_json::to_string_pretty(&serde_json::json!({ "cases": cases })).unwrap();
    std::fs::write(path, json + "\n").unwrap();
}

#[test]
fn interface_extensions_have_one_order_and_no_empty_form() {
    let base = generated_plan(0).executable;
    let prefix = encode_executable(&base).unwrap();
    let extensions = interface_extensions();
    for (expected, extend, tables) in &extensions {
        let mut plan = base.clone();
        extend(&mut plan.interface);
        let bytes = encode_executable(&plan).unwrap();
        assert_eq!(
            bytes.strip_prefix(prefix.as_slice()),
            Some(expected.as_slice())
        );
        assert_eq!(decode_executable(&bytes).unwrap(), plan);
        if *tables > 0 {
            let empty = [prefix.as_slice(), &expected[..1], &vec![0; *tables]].concat();
            assert_eq!(
                decode_executable(&empty),
                Err(CodecError::InvalidInteger),
                "{:#x}",
                expected[0]
            );
        }
    }
    for pair in extensions.windows(2) {
        let reversed = [prefix.as_slice(), &pair[1].0, &pair[0].0].concat();
        assert_eq!(decode_executable(&reversed), Err(CodecError::TrailingBytes));
        let repeated = [prefix.as_slice(), &pair[0].0, &pair[0].0].concat();
        assert_eq!(decode_executable(&repeated), Err(CodecError::TrailingBytes));
    }

    let mut plan = generated_plan(0);
    for (_, extend, _) in &extensions {
        extend(&mut plan.executable.interface);
    }
    let suffix = extensions.map(|(expected, ..)| expected).concat();
    let bytes = encode_executable(&plan.executable).unwrap();
    assert_eq!(
        bytes.strip_prefix(prefix.as_slice()),
        Some(suffix.as_slice())
    );
    assert_eq!(decode_executable(&bytes).unwrap(), plan.executable);
    assert_eq!(decode_plan(&encode_plan(&plan).unwrap()).unwrap(), plan);
}
