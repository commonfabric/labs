//! Provider boundary tests with a scripted, non-networked page (tier 1).

#![forbid(unsafe_code)]
#![cfg(not(target_arch = "wasm32"))]

use std::{sync::Mutex, time::Duration};

use harness_browsing::Browsing;
use harness_kit::{
    browser::{BrowserHost, Reply},
    scenario::kit_base_profile,
};
use harness_loop::{BoxFuture, Call, Canceled, Fault, Files, Opening, Progress, Provider};
use harness_records::{
    AttachmentBounds, CallContext, Class, Digest, Disposition, EffectClass, FileRef, IngestSource,
    Label, ProviderEntry, Timestamp, ToolName, ToolOutcome,
};
use serde_json::{Value, json};

const SITE: &str = "https://bread.test";
const LIMIT: Duration = Duration::from_secs(5);

fn entry(address: &str) -> Value {
    json!({
        "name":"browser","trust":"labeled-by-origin","required":true,"mediator":"host",
        "default_label":Label::default(), "tools":["browser_observe","browser_navigate","browser_type","browser_click"],
        "destination":{"kind":"tool-endpoint"},
        "source":{"built_in":{"provider":"browsing","settings":{"site":SITE,"host":address}}}
    })
}

fn provider(value: Value) -> Result<Browsing, Fault> {
    Browsing::new(
        &serde_json::from_value(value).unwrap(),
        Some(Label::default()),
    )
}

#[test]
fn t_tool_11_configuration_requires_a_fixed_site_and_explicit_destination() {
    let base = entry("127.0.0.1:8080");
    assert!(provider(base.clone()).is_ok());
    for (path, value) in [
        ("/source/built_in/settings/host", json!("10.0.0.1:1234")),
        ("/source/built_in/settings/host", json!("127.0.0.1:0")),
        ("/source/built_in/settings/host", json!("file:///tmp/host")),
        ("/source/built_in/settings/site", json!("https://other.org")),
        ("/trust", json!("mediator")),
        ("/default_label", Value::Null),
        ("/destination", Value::Null),
        (
            "/destination",
            json!({"kind":"site","site":"https://other.test"}),
        ),
        ("/destination", json!({"kind":"open-internet"})),
        ("/tools", json!(["web_search"])),
    ] {
        let mut bad = base.clone();
        *bad.pointer_mut(path).unwrap() = value;
        assert!(provider(bad).is_err(), "{path}");
    }
    for name in ["secret", "home", "work_root", "script"] {
        let mut bad = base.clone();
        bad["source"]["built_in"]["settings"][name] = json!("local");
        assert!(provider(bad).is_err());
    }
    assert!(Browsing::new(&serde_json::from_value(base).unwrap(), None).is_err());
}

#[test]
fn open_internet_rejects_local_names_literals_and_ambiguous_origins() {
    let mut base = entry("[::1]:8080");
    base["destination"] = json!({"kind":"open-internet"});
    for site in [
        "http://example.org",
        "file:///tmp/input",
        "javascript:alert(1)",
        "https://localhost",
        "https://example.local",
        "https://example.internal",
        "https://a.localhost",
        "https://127.0.0.1",
        "https://10.0.0.1",
        "https://169.254.169.254",
        "https://[::1]",
        "https://[::ffff:7f00:1]",
        "https://0x7f.1",
        "https://127.0.0.0xff",
        "https://2130706433",
        "https://0177.0.0.1",
        "https://x@y.com",
        "https://example.org/",
        "https://example.org:443",
        "https://example.org#x",
        "https://example.org?x",
        "https://a%2eb.org",
        "https://example.org\\@localhost",
    ] {
        base["source"]["built_in"]["settings"]["site"] = json!(site);
        assert!(provider(base.clone()).is_err(), "{site}");
    }
    base["source"]["built_in"]["settings"]["site"] = json!("https://example.org");
    assert!(provider(base.clone()).is_ok());
    let private =
        serde_json::from_value(json!({"confidentiality":[[{"user":"baker"}]],"integrity":[]}))
            .unwrap();
    assert!(Browsing::new(&serde_json::from_value(base).unwrap(), Some(private)).is_err());
}

#[derive(Default)]
struct Storage(Mutex<Vec<Vec<u8>>>);

impl Files for Storage {
    fn put(
        &self,
        data: Vec<u8>,
        media_type: Option<String>,
    ) -> BoxFuture<'_, Result<FileRef, Fault>> {
        Box::pin(async move {
            let file = FileRef {
                digest: Digest::of(&data),
                bytes: data.len() as u64,
                media_type,
            };
            self.0.lock().unwrap().push(data);
            Ok(file)
        })
    }
    fn read(&self, _: &Digest) -> Result<Vec<u8>, Fault> {
        panic!("unexpected file access")
    }
}

impl Progress for Storage {
    fn report(&self, _: &str) {
        panic!("unexpected unmediated content")
    }
}

struct Reader {
    provider: Browsing,
    context: CallContext,
    files: Storage,
    canceled: Canceled,
}

impl Reader {
    async fn open(host: &BrowserHost, png_limit: u64) -> Self {
        Self::with_bounds(host, png_limit, Label::default(), Label::default()).await
    }

    async fn with_bounds(
        host: &BrowserHost,
        png_limit: u64,
        ceiling: Label,
        release: Label,
    ) -> Self {
        let entry: ProviderEntry =
            serde_json::from_value(entry(&host.address().to_string())).unwrap();
        let provider = Browsing::new(&entry, Some(release)).unwrap();
        let mut profile = kit_base_profile().unwrap();
        profile.ceiling = ceiling.clone();
        profile.providers.push(entry);
        profile.attachments = Some(AttachmentBounds {
            media_types: vec!["image/png".into()],
            max_bytes: png_limit,
        });
        let profile = profile.map_secrets(|_| unreachable!());
        let context = CallContext {
            call: "first".into(),
            session: "reader".into(),
            run: "task".into(),
            ceiling,
            conversation: Label::default(),
            evidence: vec![],
            delegate: None,
            deadline: Timestamp(u64::MAX),
        };
        let tools = provider
            .open(Opening {
                session: &context.session,
                profile: &profile,
                entry: &profile.providers[0],
                workspace: "/unused",
                parent: None,
                hops: 0,
            })
            .await
            .unwrap();
        assert_eq!(tools.len(), 4);
        for (tool, effect) in tools.iter().zip([
            EffectClass::Read,
            EffectClass::Change,
            EffectClass::External,
            EffectClass::External,
        ]) {
            assert_eq!(tool.descriptor.effect.widest(), effect);
            assert!(!tool.descriptor.concurrent);
        }
        Self {
            provider,
            context,
            files: Storage::default(),
            canceled: Canceled::new(),
        }
    }

    async fn read(&self, kind: &str) -> ToolOutcome {
        self.provider
            .invoke(Call {
                observations: None,
                ifc: None,
                context: &self.context,
                tool: &ToolName::new("browser_observe").unwrap(),
                input: &json!({"kind":kind}),
                references: &[],
                canceled: &self.canceled,
                files: &self.files,
                progress: &self.files,
            })
            .await
            .unwrap()
    }
}

#[tokio::test]
async fn t_agent_7_dom_is_bounded_and_stamped_with_the_committed_origin() {
    let host = BrowserHost::start(SITE, |_| {
        Some(Reply::page(
            "https://bread.test/list",
            json!({"kind":"dom","title":"List","dom":"<button>Order</button>"}),
        ))
    })
    .unwrap();
    let reader = Reader::open(&host, 0).await;
    let result = reader.read("dom").await;
    assert_eq!(result.disposition, Disposition::Ok);
    let stamp = result.origin.unwrap();
    assert!(stamp.authenticated.is_none());
    assert_eq!(
        stamp.origin,
        IngestSource::UrlFetch {
            url: format!("{SITE}/"),
            final_url: format!("{SITE}/list")
        }
    );
    drop(reader);
    assert!(host.disconnected(LIMIT));
}

#[tokio::test]
async fn only_the_confirmed_site_can_stand_in_for_an_unparseable_address() {
    let malformed = "https://[invalid/menu";
    for (url, site, accepted) in [
        (malformed, Some(SITE), true),
        (malformed, None, false),
        (malformed, Some("https://other.test"), false),
        ("https://other.test/menu", Some(SITE), false),
        ("http://bread.test/menu", Some(SITE), false),
    ] {
        let host = BrowserHost::start(SITE, move |_| {
            let mut reply = Reply::page(url, json!({"kind":"text","title":"Menu","text":"Rye"}));
            if let Some(site) = site {
                reply.body["site"] = json!(site);
            }
            Some(reply)
        })
        .unwrap();
        let reader = Reader::open(&host, 0).await;
        let result = reader.read("text").await;
        if accepted {
            assert_eq!(result.disposition, Disposition::Ok);
            assert_eq!(json!(result.raw)["inline"]["url"], SITE);
        } else {
            assert!(matches!(result.disposition, Disposition::Failed { .. }));
        }
    }
}

#[tokio::test]
async fn rejects_cross_origin_commits_malformed_and_oversize_results() {
    for (url, result) in [
        (
            "https://bread.test.evil.org/",
            json!({"kind":"text","title":"","text":"secret"}),
        ),
        (
            "https://bread.test@evil.org/",
            json!({"kind":"text","title":"","text":"secret"}),
        ),
        (
            "https://bread.test/\\evil.org",
            json!({"kind":"text","title":"","text":"secret"}),
        ),
        (
            SITE,
            json!({"kind":"text","title":"","text":"x","evidence":"secret"}),
        ),
        (SITE, json!({"kind":"done"})),
        (
            SITE,
            json!({"kind":"text","title":"x".repeat(1025),"text":"x"}),
        ),
        (
            SITE,
            json!({"kind":"text","title":"","text":"x".repeat(65537)}),
        ),
        (
            SITE,
            json!({"kind":"text","title":"","text":"x".repeat(262145)}),
        ),
    ] {
        let host =
            BrowserHost::start(SITE, move |_| Some(Reply::page(url, result.clone()))).unwrap();
        let reader = Reader::open(&host, 0).await;
        let result = reader.read("text").await;
        assert!(
            matches!(result.disposition, Disposition::Failed { .. }),
            "{url}"
        );
        assert!(result.view.is_none() && result.raw.is_none());
        assert!(host.disconnected(LIMIT));
    }
}

#[tokio::test]
async fn screenshots_require_a_bounded_png_and_a_profile_grant() {
    let png = harness_kit::browser::PNG;
    let mut oversized = png.to_vec();
    oversized[16..20].copy_from_slice(&4097u32.to_be_bytes());
    for (limit, data, allowed) in [
        (0, png.to_vec(), false),
        (16, png.to_vec(), false),
        (256, vec![7; 50], false),
        (256, oversized, false),
        (256, png.to_vec(), true),
    ] {
        let host = BrowserHost::start(SITE, move |_| {
            let mut reply = Reply::page(SITE, json!({"kind":"screenshot","bytes":data.len()}));
            reply.image = data.clone();
            Some(reply)
        })
        .unwrap();
        let reader = Reader::open(&host, limit).await;
        let result = reader.read("screenshot").await;
        assert_eq!(result.disposition == Disposition::Ok, allowed);
        assert_eq!(host.recorded().is_empty(), limit == 0);
        assert_eq!(reader.files.0.lock().unwrap().len(), usize::from(allowed));
        if allowed {
            let view = result.view.unwrap();
            assert_eq!(view.attachments[0].digest, Digest::of(png));
            assert_eq!(view.attachments[0].media_type, "image/png");
        }
    }
}

#[tokio::test]
async fn cancellation_shutdown_and_dropping_a_pending_exchange_retire_the_page() {
    for mode in ["signal", "cancel", "close", "drop", "timeout"] {
        let sent = Canceled::new();
        let received = sent.clone();
        let host = BrowserHost::start(SITE, move |_| {
            received.cancel();
            None
        })
        .unwrap();
        let reader = Reader::open(&host, 0).await;
        {
            let mut pending = Box::pin(reader.read("text"));
            tokio::select! {
                _ = &mut pending => panic!("host sent no result"),
                () = sent.canceled() => {}
            }
            match mode {
                "timeout" => {
                    tokio::time::pause();
                    tokio::time::advance(Duration::from_secs(61)).await;
                    assert_eq!(
                        (&mut pending).await.disposition,
                        Disposition::Failed {
                            class: Class::timeout(),
                            correctable: false
                        }
                    );
                    tokio::time::resume();
                }
                "signal" => reader.canceled.cancel(),
                "cancel" => reader.provider.cancel(&reader.context.call).await,
                "close" => {
                    let (_, outcome) = tokio::join!(reader.provider.close(), &mut pending);
                    assert!(matches!(outcome.disposition, Disposition::Failed { .. }));
                }
                _ => {}
            }
            if matches!(mode, "signal" | "cancel") {
                assert_eq!(
                    pending.await.disposition,
                    Disposition::Failed {
                        class: Class::interrupted(),
                        correctable: false
                    }
                );
            }
        }
        assert!(host.disconnected(LIMIT), "{mode}");
    }
}

#[tokio::test]
async fn expired_calls_and_cross_session_access_never_reach_the_host() {
    let host = BrowserHost::start(SITE, |_| None).unwrap();
    let mut reader = Reader::open(&host, 0).await;
    reader.context.deadline = Timestamp(0);
    assert_eq!(
        reader.read("text").await.disposition,
        Disposition::Failed {
            class: Class::timeout(),
            correctable: false
        }
    );
    reader.context.session = "parent".into();
    assert_eq!(
        reader.read("text").await.disposition,
        Disposition::Refused {
            class: Class::authority()
        }
    );
    assert!(host.recorded().is_empty());
}

#[tokio::test]
async fn a_page_requires_both_bounds_and_keeps_the_first_input_across_public_calls() {
    let host = BrowserHost::start(SITE, |_| {
        Some(Reply::page(
            "https://bread.test/list",
            json!({"kind":"text","title":"List","text":"bread"}),
        ))
    })
    .unwrap();
    let private: Label =
        serde_json::from_value(json!({"confidentiality":[[{"user":"baker"}]],"integrity":[]}))
            .unwrap();
    for (ceiling, release) in [
        (private.clone(), Label::default()),
        (Label::default(), private.clone()),
    ] {
        let mut reader = Reader::with_bounds(&host, 0, ceiling, release).await;
        reader.context.conversation = private.clone();
        assert!(matches!(
            reader.read("text").await.disposition,
            Disposition::Refused { .. }
        ));
        assert_eq!(reader.provider.retained_inputs(), Some(Label::default()));
    }
    assert!(host.recorded().is_empty());
    let mut reader = Reader::with_bounds(&host, 0, private.clone(), private.clone()).await;
    reader.context.conversation = private.clone();
    assert_eq!(reader.read("text").await.disposition, Disposition::Ok);
    reader.context.call = "second".into();
    reader.context.conversation = Label::default();
    assert_eq!(reader.read("text").await.disposition, Disposition::Ok);
    assert_eq!(reader.provider.retained_inputs(), Some(private));
    assert_eq!(host.recorded().len(), 2);
}

#[tokio::test]
async fn the_host_records_script_input_handoff_and_takeover_for_the_connection() {
    for action in [
        "evaluate", "fill", "type", "select", "press", "handoff", "takeover", "click",
    ] {
        let host = BrowserHost::start(SITE, move |r| {
            let mut page = Reply::page(
                "https://me:secret@bread.test/news#fragment",
                json!({"kind":"text","text":"Rye","title":"List"}),
            );
            if r.connection == 0 {
                page.body["actions"] = json!([action]);
            }
            Some(page)
        })
        .unwrap();
        let reader = Reader::open(&host, 0).await;
        let result = reader.read("text").await;
        assert_eq!(result.disposition, Disposition::Ok, "{action}");
        let raw = json!(result.raw);
        assert_eq!(raw["inline"]["written"], action != "click");
        assert_eq!(raw["inline"]["url"], "https://bread.test/news");
        let fresh = Reader::open(&host, 0).await;
        assert_eq!(
            json!(fresh.read("text").await.raw)["inline"]["written"],
            false
        );
    }
}
