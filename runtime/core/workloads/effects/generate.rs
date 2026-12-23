//! TitleGenerator uses the verified repeatable request template. The compiler
//! exposes this template through embed. DerivedRequests::demand supplies the
//! evaluated ModelRequest bytes directly to the installed rule.

use std::{fs, path::Path, process::Command};

use commonfabric_core_exec::{
    demand::Consumer,
    outbox::{Failure, OutboxResponse, derived::*},
};
use commonfabric_core_ir::plan::{ExecutablePlan, decode_executable};
use commonfabric_core_kernel::make_principal;
use commonfabric_core_server::{
    auth::hex,
    connectors::model::{ModelConnector, ModelRequest},
};
use commonfabric_core_store::{outbox::Outbox, sequencer::BatchReport};
use commonfabric_core_verify::verify_plan;
use serde_json::{Value, json};

use super::{figures, space::*};

pub fn input() -> Value {
    serde_json::from_str(include_str!(
        "../../../../base/pattern-language/survey/effects/title.json"
    ))
    .unwrap()
}

fn plan(root: &Path) -> ExecutablePlan {
    let source = root.join("title.ts");
    fs::write(
        &source,
        r#"import {embed, pattern, type PerSpace} from "@commonfabric/pattern-language";
        interface Input { payload: PerSpace<string> }
        export const Title = pattern<Input, { waiting: boolean }>(s => {
            const r = embed({sink:"assistant",text:s.payload,freshness_interval_ms:60000});
            return {waiting:r.pending};
        });"#,
    )
    .unwrap();
    let result = Command::new(env!("CARGO"))
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .args([
            "run",
            "--locked",
            "--quiet",
            "-p",
            "commonfabric-core-compiler",
            "--",
            "--compile",
        ])
        .arg(source)
        .arg("--out-dir")
        .arg(root)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    decode_executable(&fs::read(root.join("root.plan")).unwrap()).unwrap()
}

fn reader(session: u64) -> Demand {
    Demand {
        consumer: Consumer::Subscription { session, id: 1 },
        row: [0; 32],
    }
}

struct Title {
    site: Site,
    hash: Id,
    rule: DerivedRequests,
    ingress: u64,
}

impl Title {
    fn fire(&mut self, out: &mut Outbox, now: i64) -> BatchReport {
        self.ingress += 1;
        let e = event(self.hash, self.ingress, self.site.handler, None, now);
        self.rule.fire(out, &check(&sinks()), e).unwrap()
    }

    fn read(&self, out: &Outbox, session: u64, class: u32, now: u64) -> Option<DerivedState> {
        self.rule
            .read(
                out,
                reader(session),
                class,
                &make_principal(now / 1000, &[team(), private()]),
                now,
            )
            .unwrap()
    }
}

pub async fn run(root: &Path, connector: &mut ModelConnector, approved: &mut Vec<String>) -> Value {
    let plan = plan(root);
    let verified = verify_plan(&plan).unwrap();
    let site = Site::from_plan(
        &verified,
        INSTANCE,
        *plan.rules.keys().next().unwrap(),
        "assistant",
    )
    .unwrap();
    assert_eq!(site.freshness_interval_ms.unwrap().get(), 60_000);
    let binding = Binding {
        sink_id: SINK,
        parameters: b"small".to_vec(),
        allow_demand: true,
        payer: Some(PayerConfig::Viewer),
        grant: GRANT,
        expires_at_ms: 1_000_000,
        debounce_ms: 0,
        max_requests: 8,
        charge_per_request: 1,
        charge_limit: 8,
        interval_ms: 1000.try_into().unwrap(),
    };
    let mut title = Title {
        rule: DerivedRequests::new(site.clone(), binding),
        site,
        hash: verified.hash().0,
        ingress: 1_000_000,
    };
    let mut out = open(install(&root.join("title"), &plan));
    assert!(title.fire(&mut out, 0).outbox.is_empty());
    let request: ModelRequest = serde_json::from_value(input()).unwrap();
    let payload = serde_json::to_vec(&request).unwrap();
    let digest = request_digest(SINK, b"small", &payload);
    assert_eq!(
        hex(&digest),
        "83a1fa5d0dd3fda05ccaa346bd11b786cc7bf146a691e4369bd1becb0d631bd3"
    );
    title
        .rule
        .demand(reader(3), USER, PRIVATE, payload.clone(), 1);
    assert!(title.fire(&mut out, 1).outbox.is_empty());
    assert!(matches!(
        title.read(&out, 3, PRIVATE, 1),
        Some(DerivedState::Failed {
            failure: DerivedFailure::Sink(Failure::Denied),
            ..
        })
    ));
    title.rule.release(reader(3));

    let mut reports = vec![];
    for (now, class) in [(2, TEAM), (3, 0), (60_000, TEAM)] {
        for session in [1, 2] {
            title
                .rule
                .demand(reader(session), USER, class, payload.clone(), now);
        }
        assert!(title.read(&out, 1, class, now).is_none());
        let report = title.fire(&mut out, now as i64);
        assert_eq!(report.outbox.len(), 1);
        let id = report.outbox[0].idempotency_key;
        let key = DerivedRequestKey {
            instance: INSTANCE,
            call_site: title.site.call_site,
            digest,
            label_class: class,
            freshness_bucket: now / 60_000,
        };
        let stored = out.request(id).unwrap().unwrap();
        assert_eq!(
            stored.binding.owning_row,
            Some(key.row_id(&out.store().space_identity().unwrap()))
        );
        assert!(matches!(
            title.read(&out, 2, class, now),
            Some(DerivedState::Pending { request_id, .. }) if request_id == id
        ));
        assert!(title.fire(&mut out, now as i64).outbox.is_empty());
        let mut d = dispatcher(out);
        if now == 2 {
            figures::json(&mut d, id, connector, now as i64).await;
            assert!(d.outbox().egress(id, 1).unwrap().unwrap().retry);
            assert!(d.outbox().response(id).unwrap().is_none());
        }
        let mut metrics = figures::json(&mut d, id, connector, now as i64).await;
        out = open(d.into_store());
        metrics.receive(&mut out, |out| {
            title
                .rule
                .receive(out, response(out, id, title.hash, now as i64))
                .unwrap()
        });
        let Some(DerivedState::Ready {
            payload_bytes,
            response_label,
            ..
        }) = title.read(&out, 1, class, now)
        else {
            panic!("missing title")
        };
        assert_eq!(
            serde_json::from_slice::<Value>(&payload_bytes).unwrap(),
            json!({"title":"Monday Plumbing"})
        );
        assert_eq!(response_label.integrity, model().integrity);
        assert_eq!(response_label, stored.binding.response_label);
        assert!(title.read(&out, 1, PRIVATE, now).is_none());
        let public = make_principal(now / 1000, &[]);
        let visible = title
            .rule
            .read(&out, reader(2), class, &public, now)
            .unwrap();
        assert_eq!(visible.is_some(), class == 0);
        assert!(title.fire(&mut out, now as i64).outbox.is_empty());
        approved.push(hex(&id));
        reports.push(metrics);
    }
    let id = title.fire(&mut out, 120_000).outbox[0].idempotency_key;
    let mut d = dispatcher(out);
    d.sinks_mut().get_mut(&SINK).unwrap().ceiling.clear();
    d.dispatch(connector, 120_000).unwrap();
    assert_eq!(
        d.outbox().response(id).unwrap().unwrap().response,
        OutboxResponse::Error(Failure::Denied)
    );
    assert_eq!(d.outbox().request(id).unwrap().unwrap().attempt, 0);
    json!({
        "team_retry": reports[0],
        "public": reports[1],
        "fresh_bucket": reports[2],
        "integrity": "model",
        "private_demand": "refused",
        "tightened_ceiling": "refused"
    })
}
