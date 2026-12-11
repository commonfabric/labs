//! HTTP ingress and authenticated delivery for compiled FabriChat attachments.

use axum::{
    body::to_bytes,
    extract::{Path, Query, Request, State},
    http::{HeaderMap, HeaderValue, header},
    response::{IntoResponse, Response},
};
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

use crate::{
    App, Failure, InstanceId, Result, authenticated, cookie, session_response,
    store::chat_files::{MAX_BYTES, Upload},
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct UploadQuery {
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
            db.add_chat_file(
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
pub(crate) struct DownloadQuery {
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
            db.read_chat_file(&actor, query.instance, id)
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
