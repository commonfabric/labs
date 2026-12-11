//! HTTP representations of immutable client files shared by all spaces.

use axum::{
    body::Bytes,
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};

pub(crate) struct Asset {
    pub(crate) mime: &'static str,
    pub(crate) body: Bytes,
    pub(crate) gzip: Option<Bytes>,
}

impl Asset {
    pub(crate) fn response(&self, headers: &HeaderMap) -> Response {
        let mut gzip = None;
        let mut identity = None;
        let mut wildcard = None;
        for header in headers.get_all(header::ACCEPT_ENCODING) {
            for item in header.to_str().unwrap_or("").split(',') {
                let (name, params) = item.trim().split_once(';').unwrap_or((item.trim(), ""));
                let target = match name.trim().to_ascii_lowercase().as_str() {
                    "gzip" | "x-gzip" => &mut gzip,
                    "identity" => &mut identity,
                    "*" => &mut wildcard,
                    _ => continue,
                };
                let Some(q) = quality(params.trim()) else {
                    continue;
                };
                *target = Some(target.unwrap_or(0).max(q));
            }
        }

        let compressed = gzip.or(wildcard).unwrap_or(0);
        let mut reply = if let Some(bytes) = &self.gzip
            && compressed > 0
            && compressed >= identity.unwrap_or(0)
        {
            (
                [
                    (header::CONTENT_TYPE, self.mime),
                    (header::CONTENT_ENCODING, "gzip"),
                ],
                bytes.clone(),
            )
                .into_response()
        } else if identity.unwrap_or(if wildcard == Some(0) { 0 } else { 1000 }) > 0 {
            ([(header::CONTENT_TYPE, self.mime)], self.body.clone()).into_response()
        } else {
            StatusCode::NOT_ACCEPTABLE.into_response()
        };
        reply
            .headers_mut()
            .insert(header::VARY, HeaderValue::from_static("Accept-Encoding"));
        reply
    }
}

fn quality(params: &str) -> Option<u16> {
    if params.is_empty() {
        return Some(1000);
    }
    let (key, value) = params.split_once('=')?;
    if !key.trim().eq_ignore_ascii_case("q") {
        return None;
    }
    let value = value.trim();
    let (whole, fraction) = value.split_once('.').unwrap_or((value, ""));
    if fraction.len() > 3 || !fraction.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    match whole {
        "0" => Some(
            fraction
                .bytes()
                .zip([100, 10, 1])
                .map(|(digit, factor)| u16::from(digit - b'0') * factor)
                .sum(),
        ),
        "1" if fraction.bytes().all(|digit| digit == b'0') => Some(1000),
        _ => None,
    }
}
