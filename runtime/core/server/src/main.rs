//! Loopback HTTP host for the compiled row workload plans.

#![forbid(unsafe_code)]

mod binding;
mod chat_files;
mod database_verification;
mod directory;
mod effects;
mod inspector;
mod operator;
mod peers;
mod release;
mod rules;
mod sequencer;
mod session_role;
mod source;
mod static_asset;
mod store;
mod subscription;
mod template;
mod view_delta;

use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, OriginalUri, Path, Query, Request, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    middleware::{self, Next},
    response::{
        IntoResponse, Response, Sse,
        sse::{Event as Frame, KeepAlive},
    },
    routing::{get, post},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    convert::Infallible,
    env,
    path::PathBuf,
    sync::{Arc, Mutex},
};
use store::{Change, Program, Store};
use tokio::sync::broadcast;
use tokio_stream::{StreamExt, wrappers::BroadcastStream};
use uuid::Uuid;

#[cfg(test)]
const FABRICHAT_COLLECTIONS: &str =
    include_str!(concat!(env!("OUT_DIR"), "/fabrichat.collections.json"));
#[cfg(test)]
const FABRICHAT_PLAN: &str = include_str!(concat!(env!("OUT_DIR"), "/fabrichat.json"));
#[cfg(test)]
const HOME_PLAN: &str = include_str!(concat!(env!("OUT_DIR"), "/home.json"));
#[cfg(test)]
const LUNCH_POLL_PLAN: &str = include_str!(concat!(env!("OUT_DIR"), "/lunch_poll.json"));
#[cfg(test)]
const TOPICS_PLAN: &str = include_str!(concat!(env!("OUT_DIR"), "/topics.json"));

type Result<T> = std::result::Result<T, Failure>;

#[derive(Clone, Debug)]
struct Failure {
    status: StatusCode,
    message: &'static str,
    store_contention: bool,
}

impl Failure {
    fn new(status: u16, message: &'static str) -> Self {
        Self {
            status: StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
            message,
            store_contention: false,
        }
    }
    fn internal(error: impl std::fmt::Display) -> Self {
        eprintln!("Row server: {error}");
        Self::new(500, "The server could not complete this request")
    }
}

impl From<rusqlite::Error> for Failure {
    fn from(e: rusqlite::Error) -> Self {
        let store_contention = matches!(
            e.sqlite_error_code(),
            Some(rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked)
        );
        Self {
            store_contention,
            ..Self::internal(e)
        }
    }
}
impl From<serde_json::Error> for Failure {
    fn from(e: serde_json::Error) -> Self {
        Self::internal(e)
    }
}
impl IntoResponse for Failure {
    fn into_response(self) -> Response {
        (
            self.status,
            Json(json!({"ok":false,"error":{"code":self.status.as_u16(),"message":self.message}})),
        )
            .into_response()
    }
}

/// Filter at publication so another actor's private changes cannot evict a
/// subscriber's unread notifications. A lagged subscriber rereads its view.
#[derive(Default)]
struct Subscribers {
    legacy: Mutex<BTreeMap<String, broadcast::Sender<String>>>,
    watches: Arc<subscription::Watches>,
}

impl Subscribers {
    fn subscribe(&self, actor: String) -> Result<broadcast::Receiver<String>> {
        let mut actors = self.legacy.lock().map_err(Failure::internal)?;
        actors.retain(|_, pipe| pipe.receiver_count() > 0);
        Ok(actors
            .entry(actor)
            .or_insert_with(|| broadcast::channel(64).0)
            .subscribe())
    }

    fn publish(&self, change: Change) {
        self.watches.publish(&change);
        let mut actors = self.legacy.lock().unwrap_or_else(|e| e.into_inner());
        let owner = change.scope.split('/').next().unwrap_or("");
        actors.retain(|actor, pipe| {
            if pipe.receiver_count() == 0 {
                return false;
            }
            if owner.is_empty() || actor == owner {
                let _ = pipe.send(change.workload.clone());
            }
            true
        });
    }
}

#[derive(Clone)]
struct App {
    peers: Option<Arc<peers::Peers>>,
    space_name: String,
    bindings: Arc<BTreeMap<String, Arc<binding::Binding>>>,
    db: Arc<directory::Space>,
    changes: Arc<Subscribers>,
    sequencer: sequencer::Sequencer,
    assets: Arc<release::Assets>,
    implementation: PathBuf,
    host: String,
    cookie_name: String,
    cookie_path: String,
    frame_epoch: tokio::time::Instant,
    effects: Option<Arc<effects::Fixture>>,
}

impl App {
    async fn with_store<T: Send + 'static>(
        &self,
        run: impl FnOnce(&mut Store) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let db = self.db.clone();
        tokio::task::spawn_blocking(move || db.with(run))
            .await
            .map_err(Failure::internal)?
    }
}

#[cfg(test)]
fn with_store_lock<T>(db: &Mutex<Store>, run: impl FnOnce(&mut Store) -> Result<T>) -> Result<T> {
    let mut store = db.lock().unwrap_or_else(|poison| poison.into_inner());
    with_open_store(&mut store, run)
}

fn with_open_store<T>(store: &mut Store, run: impl FnOnce(&mut Store) -> Result<T>) -> Result<T> {
    if store.needs_reopen {
        store.reopen()?;
    }
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(store))) {
        Ok(result) => result,
        Err(_) => {
            // Transaction guards have rolled back. Rebuild the connection before its next use.
            store.needs_reopen = true;
            Err(Failure::new(
                500,
                "The row engine could not finish this operation",
            ))
        }
    }
}

fn cookie(headers: &HeaderMap, name: &str) -> Option<String> {
    headers
        .get(header::COOKIE)?
        .to_str()
        .ok()?
        .split(';')
        .filter_map(|c| c.trim().split_once('='))
        .find(|(key, _)| *key == name)
        .map(|(_, value)| value.to_owned())
}

fn authenticated(db: &Store, token: Option<&str>) -> Result<session_role::Session> {
    db.principal(token)?
        .ok_or_else(|| Failure::new(401, "Open a local session first"))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SessionQuery {
    #[serde(default)]
    role: session_role::Role,
}

fn identify(
    db: &Store,
    token: Option<&str>,
    role: session_role::Role,
) -> Result<(session_role::Session, Option<String>)> {
    if let Some(actor) = db.principal(token)? {
        return Ok((actor, None));
    }
    let (actor, cookie) = db.register_session(role)?;
    Ok((actor, Some(cookie)))
}

fn session_response(app: &App, body: Value, cookie: Option<String>) -> Result<Response> {
    let mut response = Json(body).into_response();
    if let Some(cookie) = cookie {
        let value = HeaderValue::from_str(&format!(
            "{}={cookie}; Path={}; HttpOnly; SameSite=Strict; Max-Age=31536000",
            app.cookie_name, app.cookie_path
        ))
        .map_err(Failure::internal)?;
        response.headers_mut().insert(header::SET_COOKIE, value);
    }
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Ok(response)
}

async fn session(
    State(app): State<App>,
    headers: HeaderMap,
    Query(query): Query<SessionQuery>,
) -> Result<Response> {
    let token = cookie(&headers, &app.cookie_name);
    let (actor, cookie) = app
        .with_store(move |db| identify(db, token.as_deref(), query.role))
        .await?;
    session_response(&app, json!({"actor":actor}), cookie)
}

#[derive(Deserialize)]
struct ChatRoomQuery {
    workload: Option<String>,
}

async fn shared_chat_rooms(
    State(app): State<App>,
    headers: HeaderMap,
    Query(query): Query<ChatRoomQuery>,
) -> Result<Response> {
    let token = cookie(&headers, &app.cookie_name);
    let rooms = app
        .with_store(move |db| {
            let actor = authenticated(db, token.as_deref())?;
            db.chat_rooms(&actor, query.workload.as_deref())
        })
        .await?;
    session_response(&app, rooms, None)
}

async fn change_shared_chat_room(
    State(app): State<App>,
    headers: HeaderMap,
    Query(query): Query<ChatRoomQuery>,
    Json(command): Json<store::room_access::Command>,
) -> Result<Response> {
    let token = cookie(&headers, &app.cookie_name);
    let (rooms, changes) = app
        .with_store(move |db| {
            let actor = authenticated(db, token.as_deref())?;
            let change = db.change_chat_room(&actor, command, query.workload.as_deref())?;
            Ok((db.chat_rooms(&actor, query.workload.as_deref()), change))
        })
        .await?;
    for change in changes {
        app.changes.publish(change);
    }
    session_response(&app, rooms?, None)
}

/// Preserves links to rooms from before the host minted allocation identities.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Deserialize)]
#[serde(try_from = "String")]
enum InstanceId {
    Shared(Uuid),
    Legacy(Uuid),
    Row(commonfabric_core_ir::identity::Id),
}

impl TryFrom<String> for InstanceId {
    type Error = &'static str;

    fn try_from(value: String) -> std::result::Result<Self, Self::Error> {
        if let Some(room) = value.strip_prefix("shared:") {
            return room
                .parse()
                .map(Self::Shared)
                .map_err(|_| "Invalid room identity");
        }
        if let Ok(id) = value.parse() {
            return Ok(Self::Row(id));
        }
        value
            .parse()
            .map(Self::Legacy)
            .map_err(|_| "Invalid room identity")
    }
}

impl std::fmt::Display for InstanceId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Shared(id) => write!(f, "shared:{id}"),
            Self::Legacy(id) => id.fmt(f),
            Self::Row(id) => id.fmt(f),
        }
    }
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct ViewQuery {
    workload: String,
    instance: Option<InstanceId>,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Event {
    id: Uuid,
    workload: String,
    action: String,
    args: Value,
    instance: Option<InstanceId>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SearchQuery {
    workload: Option<String>,
    query: String,
    #[serde(default)]
    prefix: bool,
}

async fn search_public(
    State(app): State<App>,
    headers: HeaderMap,
    Query(query): Query<SearchQuery>,
) -> Result<Json<Value>> {
    let token = cookie(&headers, &app.cookie_name);
    app.with_store(move |db| {
        authenticated(db, token.as_deref())?;
        let workload = query.workload.as_deref().unwrap_or("topics");
        Ok(Json(db.search_public(
            workload,
            &query.query,
            query.prefix,
        )?))
    })
    .await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ActivityPage {
    workload: String,
    shown: i64,
}

async fn set_activity_page(
    State(app): State<App>,
    headers: HeaderMap,
    Json(input): Json<ActivityPage>,
) -> Result<Response> {
    let token = cookie(&headers, &app.cookie_name);
    let workload = input.workload;
    let requested = workload.clone();
    let actor = app
        .with_store(move |db| {
            let actor = authenticated(db, token.as_deref())?;
            Ok(db
                .set_activity_page(&requested, &actor, input.shown)?
                .then_some(actor.id))
        })
        .await?;
    if let Some(scope) = actor {
        app.changes.publish(Change { workload, scope });
    }
    session_response(&app, json!({"ok":true}), None)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TopicCardLimit {
    shown: i64,
}

async fn set_topic_card_limit(
    State(app): State<App>,
    headers: HeaderMap,
    Json(input): Json<TopicCardLimit>,
) -> Result<Response> {
    let token = cookie(&headers, &app.cookie_name);
    let actor = app
        .with_store(move |db| {
            let actor = authenticated(db, token.as_deref())?;
            Ok(db
                .set_topic_card_limit(&actor, input.shown)?
                .then_some(actor.id))
        })
        .await?;
    if let Some(scope) = actor {
        app.changes.publish(Change {
            workload: "topics".into(),
            scope,
        });
    }
    session_response(&app, json!({"ok":true}), None)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FirstQuery {
    workload: String,
    topic: Option<String>,
    item: Option<String>,
    instance: Option<InstanceId>,
    #[serde(default)]
    existing: bool,
    #[serde(default)]
    role: session_role::Role,
}

async fn first(
    State(app): State<App>,
    headers: HeaderMap,
    Query(query): Query<FirstQuery>,
) -> Result<Response> {
    if query.topic.is_some()
        && (query.workload != "topics" || query.instance.is_some() || query.item.is_some())
    {
        return Err(Failure::new(
            400,
            "A topic address requires the Topics board",
        ));
    }
    if query.item.is_some() && query.instance.is_some() {
        return Err(Failure::new(
            400,
            "An item address requires an unscoped public collection",
        ));
    }
    let token = cookie(&headers, &app.cookie_name);
    if query.existing && token.is_none() {
        return Err(Failure::new(401, "Open a local session first"));
    }
    let (body, cookie) = app
        .with_store(move |db| {
            if !db.programs.contains_key(&query.workload) {
                return Err(Failure::new(404, "Unknown workload"));
            }
            let (actor, cookie) = if query.instance.is_some() {
                let actor = db
                    .principal(token.as_deref())?
                    .ok_or_else(|| Failure::new(404, "Unknown instance"))?;
                (actor, None)
            } else if query.existing {
                (authenticated(db, token.as_deref())?, None)
            } else {
                identify(db, token.as_deref(), query.role)?
            };
            let mut reply = first_reply(db, &query.workload, &actor, query.instance, query.item)?;
            // Older clients request the Topics-specific response envelope.
            if let Some(key) = query.topic {
                reply["topicDetail"] = match db.topic_detail(&key, &actor) {
                    Ok(detail) => detail,
                    Err(error) if error.status == StatusCode::NOT_FOUND => {
                        json!({"key":key, "error":error.message})
                    }
                    Err(error) => return Err(error),
                };
            }
            Ok((reply, cookie))
        })
        .await?;
    session_response(&app, body, cookie)
}

fn first_reply(
    db: &mut Store,
    workload: &str,
    actor: &session_role::Session,
    instance: Option<InstanceId>,
    item: Option<String>,
) -> Result<Value> {
    let general = instance.is_none();
    let mut reply = db.read_as(workload, actor, instance)?.reply;
    if let Some(key) = item {
        let page = db.item_child_paging(workload).then_some(0);
        reply["itemDetail"] = match db.item_detail_page(workload, &key, actor, page) {
            Ok(detail) => detail,
            Err(error) if error.status == StatusCode::NOT_FOUND => {
                json!({"key":key,"actor":actor,"missing":true})
            }
            Err(error) => return Err(error),
        };
        reply["itemDetail"]["workload"] = json!(workload);
        reply["itemDetail"]["digest"] = json!(db.programs[workload].digest);
    }
    let program = &db.programs[workload];
    reply["descriptor"] = source::describe(workload, program)?;
    if let Some(stage) = &program.session_plan {
        reply["sessionDefaults"] =
            stage.default_view(actor, &program.session_inputs, &reply["view"])?;
    }
    if db.supports_room_directory(workload)? {
        reply["roomDirectory"] = json!(true);
    }
    if general && actor.role == session_role::Role::Writer && program.current_stale_view {
        reply["retainStale"] = json!(true);
    }
    Ok(reply)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TopicQuery {
    key: String,
}

async fn topic_detail(
    State(app): State<App>,
    headers: HeaderMap,
    Query(query): Query<TopicQuery>,
) -> Result<Json<Value>> {
    let token = cookie(&headers, &app.cookie_name);
    app.with_store(move |db| {
        let actor = authenticated(db, token.as_deref())?;
        Ok(Json(db.topic_detail(&query.key, &actor)?))
    })
    .await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ItemQuery {
    workload: String,
    key: String,
    child_page: Option<u32>,
}

async fn item_detail(
    State(app): State<App>,
    headers: HeaderMap,
    Query(query): Query<ItemQuery>,
) -> Result<Json<Value>> {
    let token = cookie(&headers, &app.cookie_name);
    app.with_store(move |db| {
        let actor = authenticated(db, token.as_deref())?;
        Ok(Json(db.item_detail_page(
            &query.workload,
            &query.key,
            &actor,
            query.child_page,
        )?))
    })
    .await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PublicRecordQuery {
    workload: String,
    key: String,
}

async fn public_record(
    State(app): State<App>,
    headers: HeaderMap,
    Query(query): Query<PublicRecordQuery>,
) -> Result<Json<Value>> {
    let token = cookie(&headers, &app.cookie_name);
    if query.key.is_empty() || query.key.len() > 4096 {
        return Err(Failure::new(400, "Invalid public record key"));
    }
    app.with_store(move |db| {
        authenticated(db, token.as_deref())?;
        Ok(Json(db.public_record(&query.workload, &query.key)?))
    })
    .await
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CollectionThreadQuery {
    pub(crate) workload: String,
    pub(crate) relation: String,
    pub(crate) root: String,
    pub(crate) instance: Option<InstanceId>,
    #[serde(default)]
    pub(crate) bound: bool,
}

impl CollectionThreadQuery {
    pub(crate) fn check_root(&self) -> Result<()> {
        if self.root.is_empty() || self.root.len() > 4096 || self.root.chars().any(char::is_control)
        {
            return Err(Failure::new(400, "Invalid collection root"));
        }
        Ok(())
    }
}

async fn collection_thread(
    State(app): State<App>,
    headers: HeaderMap,
    Query(query): Query<CollectionThreadQuery>,
) -> Result<Json<Value>> {
    let token = cookie(&headers, &app.cookie_name);
    query.check_root()?;
    app.with_store(move |db| {
        let actor = authenticated(db, token.as_deref())?;
        let (_, response) = db.read_collection_thread_scoped(
            &query.workload,
            &query.relation,
            &query.root,
            &actor,
            query.instance,
            query.bound,
        )?;
        Ok(Json(response))
    })
    .await
}

async fn view(
    State(app): State<App>,
    headers: HeaderMap,
    Query(q): Query<ViewQuery>,
) -> Result<Json<Value>> {
    let token = cookie(&headers, &app.cookie_name);
    app.db
        .with_view(q.clone(), token, move |db, actor, candidate| {
            let (_, turn) = db.read_scoped_with_image(&q.workload, actor, q.instance, candidate)?;
            Ok(Json(turn.reply))
        })
        .await
}

async fn commit(
    State(app): State<App>,
    headers: HeaderMap,
    Json(event): Json<Event>,
) -> Result<Response> {
    if !event.args.is_object() {
        return Err(Failure::new(400, "Event arguments must be an object"));
    }
    let token = cookie(&headers, &app.cookie_name);
    let turn = app.sequencer.submit(token, event).await?;
    let status = StatusCode::from_u16(turn.status).map_err(Failure::internal)?;
    Ok((status, Json(turn.reply)).into_response())
}

async fn undo(
    State(app): State<App>,
    headers: HeaderMap,
    Path(workload): Path<String>,
    Json(request): Json<store::boolean_undo::Request>,
) -> Result<Response> {
    let token = cookie(&headers, &app.cookie_name);
    let turn = app.sequencer.undo(token, workload, request).await?;
    let status = StatusCode::from_u16(turn.status).map_err(Failure::internal)?;
    Ok((status, Json(turn.reply)).into_response())
}

async fn changes(State(app): State<App>, headers: HeaderMap) -> Result<Response> {
    let token = cookie(&headers, &app.cookie_name);
    let actor = app
        .with_store(move |db| authenticated(db, token.as_deref()))
        .await?;
    let updates = BroadcastStream::new(app.changes.subscribe(actor.id)?).map(|item| {
        Ok::<_, Infallible>(Frame::default().data(item.unwrap_or_else(|_| "*".to_owned())))
    });
    // A new connection can race an earlier view read. Ask it to reread once.
    let first = tokio_stream::once(Ok::<_, Infallible>(Frame::default().data("*")));
    Ok(Sse::new(first.chain(updates))
        .keep_alive(KeepAlive::default())
        .into_response())
}

#[derive(serde::Deserialize)]
struct PlanQuery {
    digest: Option<String>,
    stage: Option<PlanStage>,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "lowercase")]
enum PlanStage {
    Host,
    Session,
}

async fn plan(
    State(app): State<App>,
    Path(file): Path<String>,
    Query(query): Query<PlanQuery>,
) -> Result<Json<Value>> {
    app.with_store(move |db| {
        let entry = file
            .strip_suffix(".json")
            .and_then(|name| db.programs.get(name))
            .filter(|entry| {
                query
                    .digest
                    .as_ref()
                    .is_none_or(|digest| digest == &entry.digest)
            })
            .ok_or_else(|| Failure::new(404, "Unknown plan"))?;
        let plan = match query.stage.unwrap_or(PlanStage::Host) {
            PlanStage::Host => &entry.plan,
            PlanStage::Session => {
                &entry
                    .session_plan
                    .as_ref()
                    .ok_or_else(|| Failure::new(404, "Unknown session plan"))?
                    .source
            }
        };
        Ok(Json(plan.clone()))
    })
    .await
}

// The implementation record changes independently of the running executable.
async fn implementation_status(State(app): State<App>) -> Result<Response> {
    let body = tokio::fs::read(&app.implementation)
        .await
        .map_err(Failure::internal)?;
    Ok(([(header::CONTENT_TYPE, "text/html; charset=utf-8")], body).into_response())
}

async fn asset(State(app): State<App>, request: Request) -> Result<Response> {
    let key = request.uri().path();
    if let Some(file) = app.assets.get(key) {
        return Ok(file.response(request.headers()));
    }
    if !app.space_name.is_empty()
        && key
            .strip_prefix('/')
            .and_then(|path| app.db.first_document_target(path))
            .is_some()
    {
        return address_shell(State(app), request).await;
    }
    Err(Failure::new(404, "Unknown asset"))
}

async fn address_shell(State(app): State<App>, request: Request) -> Result<Response> {
    use std::fmt::Write;
    let page = &app.assets["/"];
    let mime = page.mime;
    let shell = std::str::from_utf8(&page.body).map_err(Failure::internal)?;
    let space = if app.space_name.is_empty() {
        "default"
    } else {
        &app.space_name
    };
    let mut head = format!(
        "<head><base href=\"{}\" data-row-space=\"{space}\"><link rel=\"modulepreload\" href=\"./src/address.js\">",
        app.cookie_path,
    );
    let path = request
        .extensions()
        .get::<OriginalUri>()
        .map_or(request.uri(), |original| &original.0)
        .path();
    let suffix = if app.space_name.is_empty() {
        path.strip_prefix("/default/")
    } else {
        path.strip_prefix(&app.cookie_path)
    };
    let first_request = if request.method() == axum::http::Method::GET
        && request.uri().query().is_none()
        && let Some(target) = suffix.and_then(|path| app.db.first_document_target(path))
        && let Some(token) = cookie(request.headers(), &app.cookie_name)
    {
        Some((target, token))
    } else {
        // Hint only simple canonical startup slugs. Hyphenated and encoded
        // addresses use the browser's normal parser and fetch.
        if request.uri().query().is_none()
            && let Some(id) = path.strip_prefix(&format!("/{space}/"))
            && id
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
            && app.db.has_startup_program(id)
        {
            write!(
                &mut head,
                r#"<link rel="preload" as="fetch" crossorigin data-row-first href="./api/first?workload={id}&amp;existing=true">"#,
            )
            .expect("write HTML hint");
        }
        None
    };
    // The host supplies the only base URL, rooted at its existing cookie scope.
    let policy =
        HeaderValue::from_str(&CONTENT_POLICY.replace("base-uri 'none'", "base-uri 'self'"))
            .map_err(Failure::internal)?;
    if let Some(((workload, item), token)) = first_request
        && let Ok(Some(data)) = app
            .with_store(move |db| {
                let Some(actor) = db.principal(Some(&token))? else {
                    return Ok(None);
                };
                if item.is_some()
                    && !matches!(
                        db.programs.get(&workload).and_then(|p| p.item_key),
                        Some(store::ItemKey::Number)
                    )
                {
                    return Ok(None);
                }
                let frame = first_reply(db, &workload, &actor, None, item)?;
                Ok(Some(json!({ "workload": workload, "frame": frame })))
            })
            .await
    {
        // A raw-text script closes on markup regardless of the script MIME.
        let json = data.to_string().replace('<', "\\u003c");
        write!(
            &mut head,
            r#"<link rel="modulepreload" href="./src/render/installed.js"><script type="application/json" id="row-first-document">{json}</script>"#,
        )
        .expect("write first screen");
    }
    Ok((
        [
            (header::CONTENT_TYPE, HeaderValue::from_static(mime)),
            (header::CONTENT_SECURITY_POLICY, policy),
            (header::VARY, HeaderValue::from_static("Cookie")),
        ],
        shell.replacen("<head>", &head, 1),
    )
        .into_response())
}

// Match the canonical ASCII workload IDs from base/addresses/src/row-slug.ts.
fn first_document_workload(slug: &str) -> Option<String> {
    let plain = |id: &str| {
        !id.starts_with("row-id-")
            && id.split('-').all(|part| {
                !part.is_empty()
                    && part
                        .bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
            })
    };
    if let Some(hex) = slug.strip_prefix("row-id-") {
        if hex.is_empty()
            || hex.len() > 128
            || !hex.len().is_multiple_of(2)
            || !hex
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return None;
        }
        let bytes = (0..hex.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).ok())
            .collect::<Option<Vec<_>>>()?;
        let id = String::from_utf8(bytes).ok()?;
        return (!plain(&id)
            && id.bytes().all(|b| {
                b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-')
            }))
        .then_some(id);
    }
    (slug.len() <= 64 && plain(slug)).then(|| slug.to_owned())
}

fn address_routes(space: &str, app: App) -> Router {
    Router::new()
        .route(&format!("/{space}"), get(address_shell))
        .route(&format!("/{space}/"), get(address_shell))
        .route(&format!("/{space}/{{*address}}"), get(address_shell))
        .layer(middleware::from_fn_with_state(app.clone(), same_origin))
        .with_state(app)
}

const CONTENT_POLICY: &str = concat!(
    "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; ",
    "style-src 'self' 'unsafe-inline'; connect-src 'self'; worker-src 'self'; ",
    "img-src 'self' data:; frame-ancestors 'none'; base-uri 'none'"
);

async fn same_origin(State(app): State<App>, req: Request, next: Next) -> Result<Response> {
    let headers = req.headers();
    let expected = format!("http://{}", app.host);
    if headers.get(header::HOST).and_then(|v| v.to_str().ok()) != Some(app.host.as_str())
        || headers
            .get(header::ORIGIN)
            .is_some_and(|v| v.as_bytes() != expected.as_bytes())
        || headers
            .get("sec-fetch-site")
            .is_some_and(|v| v == "cross-site")
            && req.uri().path().starts_with("/api/")
    {
        return Err(Failure::new(
            403,
            "Open this server from its loopback origin",
        ));
    }
    let mut response = next.run(req).await;
    let h = response.headers_mut();
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    h.insert(
        "x-content-type-options",
        HeaderValue::from_static("nosniff"),
    );
    h.entry(header::CONTENT_SECURITY_POLICY)
        .or_insert(HeaderValue::from_static(CONTENT_POLICY));
    Ok(response)
}

fn load_workloads(
    inputs: &release::Inputs,
) -> std::result::Result<BTreeMap<String, Program>, Box<dyn std::error::Error>> {
    #[derive(Deserialize)]
    struct Demo {
        id: String,
        #[serde(default)]
        description: String,
        private: bool,
        predict: bool,
        file: String,
        #[serde(rename = "personalRoomSource")]
        personal_room_source: Option<store::room_directory::Personal>,
        artifact: store::upgrade::Artifact,
        #[serde(default)]
        predecessors: Vec<Predecessor>,
        #[serde(rename = "displayFloor")]
        display_floor: Option<DisplayFloor>,
        #[serde(rename = "staleView")]
        stale_view: Option<StaleView>,
        #[serde(rename = "presentationStyle")]
        presentation_style: Option<String>,
        #[serde(rename = "numericItemPath")]
        numeric_item_path: Option<String>,
        #[serde(rename = "itemDetailAddon")]
        item_detail_addon: Option<String>,
    }
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct DisplayFloor {
        lineage: String,
        revision: std::num::NonZeroU64,
    }
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct StaleView {
        digest: String,
        revision: std::num::NonZeroU64,
    }
    #[derive(Deserialize)]
    struct Predecessor {
        digest: String,
        successor: Option<String>,
        artifact: store::upgrade::Artifact,
    }
    // Source-tree overrides can select a retained home artifact predating
    // personal-room declarations. Recover only its checked catalog binding.
    let retained_sources: BTreeMap<_, _> = if env::var_os("CF_ROW_CATALOG").is_some() {
        let original: Vec<Demo> = serde_json::from_slice(&std::fs::read(
            PathBuf::from(env!("OUT_DIR")).join("demo-catalog.json"),
        )?)?;
        original
            .into_iter()
            .filter_map(|entry| entry.personal_room_source.map(|source| (entry.id, source)))
            .collect()
    } else {
        BTreeMap::new()
    };
    let catalog: Vec<Demo> = serde_json::from_slice(&inputs.catalog()?)?;
    let mut programs = BTreeMap::new();
    let mut paths = std::collections::BTreeSet::new();
    for (position, entry) in catalog.into_iter().enumerate() {
        if entry.id.is_empty()
            || entry.id.len() > 64
            || !entry
                .id
                .bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-' || c == b'_')
        {
            return Err("Invalid catalog pattern identifier".into());
        }
        let mut program = entry
            .artifact
            .verified_presentation(entry.private, entry.predict, Some(&entry.id))
            .map_err(|failure| failure.message)?;
        let retained_home = entry.id == "home" && store::upgrade::retained_personal_rooms(&program);
        let room_source = entry.personal_room_source.as_ref().or_else(|| {
            retained_home
                .then(|| retained_sources.get(&entry.id))
                .flatten()
        });
        if let Some(source) = room_source {
            source.verify(&program).map_err(|failure| failure.message)?;
        }
        program.personal_room_source = room_source.cloned();
        program.retained_personal_room_source = retained_home
            && room_source.is_some_and(store::room_directory::Personal::is_retained_home_binding);
        if let Some(addon) = &entry.item_detail_addon {
            if entry.id != "topics" {
                return Err("Topics discussion requires the catalog's Topics space".into());
            }
            program
                .bind_item_detail_addon(addon)
                .map_err(|failure| failure.message)?;
        }
        if !program.prediction_safe() {
            return Err("Prediction requires a fully visible row snapshot".into());
        }
        if let Some(style) = &entry.presentation_style {
            if style != &entry.id {
                return Err("A catalog style scope must match its workload".into());
            }
            program.presentation_style = Some(style.clone());
        }
        if let Some(floor) = &entry.display_floor {
            program
                .bind_display_floor(&floor.lineage, floor.revision)
                .map_err(|failure| failure.message)?;
        }
        program.current_stale_view = entry.stale_view.is_some_and(|stale| {
            program.allows_current_stale_view(&stale.digest, stale.revision.get())
        });
        for predecessor in entry.predecessors {
            let mut historical = predecessor
                .artifact
                .verified_presentation(entry.private, entry.predict, Some(&entry.id))
                .map_err(|failure| failure.message)?;
            if let Some(source) = room_source {
                source
                    .verify(&historical)
                    .map_err(|failure| failure.message)?;
            }
            historical.personal_room_source = room_source.cloned();
            historical.retained_personal_room_source = program.retained_personal_room_source
                && store::upgrade::retained_personal_rooms(&historical);
            if let Some(floor) = &entry.display_floor {
                historical
                    .bind_display_floor(&floor.lineage, floor.revision)
                    .map_err(|failure| failure.message)?;
            }
            historical
                .presentation_style
                .clone_from(&program.presentation_style);
            historical.source_file = Some(entry.file.clone());
            program
                .add_predecessor(&predecessor.digest, predecessor.successor, historical)
                .map_err(|failure| failure.message)?;
        }
        if entry.description.len() > 2048 {
            return Err("Catalog descriptions must fit in 2048 bytes".into());
        }
        program.startup_description = entry.description;
        program.startup_default = position == 0;
        if let Some(path) = entry.numeric_item_path {
            if first_document_workload(&path).as_deref() != Some(&path)
                || !paths.insert(path.clone())
            {
                return Err("Numeric item paths require unique canonical slugs".into());
            }
            if matches!(program.item_key, Some(store::ItemKey::Key)) {
                return Err("A numeric item path requires a numeric item route".into());
            }
            program.numeric_item_path = Some(path);
        }
        program.source_file = Some(entry.file);
        if programs.insert(entry.id, program).is_some() {
            return Err("Duplicate demo pattern ID".into());
        }
    }
    Ok(programs)
}

#[tokio::main]
async fn main() -> std::result::Result<(), Box<dyn std::error::Error>> {
    let mut args = env::args().skip(1);
    let inputs = release::Inputs::from_env()?;
    if let Some(
        command @ ("--checkpoint-workload"
        | "--fork-workload"
        | "--compare-workload"
        | "--checkpoint-checklist"
        | "--fork-checklist"
        | "--compare-checklist"),
    ) = env::args_os()
        .nth(1)
        .and_then(|arg| arg.into_string().ok())
        .as_deref()
    {
        let paths: Vec<PathBuf> = env::args_os().skip(2).map(PathBuf::from).collect();
        match (command, paths.as_slice()) {
            ("--checkpoint-workload", [database, workload, directory]) => println!(
                "{}",
                store::lifecycle::checkpoint(
                    database,
                    workload.to_str().ok_or("Invalid workload ID")?,
                    directory
                )?
                .display()
            ),
            ("--checkpoint-checklist", [database, directory]) => println!(
                "{}",
                store::lifecycle::checkpoint(database, "checklist", directory)?.display()
            ),
            ("--fork-workload" | "--fork-checklist", [checkpoint, directory]) => println!(
                "{}",
                store::lifecycle::fork(checkpoint, directory)?.display()
            ),
            ("--compare-workload" | "--compare-checklist", [checkpoint, database, directory]) => {
                println!(
                    "{}",
                    store::lifecycle::compare(checkpoint, database, directory)?
                )
            }
            _ => {
                return Err(
                    "Pass a workload, checkpoint/database and a private directory as documented"
                        .into(),
                );
            }
        }
        return Ok(());
    }

    if env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--package-release")) {
        if cfg!(feature = "test-writer-hold") {
            return Err("The writer-hold test binary cannot package releases".into());
        }
        let mut paths = env::args_os().skip(2);
        let destination = paths.next().ok_or("Pass a new release directory")?;
        if paths.next().is_some() {
            return Err("Usage: commonfabric-row-server --package-release DIRECTORY".into());
        }
        load_workloads(&inputs)?;
        return inputs.package(std::path::Path::new(&destination));
    }
    if env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--catalog-path")) {
        if env::args_os().len() != 2 {
            return Err("Unexpected argument".into());
        }
        println!("{}", inputs.catalog_path().display());
        return Ok(());
    }
    if env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--migrate-attachments")) {
        let mut paths = env::args_os().skip(2);
        let path = paths
            .next()
            .ok_or("Pass an existing stopped SQLite database")?;
        if paths.next().is_some() {
            return Err("Usage: commonfabric-row-server --migrate-attachments DATABASE".into());
        }
        let report = Store::migrate_attachments(std::path::Path::new(&path))
            .map_err(|failure| failure.message)?;
        println!("{report}");
        return Ok(());
    }
    if env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--migrate-item-archives")) {
        let mut paths = env::args_os().skip(2);
        let path = paths
            .next()
            .ok_or("Pass an existing stopped SQLite database")?;
        if paths.next().is_some() {
            return Err("Usage: commonfabric-row-server --migrate-item-archives DATABASE".into());
        }
        let report = Store::migrate_item_archives(std::path::Path::new(&path))
            .map_err(|failure| failure.message)?;
        println!("{report}");
        return Ok(());
    }
    if env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--verify-database")) {
        let mut paths = env::args_os().skip(2);
        let path = paths.next().ok_or("Pass an existing database file")?;
        if paths.next().is_some() {
            return Err("Usage: commonfabric-row-server --verify-database DATABASE".into());
        }
        database_verification::verify(std::path::Path::new(&path))?;
        return Ok(());
    }
    if env::args().nth(1).as_deref() == Some("--print-compiled-plan") {
        args.next();
        let workload = args.next().ok_or("Pass a workload ID")?;
        if args.next().is_some() {
            return Err("Unexpected argument".into());
        }
        let programs = load_workloads(&inputs)?;
        let program = programs.get(&workload).ok_or("Unknown workload ID")?;
        print!("{}", program.plan);
        return Ok(());
    }

    if env::args().nth(1).as_deref() == Some("--inspect-store") {
        args.next();
        let path = PathBuf::from(args.next().ok_or("Pass an existing SQLite database")?);
        if args.next().is_some() {
            return Err("Unexpected argument".into());
        }
        println!("{}", inspector::summary(&path)?);
        return Ok(());
    }

    if let Some(command @ ("--civil-timezone" | "--lunch-timezone")) = env::args().nth(1).as_deref()
    {
        const USAGE: &str =
            "Usage: commonfabric-row-server --civil-timezone DATABASE WORKLOAD IANA_ZONE";
        args.next();
        let database = PathBuf::from(args.next().ok_or(USAGE)?);
        let legacy = command == "--lunch-timezone";
        let workload = if legacy {
            "lunch_poll".into()
        } else {
            args.next().ok_or(USAGE)?
        };
        let timezone = args.next().ok_or(USAGE)?;
        if args.next().is_some() || database.is_dir() {
            return Err(USAGE.into());
        }
        store::civil_calendar::validate_timezone(&timezone).map_err(|failure| failure.message)?;
        let mut store =
            Store::open(&database, load_workloads(&inputs)?).map_err(|failure| failure.message)?;
        store
            .configure_calendar(&workload, &timezone, legacy)
            .map_err(|failure| failure.message)?;
        println!("{workload} timezone: {timezone}");
        return Ok(());
    }

    if env::args().nth(1).as_deref() == Some("--convert-typed-relation") {
        const USAGE: &str = "Usage: commonfabric-row-server --convert-typed-relation DATABASE WORKLOAD RELATION EXPECTED_DIGEST";
        args.next();
        let database = PathBuf::from(args.next().ok_or(USAGE)?);
        let workload = args.next().ok_or(USAGE)?;
        let relation = args.next().ok_or(USAGE)?;
        let digest = args.next().ok_or(USAGE)?;
        if args.next().is_some() || !database.is_file() {
            return Err(USAGE.into());
        }
        let mut store =
            Store::open(&database, load_workloads(&inputs)?).map_err(|failure| failure.message)?;
        let report = store
            .convert_typed_relation(&workload, &relation, &digest)
            .map_err(|failure| failure.message)?;
        println!("{report}");
        return Ok(());
    }

    if env::args().nth(1).as_deref() == Some("--bootstrap-retained-workload") {
        const USAGE: &str = "Usage: commonfabric-row-server --bootstrap-retained-workload NEW_DATABASE WORKLOAD RETAINED_DIGEST";
        args.next();
        let database = PathBuf::from(args.next().ok_or(USAGE)?);
        let workload = args.next().ok_or(USAGE)?;
        let digest = args.next().ok_or(USAGE)?;
        if args.next().is_some() {
            return Err(USAGE.into());
        }
        let workloads = load_workloads(&inputs)?;
        let program = workloads
            .get(&workload)
            .ok_or("Unknown workload")?
            .retained_bootstrap(&digest)
            .map_err(|error| error.message)?;
        for suffix in [
            ".restore.sqlite",
            ".writer.lock",
            "-wal",
            "-shm",
            "-journal",
        ] {
            let mut sidecar = database.as_os_str().to_owned();
            sidecar.push(suffix);
            if std::fs::symlink_metadata(sidecar).is_ok() {
                return Err("Bootstrap requires a new database and no existing sidecars".into());
            }
        }
        std::fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&database)?;
        let mut store = Store::open(&database, BTreeMap::from([(workload.clone(), program)]))
            .map_err(|error| error.message)?;
        let reader = session_role::Session {
            id: "retained-bootstrap".into(),
            role: session_role::Role::Reader,
        };
        store
            .read_as(&workload, &reader, None)
            .map_err(|error| error.message)?;
        println!("{}", json!({"workload":workload,"digest":digest}));
        return Ok(());
    }

    if env::args().nth(1).as_deref() == Some("--upgrade-workload") {
        args.next();
        let database = PathBuf::from(args.next().ok_or("Pass an existing database file")?);
        let workload = args.next().ok_or("Pass a workload ID")?;
        let source = args.next();
        let defaults = args
            .next()
            .map(std::fs::read)
            .transpose()?
            .map(|source| serde_json::from_slice(&source))
            .transpose()?
            .unwrap_or_default();
        if args.next().is_some() || !database.is_file() {
            return Err("Usage: commonfabric-row-server --upgrade-workload DATABASE WORKLOAD [ARTIFACT [DEFAULTS]]".into());
        }
        let artifact = match source {
            Some(path) => Some(serde_json::from_slice(&std::fs::read(path)?)?),
            None => None,
        };
        let programs = load_workloads(&inputs)?;
        let packaged = if artifact.is_none() {
            Some(
                programs
                    .get(&workload)
                    .ok_or("Unknown packaged workload")?
                    .clone(),
            )
        } else {
            None
        };
        let mut store = Store::open(&database, programs).map_err(|error| error.message)?;
        let artifact = match artifact {
            Some(artifact) => artifact,
            None => packaged
                .ok_or("Unknown packaged workload")?
                .packaged_upgrade(
                    store
                        .installed_digest(&workload)
                        .map_err(|error| error.message)?,
                )
                .map_err(|error| error.message)?,
        };
        let report = store
            .upgrade_workload(&workload, artifact, defaults)
            .map_err(|error| error.message)?;
        println!("{report}");
        return Ok(());
    }

    let file = PathBuf::from(
        args.next()
            .ok_or("Usage: commonfabric-row-server DATABASE [PORT]")?,
    );
    let port = args
        .next()
        .map(|s| s.parse::<u16>())
        .transpose()?
        .unwrap_or(17363);
    let mut operator_dir = None;
    let mut private_http_dir = None;
    while let Some(option) = args.next() {
        let destination = match option.as_str() {
            "--operator-dir" => &mut operator_dir,
            "--private-http-dir" => &mut private_http_dir,
            _ => return Err("Unknown server option".into()),
        };
        if destination.is_some() {
            return Err("Duplicate server option".into());
        }
        *destination = Some(PathBuf::from(
            args.next().ok_or("Pass a private socket directory")?,
        ));
    }
    let programs = Arc::new(load_workloads(&inputs)?);
    let assets = Arc::new(inputs.assets(|shell| source::navigation(shell, &programs))?);
    let implementation = inputs.tracker()?;
    let (tcp, private, host, port) = if let Some(dir) = &private_http_dir {
        if port == 0 || file.is_dir() {
            return Err("Private HTTP serving requires one database and a fixed port for the logical HTTP origin".into());
        }
        let private = operator::bind_private(dir, "api.sock", "api.lock")?;
        let host = if port == 80 {
            "127.0.0.1".to_string()
        } else {
            format!("127.0.0.1:{port}")
        };
        (None, Some(private), host, port)
    } else {
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", port)).await?;
        let address = listener.local_addr()?;
        (Some(listener), None, address.to_string(), address.port())
    };
    let workers = Arc::new(tokio::sync::Semaphore::new(4));
    let fixture = env::var("CF_ROW_LOOPBACK_EFFECT_FIXTURE")
        .ok()
        .map(|value| effects::Fixture::parse(&value))
        .transpose()?
        .map(Arc::new);
    if file.is_dir() && fixture.is_some() {
        return Err("The loopback effect fixture needs a dedicated database".into());
    }
    let make_app = |db: Arc<directory::Space>, cookie_name: String, cookie_path: String| {
        let subscribers = Arc::new(Subscribers::default());
        let watchers = Arc::downgrade(&subscribers);
        let calendar = db.clone();
        tokio::spawn(async move {
            let mut timer = tokio::time::interval(std::time::Duration::from_secs(60));
            let mut observed = BTreeMap::new();
            loop {
                timer.tick().await;
                let Some(watchers) = watchers.upgrade() else {
                    break;
                };
                let scopes = watchers.watches.clock_scopes();
                if scopes.is_empty() {
                    observed.clear();
                    continue;
                }
                let calendar = calendar.clone();
                let Ok(Ok(days)) = tokio::task::spawn_blocking(move || {
                    calendar.with(|store| store.clock_days(scopes))
                })
                .await
                else {
                    continue;
                };
                let mut next = BTreeMap::new();
                for (scope, day) in days {
                    if observed.get(&scope) != Some(&day) {
                        watchers.publish(scope.clone());
                    }
                    next.insert(scope, day);
                }
                observed = next;
            }
        });
        let sequencer =
            sequencer::Sequencer::start(db.clone(), subscribers.clone(), workers.clone());
        App {
            bindings: Arc::default(),
            space_name: String::new(),
            peers: None,
            db,
            changes: subscribers,
            sequencer,
            assets: assets.clone(),
            implementation: implementation.clone(),
            host: host.clone(),
            cookie_name,
            cookie_path,
            frame_epoch: tokio::time::Instant::now(),
            effects: fixture.clone(),
        }
    };
    let _directory_lock = file
        .is_dir()
        .then(|| directory::Manifest::lock(&file))
        .transpose()?;
    let routes = if file.is_dir() {
        let manifest = directory::Manifest::load(&file)?;
        let entries: BTreeMap<_, _> = manifest
            .spaces
            .into_iter()
            .map(|name| {
                let space = Arc::new(
                    directory::Space::parked(file.join(format!("{name}.sqlite")), programs.clone())
                        .with_rules(
                            manifest
                                .rules
                                .iter()
                                .filter(|rule| rule.source == name)
                                .cloned()
                                .collect(),
                        ),
                );
                (name, space)
            })
            .collect();
        let mut consumers: BTreeMap<String, BTreeMap<String, Arc<binding::Binding>>> =
            BTreeMap::new();
        for spec in manifest.bindings {
            let binding = spec.bind(&file, &entries, &programs)?;
            if consumers
                .entry(spec.consumer)
                .or_default()
                .insert(spec.name, Arc::new(binding))
                .is_some()
            {
                return Err("Duplicate consumer binding".into());
            }
        }
        let peers = peers::Peers::start(&file, &consumers).await?;
        let mut root = Router::new();
        let mut apps = BTreeMap::new();
        for (name, space) in &entries {
            let mut app = make_app(
                space.clone(),
                format!("cf_row_session_{port}_{name}"),
                format!("/spaces/{name}/"),
            );
            app.peers = peers.clone();
            app.space_name = name.clone();
            app.bindings = Arc::new(consumers.remove(name).unwrap_or_default());
            if operator_dir.is_some() || !manifest.rules.is_empty() || peers.is_some() {
                apps.insert(name.clone(), app.clone());
            }
            if name != "spaces" {
                root = root.merge(address_routes(name, app.clone()));
            }
            root = root.nest(&format!("/spaces/{name}/"), routes(app));
        }
        if let Some(peers) = peers {
            peers.attach_rule_targets(&apps)?;
        }
        rules::start(&apps, &manifest.rules).map_err(|error| error.message)?;
        if let Some(dir) = &operator_dir {
            operator::start(dir, apps)?;
        }
        let entries = entries.into_values().collect();
        tokio::spawn(directory::sweep(
            entries,
            Some(std::time::Duration::from_secs(manifest.idle_seconds)),
        ));
        root
    } else {
        let db = Arc::new(directory::Space::parked_with_effects(
            file,
            programs,
            fixture.clone(),
        ));
        db.with(|_| Ok(())).map_err(|e| e.message)?;
        tokio::spawn(directory::sweep(vec![db.clone()], None));
        let app = make_app(db, format!("cf_row_session_{port}"), "/".into());
        effects::start_scheduled(&app);
        if let Some(dir) = &operator_dir {
            operator::start(dir, [("default".to_owned(), app.clone())].into())?;
        }
        routes(app.clone()).merge(address_routes("default", app))
    };
    if let Some((listener, _lock)) = private {
        println!("Compiled row server listening on private HTTP socket for http://{host}/");
        axum::serve(listener, routes).await?;
    } else if let Some(listener) = tcp {
        println!("Compiled row server listening on http://{host}/");
        axum::serve(listener, routes).await?;
    }
    Ok(())
}

fn routes(app: App) -> Router {
    Router::new()
        .route(
            "/api/protocol",
            get(|| async { Json(json!({"kind":"commonfabric-compiled-row","version":1})) }),
        )
        .route("/api/session", get(session))
        .route("/api/view", get(view))
        .route("/api/collection-thread", get(collection_thread))
        .route(
            "/api/collection-thread/subscribe",
            get(subscription::related_collection),
        )
        .route("/api/first", get(first))
        .route(
            "/api/chat-rooms",
            get(shared_chat_rooms).post(change_shared_chat_room),
        )
        .route(
            "/api/chat-files",
            get(chat_files::list).post(chat_files::upload),
        )
        .route("/api/chat-compose", post(chat_files::compose))
        .route("/api/chat-files/{id}", get(chat_files::download))
        .route("/api/topic", get(topic_detail))
        .route("/api/record", get(public_record))
        .route("/api/item", get(item_detail))
        .route("/api/item/subscribe", get(subscription::item))
        .route("/api/topic/subscribe", get(subscription::topic))
        .route("/api/topics/page", post(set_topic_card_limit))
        .route("/api/activity/page", post(set_activity_page))
        .route("/api/search", get(search_public))
        .route("/api/search/subscribe", get(subscription::search))
        .route("/api/event", post(commit))
        .route("/api/{workload}/undo", post(undo))
        .route("/api/effects", post(effects::queue))
        .route("/api/effects/{id}", get(effects::status))
        .route("/api/effects/{id}/dispatch", post(effects::dispatch))
        .route(
            "/api/effects/{id}/confirm-tool",
            post(effects::tools::confirm),
        )
        .route("/api/effects/{id}/stream", get(effects::subscribe))
        .route("/api/effects/{id}/cancel", post(effects::cancel))
        .route("/api/remote/{name}", post(peers::read))
        .route("/api/remote/{name}/event", post(peers::fenced_event))
        .route("/api/bindings/{name}", get(binding::read))
        .route("/api/changes", get(changes))
        .route("/api/dialog", get(subscription::dialog))
        .route("/api/dialog/stop", post(effects::stop_dialog))
        .route("/api/dialog/subscribe", get(subscription::dialog_stream))
        .route("/api/subscribe", get(subscription::subscribe))
        .route("/plans/{file}", get(plan))
        .route("/implementation", get(implementation_status))
        .route("/source/{name}", get(source::show))
        .route("/api/catalog", get(source::catalog))
        .route("/api/descriptor", get(source::descriptor))
        .fallback(get(asset))
        .layer(DefaultBodyLimit::max(32 * 1024))
        .layer(middleware::from_fn_with_state(app.clone(), same_origin))
        .with_state(app)
}
