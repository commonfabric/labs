//! Authenticated, plan-addressed bundle files (CLIENT-105).

use std::sync::Arc;

use axum::{
    extract::{Path, State, rejection::PathRejection},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
};
use commonfabric_core_ir::{bundle::valid_path, plan::PlanHash};

use crate::{
    auth::decode_hex,
    http::{HttpState, session_peer},
};

type Address = Path<(String, String, String)>;

/// Path decoding failures and missing authority have the same empty reply.
pub(crate) async fn get(
    State(state): State<Arc<HttpState>>,
    headers: HeaderMap,
    address: Result<Address, PathRejection>,
) -> Response {
    let bytes = match read(&state, &headers, address.ok()).await {
        Ok(Some(bytes)) => bytes,
        Ok(None) => {
            return (StatusCode::NOT_FOUND, [(header::CACHE_CONTROL, "no-store")]).into_response();
        }
        Err(()) => {
            return (
                StatusCode::SERVICE_UNAVAILABLE,
                [
                    (header::RETRY_AFTER, "1"),
                    (header::CACHE_CONTROL, "no-store"),
                ],
            )
                .into_response();
        }
    };
    // Only the verified guest node assigns a media type. Direct navigation
    // must never execute a bundle file with the server's origin.
    (
        [
            (header::CONTENT_TYPE, "application/octet-stream"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            (header::CONTENT_DISPOSITION, "attachment"),
            (
                header::CONTENT_SECURITY_POLICY,
                "sandbox; default-src 'none'",
            ),
            (
                header::CACHE_CONTROL,
                "private, max-age=31536000, immutable",
            ),
            (header::VARY, "Authorization"),
        ],
        bytes,
    )
        .into_response()
}

async fn read(
    state: &HttpState,
    headers: &HeaderMap,
    address: Option<Address>,
) -> Result<Option<Vec<u8>>, ()> {
    let Some(peer) = session_peer(state, headers) else {
        return Ok(None);
    };
    let Some(Path((space, plan, specifier))) = address else {
        return Ok(None);
    };
    if !valid_path(&specifier) {
        return Ok(None);
    }
    let Some(plan_bytes) = decode_hex(&plan) else {
        return Ok(None);
    };
    let hash = PlanHash(plan_bytes);
    let Some(space_id) = decode_hex(&space) else {
        return Ok(None);
    };
    let directory = state.directory.shared.clone();
    let Ok(turn) = directory.turn(space_id).await else {
        return Err(());
    };
    Ok(state
        .lookup(move || directory.plan_file(turn, &peer, hash, &specifier))
        .await
        .ok()
        .flatten())
}
