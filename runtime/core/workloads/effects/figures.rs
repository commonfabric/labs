//! Measures display latency and durable response batches separately from
//! SQLite bookkeeping on the space writer. Times exclude fixture setup.

use std::{collections::BTreeMap, time::Instant};

use commonfabric_core_exec::{
    Value,
    cfc::Access,
    client::BrowserCore,
    outbox::{OutboxResponse, State},
    render::Change,
    streams::{Displays, StreamRequest, StreamState, StreamTarget, Streams},
};
use commonfabric_core_ir::plan::HoleId;
use commonfabric_core_kernel::{LabelDictionary, MemoPosition};
use commonfabric_core_server::connectors::{OutboxDispatcher, Progress, model::ModelConnector};
use commonfabric_core_store::{binding::Store, outbox::Outbox, sequencer::BatchReport};
use serde::Serialize;

use super::{
    peer::{CHUNKS, part},
    space::*,
};

#[path = "../../tests/browser/fixture.rs"]
#[allow(dead_code)]
mod browser;

#[derive(Default, Serialize)]
pub struct Figures {
    ttfc_ms: Option<f64>,
    chunks_delivered: usize,
    unauthorized_frames: usize,
    intermediate_commits: u64,
    durable_response_batches: u64,
    terminal_dispatch_transactions: u64,
    outbox_reopen_transactions: u64,
    commits_per_response: u64,
    receiver_transactions: u64,
}

fn batch(store: &Store) -> u64 {
    store
        .reader()
        .unwrap()
        .read(|s| Ok(s.image_positions()?.batch))
        .unwrap()
}

impl Figures {
    /// Counts the actual SQLite transactions of the handler and independently
    /// verifies the advance of the durable batch number on disk.
    pub fn receive(&mut self, out: &mut Outbox, run: impl FnOnce(&mut Outbox) -> BatchReport) {
        let before = batch(out.store());
        self.outbox_reopen_transactions = out.store().take_work().transactions;
        let report = run(out);
        self.receiver_transactions = out.store().take_work().transactions;
        self.commits_per_response = self.intermediate_commits
            + self.terminal_dispatch_transactions
            + self.outbox_reopen_transactions
            + self.receiver_transactions;
        self.durable_response_batches = batch(out.store()) - before;
        assert_eq!(report.accepted, 1);
        assert_eq!(report.events_processed, 1);
        assert_eq!(report.durable.batch, before + 1);
        assert_eq!(self.durable_response_batches, 1);
    }
}

async fn next(d: &mut OutboxDispatcher, id: Id, connector: &ModelConnector, now: i64) -> Progress {
    loop {
        match d.next_frame(id, connector, now).unwrap() {
            Progress::Pending => tokio::task::yield_now().await,
            frame => return frame,
        }
    }
}

pub async fn json(
    d: &mut OutboxDispatcher,
    id: Id,
    connector: &mut ModelConnector,
    now: i64,
) -> Figures {
    d.dispatch(connector, now).unwrap();
    d.outbox().store().take_work();
    assert_eq!(next(d, id, connector, now).await, Progress::End);
    Figures {
        terminal_dispatch_transactions: d.outbox().store().take_work().transactions,
        ..Default::default()
    }
}

pub async fn stream(
    d: &mut OutboxDispatcher,
    id: Id,
    connector: &mut ModelConnector,
    interrupt: bool,
) -> Figures {
    let request = d.outbox().request(id).unwrap().unwrap();
    assert_eq!(request.binding.response_label, model());
    let mut plan = browser::fixture();
    browser::scan_template(&mut plan, browser::REL, browser::ROW);
    let mut client = BrowserCore::default();
    client.first(browser::baseline(&plan)).unwrap();
    let instance = client
        .tick(0.)
        .unwrap()
        .changes
        .into_iter()
        .find_map(|change| match change {
            Change::SetHole { instance, .. } => Some(instance),
            _ => None,
        })
        .unwrap();
    let target = |subscription| StreamTarget {
        subscription,
        instance: instance.clone(),
        hole: HoleId(0),
    };
    let allowed = Access {
        facts: vec![team()],
        display: vec![team()],
        ..Default::default()
    };
    let position = MemoPosition::default();
    let (viewer, display) = allowed.clearances(1, position);
    let (denied, screen) = Access::default().clearances(1, position);
    let mut access = BTreeMap::from([
        (1, allowed.clearances(1, position)),
        (2, (denied, display)),
        (5, (viewer, screen)),
        (3, allowed.clearances(1, position)),
        (4, allowed.clearances(1, position)),
    ]);
    let mut labels = LabelDictionary::new();
    let mut streams = Streams::default();
    let mut figures = Figures::default();
    let mut expected = String::new();
    let mut revoked = 0;
    let mut replayed = 0;
    let mut late_chunks = 0;
    let binding = StreamRequest {
        id,
        response_label: request.binding.response_label,
        max_response_bytes: LIMIT,
        expires_at_ms: request.expires_at_ms,
    };
    {
        let mut displays = Displays {
            now_ms: 1,
            labels: &mut labels,
            clearances: &access,
            send: &mut |_| panic!("empty stream"),
        };
        assert_eq!(streams.open(binding, target(1), &mut displays), Ok(None));
        for sub in [2, 3, 5] {
            streams.mount(id, target(sub), &mut displays).unwrap();
        }
    }
    let before = batch(d.outbox().store());
    let start = Instant::now();
    d.dispatch(connector, 1).unwrap();
    d.outbox().store().take_work();
    loop {
        let frame = next(d, id, connector, 1).await;
        let Progress::Chunk(bytes, label) = frame else {
            break;
        };
        let index = figures.chunks_delivered;
        if index == 1 {
            let changed = MemoPosition {
                grants: 1,
                policy: 0,
            };
            labels.advance_positions(changed).unwrap();
            for sub in [1, 4] {
                access.insert(sub, allowed.clearances(1, changed));
            }
        }
        let mut displays = Displays {
            now_ms: 1,
            labels: &mut labels,
            clearances: &access,
            send: &mut |frame| match frame.target.subscription {
                1 => {
                    let seq = index as u64 + 2;
                    client
                        .stream(
                            seq,
                            1,
                            frame.target.instance.clone(),
                            frame.target.hole,
                            frame.text.into(),
                        )
                        .unwrap();
                    let update = client.tick(seq as f64).unwrap();
                    let [
                        Change::SetHole {
                            instance: actual,
                            hole: HoleId(0),
                            value,
                        },
                    ] = update.changes.as_slice()
                    else {
                        panic!("expected a single text hole update");
                    };
                    if index == 0 {
                        figures.ttfc_ms = Some(start.elapsed().as_nanos() as f64 / 1_000_000.);
                    }
                    assert_eq!(actual, &instance);
                    assert_eq!(*value.value, Value::Text(frame.text.into()));
                    assert_eq!(frame.chunk, Some(part(index).as_str()));
                    figures.chunks_delivered += 1;
                }
                3 if index == 0 => revoked += 1,
                4 if frame.chunk.is_none() => {
                    assert_eq!(frame.text, part(0));
                    replayed += 1;
                }
                4 => {
                    assert_eq!(frame.chunk, Some(part(index).as_str()));
                    late_chunks += 1;
                }
                _ => figures.unauthorized_frames += 1,
            },
        };
        if index == 1 {
            streams.mount(id, target(4), &mut displays).unwrap();
        }
        assert_eq!(streams.chunk(id, &bytes, &label, &mut displays), None);
        assert_eq!(figures.chunks_delivered, index + 1);
        expected.push_str(&part(index));
        assert!(d.outbox().response(id).unwrap().is_none());
        figures.intermediate_commits += d.outbox().store().take_work().transactions;
        assert_eq!(figures.intermediate_commits, 0);
        if interrupt {
            assert_eq!(
                d.outbox().request(id).unwrap().unwrap().state,
                State::Reserved
            );
            std::process::exit(super::INTERRUPTED);
        }
    }
    figures.terminal_dispatch_transactions = d.outbox().store().take_work().transactions;
    let done = streams
        .end(
            id,
            Ok(b""),
            &mut Displays {
                now_ms: 1,
                labels: &mut labels,
                clearances: &access,
                send: &mut |_| panic!("unexpected terminal frame"),
            },
        )
        .unwrap();
    assert_eq!(done.state, StreamState::Ended);
    assert_eq!(done.bytes.unwrap(), expected.as_bytes());
    assert_eq!(batch(d.outbox().store()), before);
    let event = d.outbox().response(id).unwrap().unwrap();
    assert_eq!(event.label, MODEL);
    assert_eq!(
        event.response,
        OutboxResponse::Ok(serde_json::to_vec(&serde_json::json!({"text":expected})).unwrap())
    );
    assert_eq!(figures.chunks_delivered, CHUNKS);
    assert_eq!(figures.unauthorized_frames, 0);
    assert_eq!((revoked, replayed, late_chunks), (1, 1, CHUNKS - 1));
    figures
}
