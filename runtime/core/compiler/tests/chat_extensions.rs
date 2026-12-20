//! Exercises the independent Module 16 entries through the native compiler.

#![cfg(not(target_arch = "wasm32"))]

use std::{fs, path::Path};

use commonfabric_core_compiler::{
    CompileRequest, CompileResponse, LockMode, check_types, collect_modules, compile_in_process,
};
use commonfabric_core_ir::plan::{
    AtomParameter, ExecutablePlan, Operator, PlanHash, RefKind, RowSetMode, Scope, TypeDef,
    atom_kind, decode_hashed_executable,
};
use commonfabric_core_verify::{InstalledPlan, verify_plan_with_imports};

const SURVEY: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../../base/pattern-language/survey/chat-extensions"
);

/// Collects only the modules reachable from the selected entry.
fn request(entry: &str) -> CompileRequest {
    let modules = collect_modules(entry, |name| {
        let path = Path::new(SURVEY).join(name);
        if path.is_file() {
            fs::read_to_string(path).map(Some)
        } else {
            Ok(None)
        }
    })
    .unwrap();
    CompileRequest {
        entry: entry.into(),
        modules,
        lock: None,
        edits: Default::default(),
        lock_mode: LockMode::Init,
        limits: Default::default(),
    }
}

/// Verifies the serialized plan and its identity independently of the compiler.
fn verified(entry: &str) -> Result<ExecutablePlan, String> {
    let response = compile_in_process(&request(entry));
    let CompileResponse::Analyzed {
        executable: Some(compiled),
        ..
    } = response
    else {
        return Err(format!("{entry}: {response:?}"));
    };
    let mut library = Vec::new();
    for link in &compiled.links {
        let imports = library.iter().collect::<Vec<_>>();
        let installed = InstalledPlan::install_with_imports(
            &link.plan_bytes,
            PlanHash(link.plan_hash),
            &imports,
        )
        .map_err(|error| format!("{entry} link {}: {error:?}", link.root))?;
        library.push(installed);
    }
    let imports = library.iter().collect::<Vec<_>>();
    let (plan, hash) = decode_hashed_executable(&compiled.plan_bytes)
        .map_err(|error| format!("{entry}: {error:?}"))?;
    assert_eq!(hash.0, compiled.plan_hash, "{entry}");
    let verified =
        verify_plan_with_imports(&plan, &imports).map_err(|error| format!("{entry}: {error:?}"))?;
    assert_eq!(verified.hash(), hash, "{entry}");
    Ok(plan)
}

#[test]
fn every_chat_extension_emits_a_verified_standalone_plan() {
    let mut entries = fs::read_dir(SURVEY)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| name.ends_with(".tsx"))
        .collect::<Vec<_>>();
    entries.sort();
    assert_eq!(entries.len(), 20);
    let failures = entries
        .iter()
        .filter_map(|entry| verified(entry).err())
        .collect::<Vec<_>>();
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn secret_keeps_both_readers_in_one_clause_on_content_and_activity() {
    let plan = verified("secret.tsx").unwrap();
    let floors = plan
        .relations
        .values()
        .flat_map(|relation| relation.fields.values())
        .filter_map(|field| field.floor)
        .collect::<Vec<_>>();
    assert_eq!(floors.len(), 2);
    for floor in floors {
        let clauses = &plan.policies[&floor].confidentiality.clauses;
        assert_eq!(clauses.len(), 1);
        let readers = &clauses.first().unwrap().alternatives;
        assert_eq!(readers.len(), 2);
        for reader in readers {
            assert_eq!(reader.kind, atom_kind::USER);
            assert!(
                matches!(
                    reader.parameters.as_slice(),
                    [AtomParameter::Input { .. } | AtomParameter::Field { .. }]
                ),
                "{reader:?}"
            );
        }
    }
}

/// Substitutes one expression in a fresh copy of the survey entry.
fn changed(entry: &str, from: &str, to: &str) -> CompileRequest {
    let mut req = request(entry);
    let source = req.modules.get_mut(entry).unwrap();
    assert_eq!(source.matches(from).count(), 1, "{entry}: {from}");
    *source = source.replace(from, to);
    req
}

#[test]
fn secret_rejects_missing_nonprincipal_and_ambiguous_reader_inputs() {
    for subject in [
        r#"{ input: "missing" }"#,
        r#"{ input: "activity" }"#,
        r#"{ input: "recipient"; subject: "other" }"#,
    ] {
        let req = changed("secret.tsx", r#"{ input: "recipient" }"#, subject);
        let CompileResponse::Rejected(errors) = compile_in_process(&req) else {
            panic!("accepted {subject}");
        };
        assert_eq!(errors[0].rule, "PLAN-50", "{subject}: {errors:?}");
    }
}

#[test]
fn installer_rejects_an_unbound_mistyped_or_repeated_team() {
    for kind in [
        "OfferHelp.bind({})",
        "OfferHelp.bind({ team: chat })",
        "OfferHelp.bind({ team }).bind({ team })",
    ] {
        let req = changed("installer.tsx", "OfferHelp.bind({ team })", kind);
        let CompileResponse::Rejected(errors) = check_types(&req) else {
            panic!("accepted {kind}");
        };
        assert_eq!(errors[0].rule, "Type error", "{kind}: {errors:?}");
    }
}

#[test]
fn installer_checks_remaining_inputs_and_required_exports_after_binding() {
    for contract in [
        "PatternRef<{ message: string; publish: Verb<void> }, Reaction>",
        "PatternRef<ReactionInput, { missing: string }>",
    ] {
        let mut req = request("installer.tsx");
        let interfaces = req.modules.get_mut("interfaces.ts").unwrap();
        *interfaces = interfaces.replace("PatternRef<ReactionInput, Reaction>", contract);
        let CompileResponse::Rejected(errors) = check_types(&req) else {
            panic!("accepted {contract}");
        };
        assert_eq!(errors[0].file, "installer.tsx", "{contract}: {errors:?}");
        assert_eq!(errors[0].rule, "Type error", "{contract}: {errors:?}");
    }
}

#[test]
fn only_the_two_bounded_listings_request_omission() {
    let chat = verified("chat.tsx").unwrap();
    assert_eq!(chat.interface.listing_reads.len(), 2);
    for (id, query) in &chat.queries {
        if let Some(edge) = chat.interface.listing_reads.get(id) {
            assert_eq!(query.row_set_mode, RowSetMode::Skip);
            assert!(matches!(
                query.nodes[edge.0 as usize].operator,
                Operator::Window { .. }
            ));
        } else {
            assert_eq!(query.row_set_mode, RowSetMode::Strict);
        }
    }
    let poll = verified("poll.tsx").unwrap();
    assert!(!poll.interface.listing_exports.is_empty());
    assert!(poll.relations.values().all(|r| !r.allow_skip));
    let restricted = verified("restricted-poll.tsx").unwrap();
    assert!(restricted.interface.listing_exports.is_empty());
    assert!(restricted.relations.values().all(|r| !r.allow_skip));
}

#[test]
fn chat_carries_publication_and_admission_contracts() {
    let plan = verified("chat.tsx").unwrap();
    assert_eq!(plan.interface.member_requirements.len(), 1);
    assert_eq!(plan.interface.trusted_actions.len(), 1);
    let policy = plan.interface.trusted_actions.values().next().unwrap();
    let gesture = plan.policies[policy]
        .condition(atom_kind::UI_ACTION)
        .unwrap()
        .ui_contract()
        .unwrap();
    assert_eq!(gesture.action, "Adopt");
    assert_eq!(gesture.trusted_pattern, "ChatAdoption");
    let capture = plan
        .interface
        .verb_captures
        .values()
        .next()
        .unwrap()
        .values()
        .next()
        .unwrap();
    assert!(plan.handlers[&capture.handler].bound);
    assert!(matches!(
        plan.types[plan.inputs[&capture.input].ty.0 as usize],
        TypeDef::Reference {
            kind: RefKind::RowRef { .. }
        }
    ));
    assert!(
        plan.interface
            .field_scopes
            .values()
            .any(|s| *s == Scope::PerSession)
    );
    assert!(
        plan.interface
            .field_scopes
            .values()
            .any(|s| *s == Scope::PerUser)
    );
    assert_eq!(plan.interface.member_setters.len(), 1);
    let sender = verified("whisper.tsx").unwrap();
    assert_eq!(sender.interface.event_floors.len(), 1);
}

#[test]
fn task_sort_arms_have_independent_strict_queries() {
    let plan = verified("task-list.tsx").unwrap();
    let mut arms = 0;
    for query in plan.queries.values() {
        assert_eq!(query.row_set_mode, RowSetMode::Strict);
        let sorts = query
            .nodes
            .iter()
            .filter(|node| matches!(node.operator, Operator::Sort { .. }))
            .count();
        assert!(sorts <= 1);
        arms += sorts;
    }
    assert_eq!(arms, 3);
}

#[test]
fn selection_requires_the_confirmed_version_and_pending_flag() {
    let plan = verified("note.tsx").unwrap();
    assert!(!plan.interface.region_editors.is_empty());
    let source = changed("note.tsx", "version: number;", "version: string;");
    assert!(matches!(
        compile_in_process(&source),
        CompileResponse::Rejected(_)
    ));
    let source = changed(
        "chat.tsx",
        r#"data-ui-action="Adopt""#,
        "data-ui-action={reaction.name}",
    );
    assert!(matches!(
        compile_in_process(&source),
        CompileResponse::Rejected(_)
    ));
}
