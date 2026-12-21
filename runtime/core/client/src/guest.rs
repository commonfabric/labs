//! Fetch a mounted guest's immutable files from this lease's server.
//! The application never supplies a URL, redirect or expected digest.

use crate::{Client, EngineMount, Result, session::http};
use commonfabric_core_abi::GuestAsset;
use commonfabric_core_ir::bundle::valid_path;
use http_body_util::{BodyExt, Empty, Limited};
use hyper::{Request, Uri, body::Bytes};
use sha2::{Digest, Sha256};
use std::fmt::Write;
use tokio::time::timeout;

fn encode(path: &str) -> Result<String> {
    if !valid_path(path) {
        return Err("Invalid guest file path".into());
    }
    let mut out = String::new();
    for b in path.bytes() {
        if b.is_ascii_alphanumeric() || b"/.-_~".contains(&b) {
            out.push(char::from(b));
        } else {
            write!(out, "%{b:02X}")?;
        }
    }
    Ok(out)
}

impl Client {
    /// The host must also recheck that the guest remains mounted after the
    /// asynchronous fetch, before releasing the result to the page.
    pub async fn guest_file(&self, mount: &EngineMount, asset: &GuestAsset) -> Result<Vec<u8>> {
        if asset.subscription() != mount.id() || asset.size() > 4 << 20 {
            return Err("Invalid guest asset".into());
        }
        self.check_guest_mount(mount, asset.plan())?;
        let uri: Uri = self.endpoint.parse()?;
        let host = uri.authority().ok_or("Missing authority")?.as_str();
        let tls = uri.scheme_str() == Some("wss");
        let path = format!(
            "/spaces/{}/plans/{}/files/{}",
            hex::encode(mount.space()),
            hex::encode(asset.plan()),
            encode(asset.specifier())?
        );
        let request = Request::get(path)
            .header("host", host)
            .header(
                "authorization",
                format!("Bearer {}", hex::encode(self.token())),
            )
            .body(Empty::<Bytes>::new())?;
        let fetch = async {
            let response = http(host, tls, &self.config, request).await?;
            let data = Limited::new(response.into_body(), asset.size() as usize)
                .collect()
                .await?
                .to_bytes();
            if data.len() != asset.size() as usize
                || <[u8; 32]>::from(Sha256::digest(&data)) != asset.hash()
            {
                return Err("Guest file mismatch".into());
            }
            self.check_guest_mount(mount, asset.plan())?;
            Ok(data.to_vec())
        };
        timeout(self.config.request_timeout, fetch).await?
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_segments_are_encoded_once() {
        assert_eq!(
            encode("site/my file%20.js").unwrap(),
            "site/my%20file%2520.js"
        );
        for path in [
            "../file",
            "/absolute",
            "x?query",
            "https://host/path",
            "x#hash",
        ] {
            assert!(encode(path).is_err());
        }
    }
}
