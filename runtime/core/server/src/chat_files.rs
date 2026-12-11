//! HTTP ingress and authenticated delivery for compiled row attachments.

use std::{collections::BTreeSet, time::Duration};

use axum::{
    Json,
    body::to_bytes,
    extract::{Path, Query, Request, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

use crate::{
    App, Event, Failure, InstanceId, Result, authenticated, cookie, session_response,
    store::chat_files::{
        Bundle, MAX_BYTES, MAX_COMPOSER_BYTES, MAX_COMPOSER_FILES, SelectedFile, Upload,
        composed_action,
    },
};

const MAX_HEADER: usize = 32 * 1024;
const MAX_PACKET: usize = 4 + MAX_HEADER + MAX_COMPOSER_BYTES;
// Hold the permit with the queued bundle even if the uploader disconnects.
static COMPOSING: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(4);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ComposeHeader {
    event: Event,
    files: Vec<ComposePart>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ComposePart {
    id: Uuid,
    name: String,
    size: usize,
}

pub(crate) async fn compose(State(app): State<App>, request: Request) -> Result<Response> {
    let headers = request.headers();
    let token = cookie(headers, &app.cookie_name)
        .ok_or_else(|| Failure::new(401, "Sign in to attach a file"))?;
    if headers
        .get(header::CONTENT_TYPE)
        .is_none_or(|value| value != "application/octet-stream")
    {
        return Err(Failure::new(
            415,
            "Use the binary message attachment format",
        ));
    }
    if headers
        .get(header::CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok()?.parse::<u64>().ok())
        .is_some_and(|size| size > MAX_PACKET as u64)
    {
        return Err(Failure::new(413, "The message attachments are too large"));
    }
    let permit = COMPOSING
        .try_acquire()
        .map_err(|_| Failure::new(503, "The attachment queue is busy. Retry this message"))?;
    let body = tokio::time::timeout(
        Duration::from_secs(15),
        to_bytes(request.into_body(), MAX_PACKET),
    )
    .await
    .map_err(|_| Failure::new(408, "The message upload timed out"))?
    .map_err(|_| Failure::new(413, "The message attachments are too large"))?;
    let invalid = || Failure::new(400, "Invalid message attachment bundle");
    let size = u32::from_be_bytes(
        body.get(..4)
            .ok_or_else(invalid)?
            .try_into()
            .map_err(Failure::internal)?,
    ) as usize;
    if size > MAX_HEADER {
        return Err(invalid());
    }
    let mut offset = 4 + size;
    let ComposeHeader { mut event, files } =
        serde_json::from_slice(body.get(4..offset).ok_or_else(invalid)?).map_err(|_| invalid())?;
    if event.workload != "fabrichat"
        || !event.args.is_object()
        || files.is_empty()
        || files.len() > MAX_COMPOSER_FILES
        || body.len() - offset > MAX_COMPOSER_BYTES
    {
        return Err(invalid());
    }
    event.action = composed_action(&event.action).ok_or_else(invalid)?.into();
    let mut ids = BTreeSet::new();
    let mut selected = Vec::with_capacity(files.len());
    for file in files {
        if file.size > MAX_BYTES || !ids.insert(file.id) || file.size > body.len() - offset {
            return Err(invalid());
        }
        let end = offset + file.size;
        let entry = SelectedFile {
            id: file.id,
            name: file.name,
            body: body.slice(offset..end),
        };
        entry.validate()?;
        selected.push(entry);
        offset = end;
    }
    if offset != body.len() {
        return Err(invalid());
    }
    let turn = app
        .sequencer
        .submit_composed(
            token,
            event,
            Bundle {
                files: selected,
                _permit: permit,
            },
        )
        .await?;
    let status = StatusCode::from_u16(turn.status).map_err(Failure::internal)?;
    Ok((status, Json(turn.reply)).into_response())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct UploadQuery {
    workload: Option<String>,
    instance: Option<InstanceId>,
    id: Uuid,
    message: String,
    name: String,
}

pub(crate) async fn upload(
    State(app): State<App>,
    Query(query): Query<UploadQuery>,
    request: Request,
) -> Result<Response> {
    let headers = request.headers();
    if headers
        .get(header::CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok()?.parse::<u64>().ok())
        .is_some_and(|length| length > MAX_BYTES as u64)
    {
        return Err(Failure::new(413, "The attachment is too large"));
    }
    let token = cookie(headers, &app.cookie_name);
    if token.is_none() {
        return Err(Failure::new(401, "Sign in to attach a file"));
    }
    let body = to_bytes(request.into_body(), MAX_BYTES)
        .await
        .map_err(|_| {
            Failure::new(
                413,
                "The attachment could not be read within its size limit",
            )
        })?;
    let change = app
        .with_store(move |db| {
            let actor = authenticated(db, token.as_deref())?;
            db.add_attachment(
                query.workload.as_deref().unwrap_or("fabrichat"),
                &actor,
                query.instance,
                Upload {
                    id: query.id,
                    message: query.message,
                    name: query.name,
                    body,
                },
            )
        })
        .await?;
    if let Some(change) = change {
        app.changes.publish(change);
    }
    session_response(&app, json!({"ok":true,"id":query.id}), None)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ListQuery {
    workload: Option<String>,
    instance: Option<InstanceId>,
}

pub(crate) async fn list(
    State(app): State<App>,
    headers: HeaderMap,
    Query(query): Query<ListQuery>,
) -> Result<Response> {
    let token = cookie(&headers, &app.cookie_name);
    let reply = app
        .with_store(move |db| {
            let actor = authenticated(db, token.as_deref())?;
            db.list_attachments(
                query.workload.as_deref().unwrap_or("fabrichat"),
                &actor,
                query.instance,
            )
        })
        .await?;
    session_response(&app, reply, None)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DownloadQuery {
    workload: Option<String>,
    instance: Option<InstanceId>,
    preview: Option<bool>,
}

pub(crate) async fn download(
    State(app): State<App>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    Query(query): Query<DownloadQuery>,
) -> Result<Response> {
    let token = cookie(&headers, &app.cookie_name);
    let file = app
        .with_store(move |db| {
            let actor = authenticated(db, token.as_deref())?;
            db.read_attachment(
                query.workload.as_deref().unwrap_or("fabrichat"),
                &actor,
                query.instance,
                id,
            )
        })
        .await?;
    let preview = query.preview == Some(true) && file.media_type.starts_with("image/");
    let mut response = file.body.into_response();
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_str(if preview {
            &file.media_type
        } else {
            "application/octet-stream"
        })
        .map_err(Failure::internal)?,
    );
    let mut encoded = String::new();
    for byte in file.name.bytes() {
        use std::fmt::Write;
        write!(encoded, "%{byte:02X}").map_err(Failure::internal)?;
    }
    let disposition = if preview { "inline" } else { "attachment" };
    response.headers_mut().insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_str(&format!("{disposition}; filename*=UTF-8''{encoded}"))
            .map_err(Failure::internal)?,
    );
    // Even preview bytes are isolated from any page privileges if opened directly.
    response.headers_mut().insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("sandbox"),
    );
    Ok(response)
}
