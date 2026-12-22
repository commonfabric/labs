//! Files of the session passed by handle: a provider names a file it stored,
//! another tool is given the file and the run's fetches of its bytes
//! (AGENT-48, §18.3.4).

#![cfg(not(target_arch = "wasm32"))]

mod support;

use harness_records::{
    Content, Digest, FILE_KIND, FileRef, IngestSource, Label, PromptRole, ReferencePosition,
    Referent, Span, StatedOrigin, ToolEffect, ToolOutcome, TrustKind,
};
use serde_json::json;
use std::sync::Arc;
use support::*;

const PNG: &[u8] = b"\x89PNG\r\n\x1a\npicture";
const URL: &str = "https://a.example/go";
const FINAL: &str = "https://b.example:8443/pic.png";
const RECEIVED: &str = "2026-12-20T10:00:00Z";

fn fetched(file: &FileRef, value_digest: Digest) -> ToolOutcome {
    let mut out = outcome("", Some(Label::default()));
    out.view.as_mut().unwrap().text = vec![Span::Text("Saved ".into()), Span::Referent(0)];
    out.origin = Some(StatedOrigin {
        origin: IngestSource::UrlFetch {
            url: URL.into(),
            redirects: Vec::new(),
            anonymous: true,
            final_url: FINAL.into(),
        },
        authenticated: None,
        received_at: RECEIVED.into(),
        value_digest,
    });
    out.referents = vec![Referent {
        identity: file.digest.as_str().into(),
        kind: FILE_KIND.into(),
        space: None,
        label: None,
        shape: "image/png".into(),
    }];
    out.raw = Some(Content::File(file.clone()));
    out
}

/// A tool `fetch` that saves the picture under the origin `stated` gives
/// it, and a tool `take` whose input's `file` is a file of the session, which
/// reads the file and says how many bytes it holds.
fn tools(stated: impl Fn(&FileRef) -> Digest + Send + Sync + 'static) -> Vec<KitTool> {
    let mut take = descriptor("take", ToolEffect::Read);
    take.references = vec![ReferencePosition {
        pointer: "/file".into(),
        kind: Some(FILE_KIND.into()),
    }];
    let fetch = descriptor("fetch", ToolEffect::Read);
    vec![
        KitTool {
            descriptor: fetch,
            label: Some(Label::default()),
            behavior: Behavior::Store(
                PNG.to_vec(),
                "image/png".into(),
                Arc::new(move |file| fetched(&file, stated(&file))),
            ),
        },
        tool_with(take, |call| {
            let digest = Digest::new(call.input["file"].as_str().unwrap()).unwrap();
            let bytes = call.files.read(&digest)?;
            let mut taken = outcome(&format!("{} bytes", bytes.len()), Some(Label::default()));
            taken.origin = Some(StatedOrigin {
                origin: IngestSource::UrlFetch {
                    url: URL.into(),
                    redirects: Vec::new(),
                    anonymous: true,
                    final_url: URL.into(),
                },
                authenticated: None,
                received_at: RECEIVED.into(),
                value_digest: Digest::of(b"taken"),
            });
            Ok(taken)
        }),
    ]
}

fn labeled_by_origin() -> harness_records::Profile {
    let mut profile = profile();
    let mut kit = entry("kit", TrustKind::LabeledByOrigin);
    kit.default_label = Some(Label::default());
    profile.providers = vec![kit];
    profile
}

/// The handle the `fetch` outcome showed the model.
fn handle_in(text: &str) -> String {
    text.strip_prefix("Saved ")
        .unwrap_or_else(|| panic!("the model was shown {text:?}"))
        .to_owned()
}

/// Runs a turn in which the kit, the host's fetcher where `fetcher` is true,
/// fetches the picture and then takes it by the handle the model was shown.
/// Returns the world, the session and the references `take` was given.
async fn fetch_and_take(
    fetcher: bool,
    stated: impl Fn(&FileRef) -> Digest + Send + Sync + 'static,
) -> (
    World,
    harness_records::SessionId,
    Vec<harness_loop::Reference>,
) {
    let world = World::new(labeled_by_origin(), tools(stated));
    world
        .kit
        .fetcher
        .store(fetcher, std::sync::atomic::Ordering::SeqCst);
    let script = world.script.clone();
    *world.script.on_request.lock().unwrap() = Some(Box::new(move |seen| {
        match shown_outcomes(&seen.context).as_slice() {
            [] => script.push([calls(&[("fetch", json!({}))])]),
            [(_, saved)] => {
                let handle = handle_in(saved);
                script.push([calls(&[("take", json!({ "file": handle }))])]);
            }
            _ => script.push([says("done")]),
        }
    }));
    let session = world.open("one").await;
    world
        .turn(&session, vec![part(PromptRole::Context, "save it")])
        .await;
    let references = world.kit.invoked_of("take")[0].references.clone();
    (world, session, references)
}

#[tokio::test]
async fn a_file_passed_by_handle_states_its_runs_fetch() {
    let (world, session, references) = fetch_and_take(true, |file| file.digest.clone()).await;
    let digest = Digest::of(PNG);
    let [reference] = references.as_slice() else {
        panic!("take was given {references:?}");
    };
    assert_eq!(reference.referent.kind, FILE_KIND);
    assert_eq!(reference.referent.identity, digest.as_str());
    assert_eq!(
        reference.fetches,
        [harness_loop::Fetch {
            received_at: RECEIVED.into(),
            url: URL.into(),
            redirects: Vec::new(),
            final_url: FINAL.into(),
        }]
    );
    // The tool read the file it was passed.
    let outcomes = world.outcomes(&session);
    let shown = outcomes[1].record.outcome.view.as_ref().unwrap();
    assert_eq!(shown.text, format!("{} bytes", PNG.len()));
    // The model was shown a handle and never the digest.
    assert!(!world.script.shown().concat().contains(digest.as_str()));
}

#[tokio::test]
async fn a_file_whose_bytes_no_fetch_received_states_no_fetch() {
    let (_, _, references) = fetch_and_take(true, |_| Digest::of(b"other bytes")).await;
    assert!(references[0].fetches.is_empty());
}

#[tokio::test]
async fn a_fetch_stated_by_a_provider_that_is_not_the_hosts_fetcher_is_not_stated() {
    // The provider labels by origin and states the fetch, but did not make it.
    let (world, session, references) = fetch_and_take(false, |file| file.digest.clone()).await;
    assert_eq!(references.len(), 1);
    assert!(references[0].fetches.is_empty());
    // The tool was still given the file.
    let outcomes = world.outcomes(&session);
    let shown = outcomes[1].record.outcome.view.as_ref().unwrap();
    assert_eq!(shown.text, format!("{} bytes", PNG.len()));
}

#[tokio::test]
async fn a_later_run_given_the_handle_receives_the_file_and_no_fetch() {
    let (world, session, _) = fetch_and_take(true, |file| file.digest.clone()).await;
    let handle = handle_in(&shown_outcomes(&world.script.seen()[1].context)[0].1);
    let script = world.script.clone();
    *world.script.on_request.lock().unwrap() = Some(Box::new(move |seen| {
        if shown_outcomes(&seen.context).len() < 3 {
            script.push([calls(&[("take", json!({ "file": handle.clone() }))])]);
        } else {
            script.push([says("done")]);
        }
    }));
    world
        .turn(&session, vec![part(PromptRole::Context, "take it again")])
        .await;
    let later = world.kit.invoked_of("take").pop().unwrap();
    assert_eq!(world.kit.invoked_of("take").len(), 2);
    assert!(later.references[0].fetches.is_empty());
}

#[tokio::test]
async fn a_provider_that_names_a_file_it_did_not_store_fails_the_run() {
    let world = World::new(
        labeled_by_origin(),
        vec![tool_with(descriptor("fetch", ToolEffect::Read), |_| {
            let file = FileRef {
                digest: Digest::of(b"another provider's file"),
                bytes: 23,
                media_type: None,
            };
            Ok(fetched(&file, file.digest.clone()))
        })],
    );
    world
        .script
        .push([calls(&[("fetch", json!({}))]), says("done")]);
    let session = world.open("one").await;
    let report = world
        .turn(&session, vec![part(PromptRole::Context, "save it")])
        .await;
    assert!(matches!(
        report.outcome,
        harness_records::RunOutcome::Failed { .. }
    ));
    assert!(world.store.handles(&session).unwrap().is_empty());
}
