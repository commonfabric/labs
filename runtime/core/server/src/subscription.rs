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
    store::{Change, PublicSearchWindow},
    view_delta,
};

/// A watch coalesces dirty notifications until this subscriber can read again.
#[derive(Default)]
pub(crate) struct Watches(Mutex<BTreeMap<Change, Watched>>);

struct Watched {
    sender: watch::Sender<()>,
    clock_consumers: usize,
}

impl Watches {
    fn register(self: &Arc<Self>, scope: Change) -> Result<Watch> {
        self.register_scoped(scope, false)
    }

    fn register_scoped(self: &Arc<Self>, scope: Change, day_clock: bool) -> Result<Watch> {
        let mut scopes = self.0.lock().map_err(Failure::internal)?;
        let entry = scopes.entry(scope.clone()).or_insert_with(|| Watched {
            sender: watch::channel(()).0,
            clock_consumers: 0,
        });
        entry.clock_consumers += usize::from(day_clock);
        Ok(Watch {
            scope,
            watches: self.clone(),
            receiver: Some(entry.sender.subscribe()),
            day_clock,
        })
    }

    pub(crate) fn has_workload(&self, workload: &str) -> bool {
        self.0
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .iter()
            .any(|(scope, watch)| scope.workload == workload && watch.sender.receiver_count() > 0)
    }

    pub(crate) fn clock_scopes(&self) -> Vec<Change> {
        self.0
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .iter()
            .filter(|(_, entry)| entry.clock_consumers > 0)
            .map(|(scope, _)| scope.clone())
            .collect()
    }

    pub(crate) fn publish(&self, scope: &Change) {
        let scopes = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(entry) = scopes.get(scope) {
            entry.sender.send_replace(());
        }
    }
}

struct Watch {
    scope: Change,
    watches: Arc<Watches>,
    receiver: Option<watch::Receiver<()>>,
    day_clock: bool,
}

impl Drop for Watch {
    fn drop(&mut self) {
        self.receiver.take();
        let mut scopes = self.watches.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(entry) = scopes.get_mut(&self.scope) {
            entry.clock_consumers -= usize::from(self.day_clock);
            if entry.sender.receiver_count() == 0 {
                scopes.remove(&self.scope);
            }
        }
    }
}

#[derive(Clone, serde::Deserialize)]
pub(crate) struct DialogQuery {
    workload: String,
    verb: String,
}

pub(crate) async fn dialog(
    State(app): State<App>,
    headers: HeaderMap,
    Query(query): Query<DialogQuery>,
) -> Result<axum::Json<Value>> {
    let token = cookie(&headers, &app.cookie_name);
    app.with_store(move |db| {
        let (_, view) = db.read_dialog(token.as_deref(), &query.workload, &query.verb)?;
        Ok(axum::Json(view))
    })
    .await
}

pub(crate) async fn dialog_stream(
    State(app): State<App>,
    headers: HeaderMap,
    Query(query): Query<DialogQuery>,
) -> Result<Response> {
    let token = cookie(&headers, &app.cookie_name);
    let watches = app.changes.watches.clone();
    let (mut view, mut watch) = app
        .with_store({
            let token = token.clone();
            let query = query.clone();
            move |db| {
                let (scope, view) =
                    db.read_dialog(token.as_deref(), &query.workload, &query.verb)?;
                let watch = watches.register(scope)?;
                Ok((view, watch))
            }
        })
        .await?;
    let (send, receive) = mpsc::channel(1);
    send.try_send(view.clone()).map_err(Failure::internal)?;
    tokio::spawn(async move {
        let scope = watch.scope.clone();
        let receiver = watch.receiver.as_mut().expect("registered dialog receiver");
        loop {
            let dirty = tokio::select! {
                _ = send.closed() => return,
                changed = receiver.changed() => if changed.is_ok() { true } else { return },
                _ = tokio::time::sleep(Duration::from_secs(2)) => false,
            };
            let Ok(permit) = send.reserve().await else {
                return;
            };
            if dirty {
                receiver.borrow_and_update();
            }
            let token = token.clone();
            let query = query.clone();
            let scope = scope.clone();
            let updated = app
                .with_store(move |db| {
                    let actor = authenticated(db, token.as_deref())?;
                    if actor.id != scope.scope.split('/').next().unwrap_or_default() {
                        return Err(Failure::new(403, "Dialog session changed"));
                    }
                    if !dirty {
                        return Ok(None);
                    }
                    let (current, view) =
                        db.read_dialog(token.as_deref(), &query.workload, &query.verb)?;
                    if current != scope {
                        return Err(Failure::new(404, "Dialog unavailable"));
                    }
                    Ok(Some(view))
                })
                .await;
            match updated {
                Ok(Some(next)) if next != view => {
                    view = next;
                    permit.send(view.clone());
                }
                Ok(_) => {}
                Err(_) => {
                    permit.send(json!({"unavailable":true}));
                    return;
                }
            }
        }
    });
    let stream = ReceiverStream::new(receive)
        .map(|frame| Ok::<_, Infallible>(Frame::default().data(frame.to_string())));
    Ok(Sse::new(stream)
        .keep_alive(KeepAlive::default())
        .into_response())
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
    let (reply, watch, dependency, query_source, consumer) = app
        .db
        .with_view(query.clone(), token.clone(), {
            let query = query.clone();
            move |db, actor, candidate| {
                let consumer = db.retain_shared_view(&query.workload, actor, query.instance);
                let (scope, turn) =
                    db.read_scoped_with_image(&query.workload, actor, query.instance, candidate)?;
                let paging = db
                    .programs
                    .get(&query.workload)
                    .and_then(|program| program.activity_paging_field())
                    .or_else(|| (query.workload == "topics").then_some("topicPaging"));
                let has_paging = scope.scope.is_empty()
                    && paging.is_some_and(|field| turn.reply["view"].get(field).is_some());
                // The writer cannot change state between this read and registration.
                let clock = db.uses_day_clock(&query.workload);
                let watch = watches.register_scoped(scope, clock)?;
                let query_source = db.query_source_change(&query.workload)?;
                let source = if let Some(source) = &query_source {
                    Some(source.clone())
                } else if has_paging {
                    Some(Change {
                        workload: query.workload.clone(),
                        scope: actor.id.clone(),
                    })
                } else {
                    db.personal_directory_change(&query.workload, actor, query.instance)?
                };
                let dependency = source.map(|source| watches.register(source)).transpose()?;
                Ok((turn.reply, watch, dependency, query_source, consumer))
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
        deliver(
            app,
            watch,
            (dependency, query_source),
            query,
            token,
            (base, state),
            sender,
        )
        .await;
    });
    let stream = ReceiverStream::new(receiver)
        .map(|frame| Ok::<_, Infallible>(Frame::default().data(frame.to_string())));
    Ok(Sse::new(stream)
        .keep_alive(KeepAlive::default())
        .into_response())
}

/// Maintain a bounded public search until the viewer closes its stream.
pub(crate) async fn search(
    State(app): State<App>,
    headers: HeaderMap,
    Query(query): Query<SearchQuery>,
) -> Result<Response> {
    let workload = query.workload.unwrap_or_else(|| "topics".into());
    let requested = workload.clone();
    let token = cookie(&headers, &app.cookie_name);
    let watches = app.changes.watches.clone();
    let (reply, window, mut watch, actor, token) = app
        .with_store(move |db| {
            let actor = authenticated(db, token.as_deref())?;
            let mut window = PublicSearchWindow::new(&query.query, query.prefix)?;
            let reply = db.update_public_search(&requested, &mut window)?;
            let watch = watches.register(Change {
                workload: requested,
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
            let requested = workload.clone();
            let updated = app
                .with_store(move |db| {
                    let active = authenticated(db, session.as_deref())?;
                    if (active.id, active.role) != expected {
                        return Err(Failure::new(403, "Search session changed"));
                    }
                    let reply = db.update_public_search(&requested, &mut window)?;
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

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct TopicWatchQuery {
    key: String,
    seen: Option<String>,
}

/// Maintain only the authorized detail of the selected topic. A matching
/// stamp lets the client attach without replaying what its GET already sent.
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ItemWatchQuery {
    workload: String,
    key: String,
    seen: Option<String>,
    child_page: Option<u32>,
}

pub(crate) async fn item(
    State(app): State<App>,
    headers: HeaderMap,
    Query(query): Query<ItemWatchQuery>,
) -> Result<Response> {
    let token = cookie(&headers, &app.cookie_name);
    watch_item(
        app,
        token,
        query.workload,
        query.key,
        query.seen,
        query.child_page,
        false,
    )
    .await
}

pub(crate) async fn topic(
    State(app): State<App>,
    headers: HeaderMap,
    Query(query): Query<TopicWatchQuery>,
) -> Result<Response> {
    let token = cookie(&headers, &app.cookie_name);
    watch_item(
        app,
        token,
        "topics".into(),
        query.key,
        query.seen,
        None,
        true,
    )
    .await
}

async fn watch_item(
    app: App,
    token: Option<String>,
    workload: String,
    key: String,
    seen: Option<String>,
    child_page: Option<u32>,
    legacy: bool,
) -> Result<Response> {
    let watches = app.changes.watches.clone();
    let watched = workload.clone();
    let (first, mut watch, actor) = app
        .with_store({
            let key = key.clone();
            let token = token.clone();
            move |db| {
                let actor = authenticated(db, token.as_deref())?;
                let detail = if legacy {
                    db.topic_detail(&key, &actor)?
                } else {
                    db.item_detail_page(&watched, &key, &actor, child_page)?
                };
                let watch = watches.register(Change {
                    workload: watched,
                    scope: String::new(),
                })?;
                Ok((detail, watch, actor))
            }
        })
        .await?;
    let (send, receive) = mpsc::channel(1);
    let mut stamp = first["stamp"].clone();
    let initial = if seen.as_deref() == stamp.as_str() {
        let mut reply = json!({"ready":true,"stamp":stamp});
        if !legacy {
            reply["actor"] = json!(actor);
        }
        reply
    } else {
        first
    };
    send.try_send(initial).map_err(Failure::internal)?;
    tokio::spawn(async move {
        let receiver = watch.receiver.as_mut().expect("registered topic receiver");
        loop {
            let reading_detail = tokio::select! {
                _ = send.closed() => return,
                changed = receiver.changed() => if changed.is_ok() { true } else { return },
                // Revocation can remove a session without a Topics write. On
                // an idle stream check only the session before retaining detail.
                _ = tokio::time::sleep(Duration::from_secs(2)) => false,
            };
            let Ok(permit) = send.reserve().await else {
                return;
            };
            if reading_detail {
                receiver.borrow_and_update();
            }
            let session = token.clone();
            let selected = key.clone();
            let selected_workload = workload.clone();
            let expected = (actor.id.clone(), actor.role);
            let updated = app
                .with_store(move |db| {
                    let session = authenticated(db, session.as_deref())?;
                    if (session.id.clone(), session.role) != expected {
                        return Err(Failure::new(403, "Topic session changed"));
                    }
                    reading_detail
                        .then(|| {
                            if legacy {
                                db.topic_detail(&selected, &session)
                            } else {
                                db.item_detail_page(
                                    &selected_workload,
                                    &selected,
                                    &session,
                                    child_page,
                                )
                            }
                        })
                        .transpose()
                })
                .await;
            match updated {
                Ok(Some(reply)) if reply["stamp"] != stamp => {
                    stamp = reply["stamp"].clone();
                    permit.send(reply);
                }
                Ok(_) => {}
                Err(_) => {
                    permit.send(json!({"unavailable":true}));
                    return;
                }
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
    (mut dependency, query_source): (Option<Watch>, Option<Change>),
    query: ViewQuery,
    token: Option<String>,
    (mut base, mut previous): (u64, Value),
    sender: mpsc::Sender<Value>,
) {
    let receiver = watch.receiver.as_mut().expect("registered scoped receiver");
    let mut dependency = dependency
        .as_mut()
        .and_then(|watch| watch.receiver.as_mut());
    let tracks_dependency = dependency.is_some();
    loop {
        let mut dependency = dependency.as_deref_mut();
        tokio::select! {
            _ = sender.closed() => return,
            changed = receiver.changed() => if changed.is_err() { return },
            changed = async {
                if let Some(dependency) = dependency.as_mut() {
                    dependency.changed().await
                } else {
                    std::future::pending().await
                }
            } => if changed.is_err() { return },
        }
        let Ok(permit) = sender.reserve().await else {
            return;
        };
        receiver.borrow_and_update();
        if let Some(dependency) = dependency {
            dependency.borrow_and_update();
        }
        let session = token.clone();
        let target = query.clone();
        let db = app.db.clone();
        let expected_source = query_source.clone();
        let evaluated = tokio::task::spawn_blocking(move || -> Result<_> {
            let reply = db.with(|store| {
                let actor = authenticated(store, session.as_deref())?;
                if expected_source.is_some()
                    && store.query_source_change(&target.workload)? != expected_source
                {
                    return Err(Failure::new(409, "The view's query binding changed"));
                }
                Ok(store
                    .read_as(&target.workload, &actor, target.instance)?
                    .reply)
            })?;
            let current = revision(&reply)?;
            if current == base && !tracks_dependency {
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

/// Watch one authorized indexed root independently of its board window.
pub(crate) async fn related_collection(
    State(app): State<App>,
    headers: HeaderMap,
    Query(query): Query<crate::CollectionThreadQuery>,
) -> Result<Response> {
    if !query.bound {
        return Err(Failure::new(404, "Unavailable related subscription"));
    }
    query.check_root()?;
    let token = cookie(&headers, &app.cookie_name);
    let watches = app.changes.watches.clone();
    let (first, mut watch, actor, scope) = app
        .with_store({
            let query = query.clone();
            let token = token.clone();
            move |db| {
                let actor = authenticated(db, token.as_deref())?;
                let (scope, selected) = db.read_collection_thread_scoped(
                    &query.workload,
                    &query.relation,
                    &query.root,
                    &actor,
                    query.instance,
                    true,
                )?;
                let watch = watches.register(scope.clone())?;
                Ok((selected, watch, actor, scope))
            }
        })
        .await?;
    let (send, receive) = mpsc::channel(1);
    let digest = first["binding"]["digest"]
        .as_str()
        .ok_or_else(|| Failure::new(500, "Missing related binding"))?
        .to_owned();
    let mut last = crate::store::hash(first["view"].to_string().as_bytes());
    send.try_send(first).map_err(Failure::internal)?;
    tokio::spawn(async move {
        let receiver = watch
            .receiver
            .as_mut()
            .expect("registered related receiver");
        loop {
            let dirty = tokio::select! {
                _ = send.closed() => return,
                changed = receiver.changed() => if changed.is_ok() { true } else { return },
                _ = tokio::time::sleep(Duration::from_secs(2)) => false,
            };
            let Ok(permit) = send.reserve().await else {
                return;
            };
            if dirty {
                receiver.borrow_and_update();
            }
            let token = token.clone();
            let requested = query.clone();
            let scope = scope.clone();
            let expected = (actor.id.clone(), actor.role);
            let plan = digest.clone();
            let result = app
                .with_store(move |db| {
                    let session = authenticated(db, token.as_deref())?;
                    if (session.id.clone(), session.role) != expected {
                        return Err(Failure::new(403, "Related session changed"));
                    }
                    db.authorize_related_scope(
                        &requested.workload,
                        &requested.relation,
                        &plan,
                        &session,
                        requested.instance,
                        &scope,
                    )?;
                    if !dirty {
                        return Ok(None);
                    }
                    let (_, response) = db.read_collection_thread_scoped(
                        &requested.workload,
                        &requested.relation,
                        &requested.root,
                        &session,
                        requested.instance,
                        true,
                    )?;
                    Ok(Some(response))
                })
                .await;
            match result {
                Ok(Some(response)) => {
                    let stamp = crate::store::hash(response["view"].to_string().as_bytes());
                    if last != stamp {
                        last = stamp;
                        permit.send(response);
                    }
                }
                Ok(None) => {}
                Err(_) => {
                    permit.send(json!({"unavailable":true}));
                    return;
                }
            }
        }
    });
    let stream = ReceiverStream::new(receive)
        .map(|frame| Ok::<_, Infallible>(Frame::default().data(frame.to_string())));
    Ok(Sse::new(stream)
        .keep_alive(KeepAlive::default())
        .into_response())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clock_wakes_apply_only_while_the_clock_dependent_scope_is_watched() {
        let watches = Arc::new(Watches::default());
        let scope = Change {
            workload: "clock".into(),
            scope: "private".into(),
        };
        let ordinary = watches.register(scope.clone()).unwrap();
        let first = watches.register_scoped(scope.clone(), true).unwrap();
        let second = watches.register_scoped(scope.clone(), true).unwrap();
        assert!(watches.clock_scopes() == [scope.clone()]);
        drop(first);
        assert!(watches.clock_scopes() == [scope.clone()]);
        drop(second);
        assert!(watches.clock_scopes().is_empty());
        assert!(watches.0.lock().unwrap().contains_key(&scope));
        drop(ordinary);
        assert!(watches.0.lock().unwrap().is_empty());
    }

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
