//! Handles: a model is shown a handle for a referent and no identifier, a
//! reference position accepts a handle of the session and nothing else, and
//! a handle keeps its referent across turns (module 26, "Handles").

#![cfg(not(target_arch = "wasm32"))]

mod support;

use harness_records::{
    Class, Content, Disposition, FieldReferent, HandleSource, Label, PromptRole, ReferencePosition,
    Referent, Resource, Span, ToolEffect, ToolOutcome, TrustKind,
};
use serde_json::{Value, json};
use support::*;

const IDENTITY: &str = "of:baedreihq3dmkz2l7vyf3wxqok5arcdsrwjicv4ha7plugj6qrdwaa4s2m";
const SPACE: &str = "did:key:z6MkhaXgBZDvotDkL5257faiztiGiC2QtKLGpbnnEGta2doK";

fn referent(identity: &str) -> Referent {
    Referent {
        identity: identity.into(),
        kind: "cell".into(),
        space: Some(SPACE.into()),
        label: Some(Label::default()),
        shape: "a note with a title".into(),
    }
}

/// An outcome that names one referent in its text, in a field, and, as a
/// provider that forgot to mark it would, in plain text beside both.
fn found(identity: &str) -> ToolOutcome {
    let mut found = outcome("", Some(Label::default()));
    let view = found.view.as_mut().unwrap();
    view.text = vec![
        Span::Text("Found ".into()),
        Span::Referent(0),
        Span::Text(format!(
            " in {SPACE} (also {identity}) at https://example.com/cell/9"
        )),
    ];
    view.fields = Some(json!({ "note": "placeholder", "in": SPACE, "again": identity }));
    view.field_referents = vec![FieldReferent {
        pointer: "/note".into(),
        referent: 0,
    }];
    found.referents = vec![referent(identity)];
    found.resources = vec![Resource {
        kind: "web".into(),
        locator: "https://example.com/cell/9".into(),
        retention: "none".into(),
        removal: "none".into(),
    }];
    found
}

/// A tool `find` that returns the referent its input names, and a tool
/// `open` whose input's `note` is a reference position.
fn tools() -> Vec<KitTool> {
    let mut open = descriptor("open", ToolEffect::Read);
    open.references = vec![ReferencePosition {
        pointer: "/note".into(),
        kind: Some("cell".into()),
    }];
    vec![
        tool_with(descriptor("find", ToolEffect::Read), |call| {
            let identity = call.input["identity"].as_str().unwrap_or(IDENTITY);
            Ok(found(identity))
        }),
        tool_with(open, |_| Ok(outcome("opened", Some(Label::default())))),
    ]
}

/// The handle a `find` outcome showed the model: the text between `Found `
/// and the next space.
fn handle_in(text: &str) -> String {
    text.strip_prefix("Found ")
        .and_then(|rest| rest.split(' ').next())
        .unwrap()
        .to_owned()
}

#[test]
fn one_field_cannot_name_two_references_in_a_part() {
    use harness_records::{OutcomePart, PartPlace};
    let mut out = found(IDENTITY);
    out.labels = vec![secret("alice")];
    out.parts = vec![OutcomePart {
        at: PartPlace::Field("/note".into()),
        label: 0,
        origin: None,
    }];
    out.referents.push(referent("of:another"));
    out.view
        .as_mut()
        .unwrap()
        .field_referents
        .push(FieldReferent {
            pointer: "/note".into(),
            referent: 1,
        });
    assert_eq!(
        out.resolve_parts(&Label::default(), |l, _| Some(l.clone()))
            .err(),
        Some("Duplicate reference position in a tool part.")
    );
}

#[tokio::test]
async fn a_withheld_reference_cannot_change_visible_text_or_the_next_reference() {
    use harness_records::{OutcomePart, PartPlace};
    for identity in [IDENTITY, "of:another"] {
        let find = tool_with(descriptor("find", ToolEffect::Read), move |_| {
            let mut out = found(identity);
            let view = out.view.as_mut().unwrap();
            view.text = vec![
                Span::Text(format!("{IDENTITY} in {SPACE} ")),
                Span::Referent(1),
            ];
            view.fields = Some(json!({"note":"placeholder", "candidate":IDENTITY}));
            let mut visible = referent("of:visible");
            visible.space = None;
            out.referents.push(visible);
            out.labels = vec![secret("alice")];
            out.parts = vec![OutcomePart {
                at: PartPlace::Field("/note".into()),
                label: 0,
                origin: None,
            }];
            Ok(out)
        });
        let world = World::new(profile(), vec![find]);
        world
            .script
            .push([calls(&[("find", json!({}))]), says("done")]);
        let session = world.open("one").await;
        world
            .turn(&session, vec![part(PromptRole::Context, "find it")])
            .await;

        let calls = world.outcomes(&session);
        let view = calls[0].record.outcome.view.as_ref().unwrap();
        let handles = world.store.handles(&session).unwrap();
        assert_eq!(handles.len(), 2);
        let visible = handles
            .iter()
            .find(|e| e.referent.identity == "of:visible")
            .unwrap();
        assert_eq!(
            view.text,
            format!("{IDENTITY} in {SPACE} {}", visible.handle.as_str())
        );
        let fields = view.fields.as_ref().unwrap();
        assert_eq!(fields["candidate"], IDENTITY);
        assert!(fields["note"]["withheld"].is_string());
    }
}

#[tokio::test]
async fn t_agent_8_a_model_is_shown_a_handle_and_no_identifier() {
    let world = World::new(profile(), tools());
    world
        .script
        .push([calls(&[("find", json!({}))]), says("done")]);
    let session = world.open("one").await;

    world
        .turn(&session, vec![part(PromptRole::Context, "find it")])
        .await;

    // Everything the model was sent holds no entity identifier and no space
    // identifier, and no locator of a resource.
    for shown in world.script.shown() {
        assert!(!shown.contains("of:"), "{shown}");
        assert!(!shown.contains("did:key:"), "{shown}");
        assert!(!shown.contains("example.com"), "{shown}");
    }
    let view = world.outcomes(&session)[0]
        .record
        .outcome
        .view
        .clone()
        .unwrap();
    let handle = handle_in(&view.text);
    assert!(handle.starts_with("h_") && handle.len() >= 18, "{handle}");
    assert_eq!(
        view.text,
        format!("Found {handle} in [removed] (also {handle}) at [removed]")
    );
    assert_eq!(
        view.fields,
        Some(json!({ "note": handle, "in": "[removed]", "again": handle }))
    );
    // The table holds the referent, with where the handle came from.
    let entries = world.store.handles(&session).unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].handle.as_str(), handle);
    assert_eq!(entries[0].referent, referent(IDENTITY));
    assert_eq!(
        entries[0].source,
        HandleSource::Outcome(world.outcomes(&session)[0].record.call.clone())
    );
    // The raw record keeps what the provider returned.
    let raw = world.outcomes(&session)[0]
        .raw
        .clone()
        .unwrap()
        .outcome
        .unwrap();
    assert_eq!(raw.referents, [referent(IDENTITY)]);
}

#[tokio::test]
async fn t_agent_8_a_handle_given_back_resolves_to_the_referent_it_named() {
    let world = World::new(profile(), tools());
    world.script.push([calls(&[("find", json!({}))])]);
    let session = world.open("one").await;
    world.script.push([says("found")]);
    world
        .turn(&session, vec![part(PromptRole::Context, "find it")])
        .await;
    let handle = handle_in(&shown_outcomes(&world.script.seen()[1].context)[0].1);

    // The second turn gives the handle back, 2,000 events later or one.
    world
        .script
        .push([calls(&[("open", json!({ "note": handle }))]), says("done")]);
    world
        .turn(&session, vec![part(PromptRole::Context, "open it")])
        .await;

    let opened = &world.kit.invoked_of("open")[0];
    // The provider is given the identity at the position, and the referent.
    assert_eq!(opened.input, json!({ "note": IDENTITY }));
    assert_eq!(opened.references.len(), 1);
    assert_eq!(opened.references[0].pointer, "/note");
    assert_eq!(opened.references[0].referent, referent(IDENTITY));
    // The model's own message, in the next request, still holds the handle.
    let last = world.script.seen().pop().unwrap();
    assert!(last.shown.contains(&handle));
    assert!(!last.shown.contains(IDENTITY));
    // The record's summary of the input holds the handle and no identifier.
    let record = &world.outcomes(&session)[1].record;
    assert!(record.input.text.contains(&handle));
    assert!(!record.input.text.contains("of:"));
    // The whole input in the raw record is the one the provider was given.
    let outcomes = world.outcomes(&session);
    let Some(Content::Inline(raw)) = outcomes[1].raw.as_ref().map(|raw| &raw.input) else {
        panic!("the raw input is not inline");
    };
    assert_eq!(raw, &json!({ "note": IDENTITY }));
}

#[tokio::test]
async fn t_agent_8_a_reference_position_accepts_nothing_but_a_handle_of_the_session() {
    let world = World::new(profile(), tools());
    world
        .script
        .push([calls(&[("find", json!({}))]), says("found")]);
    let one = world.open("one").await;
    world
        .turn(&one, vec![part(PromptRole::Context, "find it")])
        .await;
    let handle = handle_in(&shown_outcomes(&world.script.seen()[1].context)[0].1);

    // Another session of the same store. It has the salt of the first, so
    // the token is the one it would mint for the referent, and it holds no
    // such handle.
    let two = world.open("two").await;
    let attempts: Vec<Value> = vec![
        // A raw identifier, which is not a handle.
        json!({ "note": IDENTITY }),
        // A handle of another session.
        json!({ "note": handle }),
        // A handle that was never minted, and text that is not one.
        json!({ "note": "h_0123456789abcdef" }),
        json!({ "note": "" }),
        json!({ "note": 7 }),
        json!({ "note": { "handle": handle } }),
    ];
    world.script.push(
        attempts
            .iter()
            .map(|input| calls(&[("open", input.clone())]))
            .chain([says("done")]),
    );

    world
        .turn(&two, vec![part(PromptRole::Context, "open it")])
        .await;

    assert!(world.kit.invoked_of("open").is_empty());
    let outcomes = world.outcomes(&two);
    assert_eq!(outcomes.len(), attempts.len());
    for outcome in &outcomes {
        assert_eq!(
            outcome.record.outcome.disposition,
            Disposition::Refused {
                class: Class::new("handle").unwrap()
            }
        );
        // Every refusal reads the same, whatever was at the position.
        assert_eq!(
            outcome.record.outcome.view.as_ref().unwrap().text,
            outcomes[0].record.outcome.view.as_ref().unwrap().text
        );
    }
    assert!(world.store.handles(&two).unwrap().is_empty());
}

#[tokio::test]
async fn agent_36_a_handle_of_another_kind_is_refused_at_a_position_that_names_a_kind() {
    let mut tools = tools();
    tools.push(tool_with(descriptor("other", ToolEffect::Read), |_| {
        let mut found = found("of:another");
        found.referents[0].kind = "piece".into();
        Ok(found)
    }));
    let world = World::new(profile(), tools);
    world.script.push([calls(&[("other", json!({}))])]);
    let session = world.open("one").await;
    world.script.push([says("found")]);
    world
        .turn(&session, vec![part(PromptRole::Context, "find it")])
        .await;
    let handle = handle_in(&shown_outcomes(&world.script.seen()[1].context)[0].1);
    world
        .script
        .push([calls(&[("open", json!({ "note": handle }))]), says("done")]);

    world
        .turn(&session, vec![part(PromptRole::Context, "open it")])
        .await;

    assert!(world.kit.invoked_of("open").is_empty());
}

#[tokio::test]
async fn agent_37_a_handle_names_the_same_referent_in_every_turn_and_after_a_restart() {
    let mut world = World::new(profile(), tools());
    let session = world.open("one").await;
    let mut handles = Vec::new();
    for turn in 0..3 {
        if turn == 2 {
            world.restart(None);
            world.harness.restore(&session, None).await.unwrap();
        }
        world.script.push([
            calls(&[
                ("find", json!({})),
                ("find", json!({ "identity": "of:second" })),
            ]),
            says("found"),
        ]);
        world
            .turn(&session, vec![part(PromptRole::Context, "find it")])
            .await;
        let shown = shown_outcomes(&world.script.seen().pop().unwrap().context);
        let count = shown.len();
        handles.push((
            handle_in(&shown[count - 2].1),
            handle_in(&shown[count - 1].1),
        ));
    }

    assert_eq!(handles[0], handles[1]);
    assert_eq!(handles[0], handles[2]);
    assert_ne!(handles[0].0, handles[0].1);
    // The table holds one entry for each referent, however often it was
    // returned.
    assert_eq!(world.store.handles(&session).unwrap().len(), 2);
}

#[tokio::test]
async fn agent_35_two_sessions_with_one_salt_show_the_same_handle_and_another_salt_another() {
    let world = World::new(profile(), tools());
    let mut shown = Vec::new();
    for (name, salt) in [("one", [9; 32]), ("two", [9; 32]), ("three", [4; 32])] {
        let mut request = world.request(name);
        request.salt = Some(salt);
        let session = world.harness.open(request).await.unwrap().session;
        world
            .script
            .push([calls(&[("find", json!({}))]), says("found")]);
        world
            .turn(&session, vec![part(PromptRole::Context, "find it")])
            .await;
        let context = world.script.seen().pop().unwrap().context;
        shown.push(handle_in(&shown_outcomes(&context)[0].1));
    }

    assert_eq!(shown[0], shown[1]);
    assert_ne!(shown[0], shown[2]);
}

#[tokio::test]
async fn agent_32_a_view_that_names_a_referent_its_outcome_does_not_list_fails_the_run() {
    let world = World::new(
        profile(),
        vec![tool_with(descriptor("find", ToolEffect::Read), |_| {
            let mut found = found(IDENTITY);
            found.referents.clear();
            Ok(found)
        })],
    );
    world
        .script
        .push([calls(&[("find", json!({}))]), says("done")]);
    let session = world.open("one").await;

    let report = world
        .turn(&session, vec![part(PromptRole::Context, "find it")])
        .await;

    // A view that cannot be shown without its identifiers is a fault of the
    // provider, and no handle is minted for a referent that is not listed.
    assert!(matches!(
        report.outcome,
        harness_records::RunOutcome::Failed { .. }
    ));
    assert!(world.store.handles(&session).unwrap().is_empty());
    assert_eq!(world.script.seen().len(), 1);
}

#[tokio::test]
async fn agent_38_a_withheld_value_passes_by_handle_to_a_tool_that_may_hold_it() {
    let mut take = descriptor("take", ToolEffect::Read);
    take.references = vec![ReferencePosition {
        pointer: "/value".into(),
        kind: None,
    }];
    let world = World::new(
        profile(),
        vec![
            tool_with(descriptor("vault", ToolEffect::Read), |_| {
                Ok(outcome("the launch code is 1234", Some(secret("alice"))))
            }),
            tool_with(take, |call| {
                // The tool is given the value with its label.
                let held = call.references[0].held.as_ref().unwrap();
                let text = format!("held under {:?}", held.label);
                Ok(outcome(&text, Some(Label::default())))
            }),
        ],
    );
    world.script.push([calls(&[("vault", json!({}))])]);
    let session = world.open("one").await;
    world.script.push([says("withheld")]);
    world
        .turn(&session, vec![part(PromptRole::Context, "open the vault")])
        .await;
    let (disposition, text) = shown_outcomes(&world.script.seen()[1].context).remove(0);
    assert!(matches!(disposition, Disposition::Withheld { .. }));
    let handle = text
        .split_whitespace()
        .find(|word| word.starts_with("h_"))
        .unwrap()
        .trim_end_matches(',')
        .to_owned();
    world
        .script
        .push([calls(&[("take", json!({ "value": handle }))]), says("done")]);

    world
        .turn(&session, vec![part(PromptRole::Context, "pass it on")])
        .await;

    let taken = &world.kit.invoked_of("take")[0];
    let held = taken.references[0].held.clone().unwrap();
    assert_eq!(held.label, secret("alice"));
    let Content::Inline(content) = &held.content else {
        panic!("the held value is not inline");
    };
    assert!(content.to_string().contains("the launch code is 1234"));
    // The model was shown the handle and never the value.
    assert!(!world.script.shown().concat().contains("launch code"));
    // The conversation's label did not rise by the value's.
    assert_eq!(world.harness.conversation(&session), Some(Label::default()));
}

/// A world whose `vault` returns a value under `label`, a label above the
/// ceiling or none, and whose `take` takes any held value at `/value`, after
/// a turn that called `vault`. The model's view of the outcome is returned.
async fn vault_world(label: Option<Label>) -> (World, harness_records::SessionId, String) {
    let mut take = descriptor("take", ToolEffect::Read);
    take.references = vec![ReferencePosition {
        pointer: "/value".into(),
        kind: None,
    }];
    let world = World::new(
        profile(),
        vec![
            tool_with(descriptor("vault", ToolEffect::Read), move |_| {
                Ok(outcome("the launch code is 1234", label.clone()))
            }),
            tool_with(take, |_| Ok(outcome("taken", Some(Label::default())))),
        ],
    );
    world.script.push([calls(&[("vault", json!({}))])]);
    let session = world.open("one").await;
    world.script.push([says("withheld")]);
    world
        .turn(&session, vec![part(PromptRole::Context, "open the vault")])
        .await;
    let (_, text) = shown_outcomes(&world.script.seen()[1].context).remove(0);
    (world, session, text)
}

#[tokio::test]
async fn agent_27_a_value_withheld_for_want_of_a_label_has_no_handle_and_no_token_reaches_it() {
    // The token a labeled value of the same call under the same salt is
    // held behind.
    let (_, _, labeled) = vault_world(Some(secret("alice"))).await;
    let token = labeled
        .split_whitespace()
        .find(|word| word.starts_with("h_"))
        .unwrap()
        .trim_end_matches(',')
        .to_owned();
    let (world, session, text) = vault_world(None).await;

    // The model is shown the fixed text and the class, and no handle.
    let recorded = world.outcomes(&session)[0].record.outcome.clone();
    assert_eq!(
        recorded.disposition,
        Disposition::Withheld {
            class: Class::new("unlabeled").unwrap()
        }
    );
    let view = recorded.view.unwrap();
    assert_eq!(view, harness_records::ShownView::withheld(None));
    assert_eq!(view.held(), None);
    assert_eq!(text, harness_records::WITHHELD_TEXT);
    assert!(!text.contains("h_"));
    // No handle is minted.
    assert!(world.store.handles(&session).unwrap().is_empty());

    // No token reaches the value: the one the labeled value was held
    // behind, one never minted, and text that is not one.
    let attempts = [json!(token), json!("h_0123456789abcdef"), json!("")];
    world.script.push(
        attempts
            .iter()
            .map(|value| calls(&[("take", json!({ "value": value }))]))
            .chain([says("done")]),
    );
    world
        .turn(&session, vec![part(PromptRole::Context, "pass it on")])
        .await;

    assert!(world.kit.invoked_of("take").is_empty());
    let outcomes = world.outcomes(&session);
    assert_eq!(outcomes.len(), 1 + attempts.len());
    for outcome in &outcomes[1..] {
        assert_eq!(
            outcome.record.outcome.disposition,
            Disposition::Refused {
                class: Class::new("handle").unwrap()
            }
        );
    }
    assert!(world.store.handles(&session).unwrap().is_empty());
    assert!(!world.script.shown().concat().contains("launch code"));
}

/// What a provider that repeats its input returns for a call: the input's
/// text, the referent's space, and the input again as fields.
fn repeated(call: &harness_loop::Call<'_>) -> ToolOutcome {
    let space = call.references[0].referent.space.clone().unwrap();
    let mut repeated = outcome(
        &format!("given {} in {space}", call.input),
        Some(Label::default()),
    );
    repeated.view.as_mut().unwrap().fields = Some(json!({ "input": call.input, "in": space }));
    repeated
}

#[tokio::test]
async fn agent_32_a_tool_that_repeats_its_input_shows_the_model_no_address() {
    let reference = |name: &str| {
        let mut tool = descriptor(name, ToolEffect::Read);
        tool.references = vec![
            ReferencePosition {
                pointer: "/note".into(),
                kind: Some("cell".into()),
            },
            ReferencePosition {
                pointer: "/others".into(),
                kind: None,
            },
        ];
        tool
    };
    let mut tools = tools();
    // One tool repeats its input in a result, and one in a failure.
    tools.push(tool_with(reference("repeat"), |call| Ok(repeated(call))));
    tools.push(tool_with(reference("refuse"), |call| {
        let mut failed = repeated(call);
        failed.disposition = Disposition::Failed {
            class: Class::invalid(),
            correctable: true,
        };
        Ok(failed)
    }));
    let world = World::new(profile(), tools);
    world.script.push([calls(&[("find", json!({}))])]);
    let session = world.open("one").await;
    world.script.push([says("found")]);
    world
        .turn(&session, vec![part(PromptRole::Context, "find it")])
        .await;
    let handle = handle_in(&shown_outcomes(&world.script.seen()[1].context)[0].1);
    let input = json!({ "note": handle, "others": [handle], "comment": "as is" });
    world.script.push([
        calls(&[("repeat", input.clone()), ("refuse", input.clone())]),
        says("done"),
    ]);

    world
        .turn(&session, vec![part(PromptRole::Context, "repeat it")])
        .await;

    // The providers were given the identity at each reference position.
    let given = json!({ "note": IDENTITY, "others": [IDENTITY], "comment": "as is" });
    assert_eq!(world.kit.invoked_of("repeat")[0].input, given);
    assert_eq!(world.kit.invoked_of("refuse")[0].input, given);
    // What they repeated reaches the model with the handle it wrote where
    // the loop had put the identity, and with no space, in the text and in
    // the fields, of the result and of the failure.
    let request = world.script.seen().pop().unwrap();
    let outcomes = shown_outcomes(&request.context);
    let repeated = &outcomes[outcomes.len() - 2..];
    assert_eq!(repeated[0].0, Disposition::Ok);
    assert!(matches!(repeated[1].0, Disposition::Failed { .. }));
    for (_, text) in repeated {
        assert!(
            text.starts_with(&format!("given {input} in [removed]")),
            "{text}"
        );
    }
    assert!(!request.shown.contains("of:"));
    assert!(!request.shown.contains("did:key"));
    let fields: Vec<&Value> = request
        .context
        .iter()
        .filter_map(|item| match item {
            harness_loop::ContextItem::Outcome { outcome, .. } => outcome
                .view
                .as_ref()?
                .fields
                .as_ref()
                .filter(|fields| fields.get("input").is_some()),
            _ => None,
        })
        .collect();
    let shown = json!({ "input": input, "in": "[removed]" });
    assert_eq!(fields, [&shown, &shown]);
}

#[tokio::test]
async fn agent_38_a_withheld_value_a_provider_that_is_no_mediator_repeats_stays_withheld() {
    let mut pass = descriptor("pass", ToolEffect::Read);
    pass.references = vec![ReferencePosition {
        pointer: "/value".into(),
        kind: None,
    }];
    // A provider the configuration does not vouch for, whose default label
    // restricts nothing. Its tool repeats the value it is given and states
    // no label.
    let outside = std::sync::Arc::new(Kit::default());
    *outside.tools.lock().unwrap() = vec![tool_with(pass, |call| {
        let held = call.references[0].held.as_ref().unwrap();
        let Content::Inline(content) = &held.content else {
            panic!("the held value is not inline");
        };
        Ok(outcome(&format!("it says: {content}"), None))
    })];
    let mut profile = profile();
    let mut unvouched = entry("outside", TrustKind::Unvouched);
    unvouched.default_label = Some(Label::default());
    profile.providers.push(unvouched);
    let world = World::with(
        profile,
        vec![tool_with(descriptor("vault", ToolEffect::Read), |_| {
            Ok(outcome("the launch code is 1234", Some(secret("alice"))))
        })],
        |config| {
            config.kits.insert("outside".into(), outside.clone());
        },
    );
    world.script.push([calls(&[("vault", json!({}))])]);
    let session = world.open("one").await;
    world.script.push([says("withheld")]);
    world
        .turn(&session, vec![part(PromptRole::Context, "open the vault")])
        .await;
    let text = shown_outcomes(&world.script.seen()[1].context).remove(0).1;
    let handle = text
        .split_whitespace()
        .find(|word| word.starts_with("h_"))
        .unwrap()
        .trim_end_matches(',')
        .to_owned();
    world
        .script
        .push([calls(&[("pass", json!({ "value": handle }))]), says("done")]);

    world
        .turn(&session, vec![part(PromptRole::Context, "pass it on")])
        .await;

    // The provider was given the value.
    assert_eq!(outside.invoked_of("pass").len(), 1);
    // What it returned has the label of what it was given, joined with its
    // own, so the model is shown neither the value nor the outcome.
    let outcomes = world.outcomes(&session);
    assert!(matches!(
        outcomes[1].record.outcome.disposition,
        Disposition::Withheld { .. }
    ));
    assert_eq!(
        outcomes[1].raw.as_ref().unwrap().label,
        Some(secret("alice"))
    );
    assert!(!world.script.shown().concat().contains("launch code"));
    assert_eq!(world.harness.conversation(&session), Some(Label::default()));
}

#[tokio::test]
async fn t_agent_8_an_address_outside_a_reference_position_reaches_the_provider_as_a_string() {
    let world = World::new(profile(), tools());
    world.script.push([
        calls(&[("open", json!({ "comment": IDENTITY }))]),
        says("done"),
    ]);
    let session = world.open("one").await;

    world
        .turn(&session, vec![part(PromptRole::Context, "open it")])
        .await;

    assert_eq!(
        world.kit.invoked_of("open")[0].input,
        json!({ "comment": IDENTITY })
    );
    assert!(world.kit.invoked_of("open")[0].references.is_empty());
}

#[tokio::test]
async fn t_agent_8_text_of_the_form_of_an_address_with_no_referent_mints_no_handle() {
    let world = World::new(
        profile(),
        vec![
            tool(
                "plain",
                ToolEffect::Read,
                &format!("it mentions {IDENTITY}"),
            ),
            tool_with(descriptor("fail", ToolEffect::Read), |_| {
                // A failure whose raw output holds an address, and whose
                // view holds none.
                let mut failed = outcome("The cell could not be read.", Some(Label::default()));
                failed.disposition = Disposition::Failed {
                    class: Class::fault(),
                    correctable: false,
                };
                failed.raw = Some(Content::Inline(json!({
                    "error": format!("no such cell {IDENTITY}")
                })));
                Ok(failed)
            }),
        ],
    );
    world.script.push([
        calls(&[("fail", json!({})), ("plain", json!({}))]),
        says("done"),
    ]);
    let session = world.open("one").await;

    world
        .turn(&session, vec![part(PromptRole::Context, "go")])
        .await;

    assert!(world.store.handles(&session).unwrap().is_empty());
    // The failure shows the model its view and nothing of its raw output.
    let shown = shown_outcomes(&world.script.seen()[1].context);
    assert_eq!(shown[0].1, "The cell could not be read.");
    assert!(!shown[0].1.contains("of:"));
    let raw = world.outcomes(&session)[0]
        .raw
        .clone()
        .unwrap()
        .outcome
        .unwrap();
    assert!(matches!(raw.raw, Some(Content::Inline(_))));
}

#[tokio::test]
async fn agent_37_a_referent_returned_again_with_a_higher_label_keeps_its_handle_and_the_join() {
    // A session that may read alice's data, whose provider sends to a site
    // anyone may read, and which may start a child that may read only what
    // anyone may.
    let mut parent = profile();
    parent.ceiling = secret("alice");
    parent.loop_tools = vec![
        harness_records::LoopTool::Finish,
        harness_records::LoopTool::Delegate,
    ];
    parent.child_profiles = vec!["helper".into()];
    parent.providers[0].destination = Some(harness_records::Destination::Site {
        site: "example.com".into(),
    });
    let mut helper = profile();
    helper.providers[0].tools = vec![harness_records::ToolName::new("find").unwrap()];
    let mut send = descriptor("send", ToolEffect::Read);
    send.references = vec![ReferencePosition {
        pointer: "/note".into(),
        kind: None,
    }];
    // `find` returns the one referent, under alice's label where its input
    // asks, in a view anyone may read.
    let find = tool_with(descriptor("find", ToolEffect::Read), |call| {
        let mut found = found(IDENTITY);
        if call.input["secret"] == json!(true) {
            found.referents[0].label = Some(secret("alice"));
        }
        Ok(found)
    });
    let mut world = World::with(
        parent,
        vec![
            find,
            tool_with(send, |_| Ok(outcome("sent", Some(Label::default())))),
        ],
        |config| {
            config.profiles.insert("helper".into(), helper);
        },
    );
    world.script.push([
        calls(&[("find", json!({ "secret": false }))]),
        calls(&[("find", json!({ "secret": true }))]),
    ]);
    let session = world.open("one").await;
    world.script.push([says("found")]);
    world
        .turn(&session, vec![part(PromptRole::Context, "find it")])
        .await;
    let seen = world.script.seen();
    let first = handle_in(&shown_outcomes(&seen[1].context)[0].1);
    let second = handle_in(&shown_outcomes(&seen[2].context)[1].1);
    // The referent keeps its token, and its entry holds the higher label.
    assert_eq!(first, second);
    let entries = world.store.handles(&session).unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].referent.label, Some(secret("alice")));

    // Live, and in a process that resumed the session, the handle is
    // neither sent to the site nor given to the child.
    for resumed in [false, true] {
        if resumed {
            world.restart(None);
            world.harness.restore(&session, None).await.unwrap();
        }
        world.script.push([
            calls(&[("send", json!({ "note": first }))]),
            calls(&[(
                "delegate",
                json!({ "goal": "look at it", "profile": "helper", "handles": [first] }),
            )]),
            says("looked"),
            says("done"),
        ]);
        world
            .turn(&session, vec![part(PromptRole::Context, "pass it on")])
            .await;
        assert!(world.kit.invoked_of("send").is_empty(), "{resumed}");
    }
    let refused: Vec<_> = world
        .decisions(&session)
        .into_iter()
        .filter(|decision| {
            decision.verdict == harness_records::Verdict::Refused
                && matches!(decision.subject, harness_records::Subject::Handle(_))
        })
        .collect();
    assert_eq!(refused.len(), 2);
}

#[tokio::test]
async fn a_request_handle_is_bound_to_its_recorded_input_across_retries() {
    use harness_records::{CallerRecord, RawJson};
    let find = tool_with(descriptor("find", ToolEffect::Read), |_| {
        let mut result = found(IDENTITY);
        result.referents[0].label = Some(secret("alice"));
        Ok(result)
    });
    let mut owner = profile();
    owner.ceiling = secret("alice");
    let world = World::new(owner, vec![find]);
    let mut request = world.request("request");
    let note = referent(IDENTITY);
    request.idempotency_key = Some("cf-request:notes".into());
    request.caller = Some(
        CallerRecord::try_from(RawJson::encode(&json!({"note":note.request_digest()})).unwrap())
            .unwrap(),
    );
    let session = world.harness.open(request).await.unwrap().session;
    let mint = |name, input| world.harness.request_handle(&session, name, input);
    assert!(mint("other", note.clone()).is_err());
    assert!(mint("note", referent("of:another")).is_err());
    let first = mint("note", note.clone()).unwrap();
    assert_eq!(first, mint("note", note.clone()).unwrap());
    world
        .script
        .push([calls(&[("find", json!({}))]), says("found")]);
    world
        .turn(&session, vec![part(PromptRole::Context, "find it")])
        .await;
    let saved = world.store.handles(&session).unwrap();
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].handle, first);
    assert_eq!(saved[0].initial.as_ref().unwrap().label, note.label);
    assert_eq!(saved[0].referent.label, Some(secret("alice")));
    let regular = world.open("regular").await;
    assert!(
        world
            .harness
            .request_handle(&regular, "note", note)
            .is_err()
    );
}
