//! The local connector's transient display stream. Its durable result is read
//! through the same authority gate as effect status.

use super::*;

#[derive(Default)]
pub(super) struct Streams {
    buffer: Mutex<Option<Buffer>>,
    changed: watch::Sender<u64>,
}

struct Buffer {
    id: String,
    parts: Vec<String>,
}

impl Streams {
    fn buffer(&self) -> std::sync::MutexGuard<'_, Option<Buffer>> {
        self.buffer
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    pub(super) fn wake(&self) {
        self.changed
            .send_modify(|revision| *revision = revision.wrapping_add(1));
    }

    pub(super) fn begin(&self, id: &str) {
        *self.buffer() = Some(Buffer {
            id: id.into(),
            parts: Vec::new(),
        });
        self.wake();
    }

    pub(super) fn push(&self, id: &str, part: &str) {
        if let Some(buffer) = self.buffer().as_mut().filter(|buffer| buffer.id == id) {
            buffer.parts.push(part.into());
        }
        self.wake();
    }

    pub(super) fn end(&self, id: &str) {
        let mut buffer = self.buffer();
        if buffer.as_ref().is_some_and(|buffer| buffer.id == id) {
            *buffer = None;
        }
        drop(buffer);
        self.wake();
    }

    fn part(&self, id: &str, ordinal: usize) -> Option<String> {
        self.buffer()
            .as_ref()
            .filter(|buffer| buffer.id == id)
            .and_then(|buffer| buffer.parts.get(ordinal))
            .cloned()
    }
}

pub(super) async fn authorized_status(
    app: &App,
    token: Option<String>,
    id: String,
) -> Result<Value> {
    app.with_store(move |store| store.effect_status(token.as_deref(), &id, now() as u64))
        .await
}

pub(crate) async fn subscribe(
    State(app): State<App>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Sse<ReceiverStream<std::result::Result<Frame, Infallible>>>> {
    let fixture = configured(&app)?;
    let token = cookie(&headers, &app.cookie_name);
    authorized_status(&app, token.clone(), id.clone()).await?;
    let mut changed = fixture.streams.changed.subscribe();
    // Keep the sender queue to one frame and recheck authority after waiting
    // for that slot. Connector IO has its own fixed byte budget and continues
    // independently of a slow or disconnected subscriber.
    let (sender, receiver) = mpsc::channel(1);
    tokio::spawn(async move {
        let mut ordinal = 0;
        loop {
            changed.borrow_and_update();
            let Ok(slot) = sender.reserve().await else {
                break;
            };
            let part = fixture.streams.part(&id, ordinal);
            let status = match authorized_status(&app, token.clone(), id.clone()).await {
                Ok(status) => status,
                Err(_) => break,
            };
            if status["kind"] != "pending" {
                slot.send(Ok(Frame::default()
                    .event("settled")
                    .data(status.to_string())));
                break;
            }
            if let Some(part) = part {
                slot.send(Ok(Frame::default()
                    .event("chunk")
                    .data(json!(part).to_string())));
                ordinal += 1;
                continue;
            }
            drop(slot);
            tokio::select! {
                _ = sender.closed() => break,
                result = changed.changed() => {
                    if result.is_err() {
                        break;
                    }
                }
                // Manual cancellation can complete without an active attempt.
                _ = tokio::time::sleep(Duration::from_secs(1)) => {}
            }
        }
    });
    Ok(Sse::new(ReceiverStream::new(receiver)))
}
