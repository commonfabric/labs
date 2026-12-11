//! Subscriptions retain only the last authorized output sent to one viewer.

use std::{
    collections::BTreeMap,
    convert::Infallible,
    sync::{Arc, Mutex},
    time::Duration,
};

use axum::{
    extract::{Query, State},
    http::HeaderMap,
    response::{
        IntoResponse, Response, Sse,
        sse::{Event as Frame, KeepAlive},
    },
};
use serde_json::{Value, json};
use tokio::{
    sync::{mpsc, watch},
    time::Instant,
};
use tokio_stream::{StreamExt, wrappers::ReceiverStream};

use crate::{
    App, Failure, Result, SearchQuery, ViewQuery, authenticated, cookie,
    store::{Change, TopicSearch},
    view_delta,
};

/// A watch coalesces dirty notifications until this subscriber can read again.
#[derive(Default)]
pub(crate) struct Watches(Mutex<BTreeMap<Change, watch::Sender<()>>>);

impl Watches {
    fn register(self: &Arc<Self>, scope: Change) -> Result<Watch> {
        let mut scopes = self.0.lock().map_err(Failure::internal)?;
        let receiver = scopes
            .entry(scope.clone())
            .or_insert_with(|| watch::channel(()).0)
            .subscribe();
        Ok(Watch {
            scope,
            watches: self.clone(),
            receiver: Some(receiver),
        })
    }

    pub(crate) fn watching(&self, scope: &Change) -> bool {
        self.0
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .get(scope)
            .is_some_and(|sender| sender.receiver_count() > 0)
    }

    pub(crate) fn publish(&self, scope: &Change) {
        let scopes = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(sender) = scopes.get(scope) {
            sender.send_replace(());
        }
    }
}

struct Watch {
    scope: Change,
    watches: Arc<Watches>,
    receiver: Option<watch::Receiver<()>>,
}

impl Drop for Watch {
    fn drop(&mut self) {
        self.receiver.take();
        let mut scopes = self.watches.0.lock().unwrap_or_else(|e| e.into_inner());
        if scopes
            .get(&self.scope)
            .is_some_and(|sender| sender.receiver_count() == 0)
        {
            scopes.remove(&self.scope);
        }
    }
}

fn revision(reply: &Value) -> Result<u64> {
    reply["revision"]
        .as_u64()
        .ok_or_else(|| Failure::new(500, "Invalid view revision"))
}

pub(crate) async fn subscribe(
    State(app): State<App>,
    headers: HeaderMap,
    Query(query): Query<ViewQuery>,
) -> Result<Response> {
    let token = cookie(&headers, &app.cookie_name);
    let watches = app.changes.watches.clone();
    let (reply, watch, preference, consumer) = app
        .db
        .with_view(query.clone(), token.clone(), {
            let query = query.clone();
            move |db, actor, candidate| {
                let consumer = db.retain_shared_view(&query.workload, actor, query.instance);
                let (scope, turn) =
                    db.read_scoped_with_image(&query.workload, actor, query.instance, candidate)?;
                let has_paging = scope.scope.is_empty()
                    && query.workload == "topics"
                    && turn.reply["view"].get("topicPaging").is_some();
                // The writer cannot change state between this read and registration.
                let watch = watches.register(scope)?;
                let preference = has_paging
                    .then(|| {
                        watches.register(Change {
                            workload: query.workload.clone(),
                            scope: actor.id.clone(),
                        })
                    })
                    .transpose()?;
                Ok((turn.reply, watch, preference, consumer))
            }
        })
        .await?;
    let base = revision(&reply)?;
    let state = view_delta::visible_state(&reply);
    let mut snapshot = state.clone();
    snapshot["kind"] = json!("snapshot");
    snapshot["revision"] = json!(base);
    snapshot["actor"] = reply["actor"].clone();
    let (sender, receiver) = mpsc::channel(1);
    sender.try_send(snapshot).map_err(Failure::internal)?;
    tokio::spawn(async move {
        let _consumer = consumer;
        deliver(app, watch, preference, query, token, (base, state), sender).await;
    });
    let stream = ReceiverStream::new(receiver)
        .map(|frame| Ok::<_, Infallible>(Frame::default().data(frame.to_string())));
    Ok(Sse::new(stream)
        .keep_alive(KeepAlive::default())
        .into_response())
}

/// Maintain a bounded public Topics search until the viewer closes its stream.
pub(crate) async fn search(
    State(app): State<App>,
    headers: HeaderMap,
    Query(query): Query<SearchQuery>,
) -> Result<Response> {
    let token = cookie(&headers, &app.cookie_name);
    let watches = app.changes.watches.clone();
    let (reply, window, mut watch, actor, token) = app
        .with_store(move |db| {
            let actor = authenticated(db, token.as_deref())?;
            let mut window = TopicSearch::new(&query.query, query.prefix)?;
            let reply = db.update_topic_search(&mut window)?;
            let watch = watches.register(Change {
                workload: "topics".into(),
                scope: String::new(),
            })?;
            Ok((reply, window, watch, actor, token))
        })
        .await?;
    let (send, receive) = mpsc::channel(1);
    let mut last = reply["hits"].clone();
    let mut frame = reply;
    frame["actor"] = json!(actor);
    send.try_send(frame).map_err(Failure::internal)?;
    tokio::spawn(async move {
        let receiver = watch.receiver.as_mut().expect("registered search receiver");
        let mut window = window;
        loop {
            tokio::select! {
                _ = send.closed() => return,
                changed = receiver.changed() => if changed.is_err() { return },
            }
            let Ok(permit) = send.reserve().await else {
                return;
            };
            receiver.borrow_and_update();
            let session = token.clone();
            let expected = (actor.id.clone(), actor.role);
            let updated = app
                .with_store(move |db| {
                    let active = authenticated(db, session.as_deref())?;
                    if (active.id, active.role) != expected {
                        return Err(Failure::new(403, "Search session changed"));
                    }
                    let reply = db.update_topic_search(&mut window)?;
                    Ok((window, reply))
                })
                .await;
            let Ok((next, reply)) = updated else { return };
            window = next;
            if last != reply["hits"] {
                last = reply["hits"].clone();
                permit.send(reply);
            }
        }
    });
    let stream = ReceiverStream::new(receive)
        .map(|frame| Ok::<_, Infallible>(Frame::default().data(frame.to_string())));
    Ok(Sse::new(stream)
        .keep_alive(KeepAlive::default())
        .into_response())
}

async fn deliver(
    app: App,
    mut watch: Watch,
    mut preference: Option<Watch>,
    query: ViewQuery,
    token: Option<String>,
    (mut base, mut previous): (u64, Value),
    sender: mpsc::Sender<Value>,
) {
    let receiver = watch.receiver.as_mut().expect("registered scoped receiver");
    let mut preference = preference
        .as_mut()
        .and_then(|watch| watch.receiver.as_mut());
    let tracks_preference = preference.is_some();
    loop {
        let mut preference = preference.as_deref_mut();
        tokio::select! {
            _ = sender.closed() => return,
            changed = receiver.changed() => if changed.is_err() { return },
            changed = async {
                if let Some(preference) = preference.as_mut() {
                    preference.changed().await
                } else {
                    std::future::pending().await
                }
            } => if changed.is_err() { return },
        }
        let Ok(permit) = sender.reserve().await else {
            return;
        };
        receiver.borrow_and_update();
        if let Some(preference) = preference {
            preference.borrow_and_update();
        }
        let session = token.clone();
        let target = query.clone();
        let db = app.db.clone();
        let evaluated = tokio::task::spawn_blocking(move || -> Result<_> {
            let reply = db.with(|store| {
                let actor = authenticated(store, session.as_deref())?;
                Ok(store
                    .read_as(&target.workload, &actor, target.instance)?
                    .reply)
            })?;
            let current = revision(&reply)?;
            if current == base && !tracks_preference {
                return Ok((current, previous, Vec::new(), Value::Null));
            }
            let next = view_delta::visible_state(&reply);
            let changes = view_delta::changes(&previous, &next);
            Ok((current, next, changes, reply["actor"].clone()))
        })
        .await;
        let Ok(Ok((current, next, changes, actor))) = evaluated else {
            return;
        };
        previous = next;
        if changes.is_empty() {
            continue;
        }
        let frame = if current == base {
            let mut snapshot = previous.clone();
            snapshot["kind"] = json!("snapshot");
            snapshot["revision"] = json!(current);
            snapshot["actor"] = actor;
            snapshot
        } else {
            json!({"kind":"delta","base":base,"revision":current,"changes":changes})
        };
        // A completed update is eligible on the next shared frame boundary.
        // Idle subscriptions have no timer and further writes coalesce on the watch.
        let now = Instant::now();
        let period = Duration::from_millis(16).as_nanos();
        let remaining = period - (now - app.frame_epoch).as_nanos() % period;
        tokio::time::sleep_until(now + Duration::from_nanos(remaining as u64)).await;
        permit.send(frame);
        base = current;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn room_watch_lifetime_and_notifications_are_scoped_to_the_exact_room() {
        let watches = Arc::new(Watches::default());
        let private = Change {
            workload: "fabrichat".into(),
            scope: "actor/room".into(),
        };
        let public = Change {
            workload: "fabrichat".into(),
            scope: String::new(),
        };
        let owner = watches.register(private.clone()).unwrap();
        let other_tab = watches.register(private.clone()).unwrap();
        let general = watches.register(public).unwrap();

        watches.publish(&private);
        assert!(owner.receiver.as_ref().unwrap().has_changed().unwrap());
        assert!(other_tab.receiver.as_ref().unwrap().has_changed().unwrap());
        assert!(!general.receiver.as_ref().unwrap().has_changed().unwrap());

        drop(owner);
        assert!(watches.0.lock().unwrap().contains_key(&private));
        drop(other_tab);
        assert!(!watches.0.lock().unwrap().contains_key(&private));
        drop(general);
        assert!(watches.0.lock().unwrap().is_empty());
    }
}
