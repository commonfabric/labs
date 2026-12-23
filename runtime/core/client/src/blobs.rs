//! File bytes travel only in HTTP bodies. The active row subscription
//! authorizes the download and supplies its expected content address.

use crate::{
    Address, Client, ClientError, ClientResult, Entity, Id, Read, Result, TypedEdit, TypedValue,
    json,
    session::{http, response_json},
};
use commonfabric_core_identity::MlDsa65Did;
use commonfabric_core_protocol::upload::FETCHED_HEADER;
pub use commonfabric_core_protocol::upload::Fetched;
use futures_util::stream;
use http_body_util::{BodyExt, Full, StreamBody};
use hyper::{
    Request, Uri,
    body::{Bytes, Frame},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::Path;
use tempfile::NamedTempFile;
use tokio::{
    fs::File,
    io::{AsyncReadExt, AsyncWriteExt},
    time::timeout,
};

/// Serializes directly as a blob argument to a verb. Hash and receipt are hex.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UploadReceipt {
    pub hash: String,
    pub size: u64,
    pub media_type: String,
    pub receipt: String,
}

impl Client {
    fn blob_endpoint(&self) -> Result<(String, bool)> {
        if !self.is_connected() {
            return Err(ClientError::Unreachable("Session ended".into()).into());
        }
        let uri: Uri = self.endpoint.parse()?;
        Ok((
            uri.authority().ok_or("Missing authority")?.to_string(),
            uri.scheme_str() == Some("wss"),
        ))
    }

    /// Uploads a file and checks the receipt against the bytes sent.
    pub async fn upload_file(
        &self,
        space: Id,
        path: impl AsRef<Path>,
        media_type: &str,
    ) -> ClientResult<UploadReceipt> {
        timeout(
            self.config.request_timeout,
            self.upload(space, path.as_ref(), media_type),
        )
        .await
        .map_err(|_| ClientError::Timeout)?
        .map_err(ClientError::classify)
    }

    /// Uploads bytes the caller holds, stating the web fetches they came
    /// from, and checks the receipt against the bytes.
    pub async fn upload_bytes(
        &self,
        space: Id,
        bytes: impl Into<Bytes>,
        media_type: &str,
        fetched: &[Fetched],
    ) -> ClientResult<UploadReceipt> {
        let bytes = bytes.into();
        let hash = hex::encode(Sha256::digest(&bytes));
        let size = bytes.len() as u64;
        timeout(
            self.config.request_timeout,
            self.send(space, media_type, size, fetched, Full::new(bytes), async {
                Ok(hash)
            }),
        )
        .await
        .map_err(|_| ClientError::Timeout)?
        .map_err(ClientError::classify)
    }

    async fn upload(&self, space: Id, path: &Path, media_type: &str) -> Result<UploadReceipt> {
        let file = File::open(path).await?;
        let size = file.metadata().await?.len();
        let (tx, rx) = tokio::sync::oneshot::channel();
        let chunks = stream::try_unfold(
            (file, Sha256::new(), size, Some(tx)),
            |(mut file, mut hash, left, tx)| async move {
                if left == 0 {
                    return Ok::<_, std::io::Error>(None);
                }
                let mut chunk = vec![0; left.min(64 * 1024) as usize];
                file.read_exact(&mut chunk).await?;
                hash.update(&chunk);
                let left = left - chunk.len() as u64;
                let mut tx = tx;
                if left == 0
                    && let Some(tx) = tx.take()
                {
                    let _ = tx.send(hex::encode(hash.finalize_reset()));
                }
                Ok(Some((
                    Frame::data(Bytes::from(chunk)),
                    (file, hash, left, tx),
                )))
            },
        );
        let hash = async move {
            Ok(if size == 0 {
                hex::encode(Sha256::digest([]))
            } else {
                rx.await?
            })
        };
        self.send(space, media_type, size, &[], StreamBody::new(chunks), hash)
            .await
    }

    /// Posts `body` as an upload and checks the receipt against its size, its
    /// media type and the digest `hash` gives once the body is sent.
    async fn send<B>(
        &self,
        space: Id,
        media_type: &str,
        size: u64,
        fetched: &[Fetched],
        body: B,
        hash: impl Future<Output = Result<String>>,
    ) -> Result<UploadReceipt>
    where
        B: hyper::body::Body<Data = Bytes> + Send + 'static,
        B::Error: Into<Box<dyn std::error::Error + Send + Sync>>,
    {
        let (host, tls) = self.blob_endpoint()?;
        let mut request = Request::post("/api/upload")
            .header("host", &host)
            .header(
                "authorization",
                format!("Bearer {}", hex::encode(self.token())),
            )
            .header("x-cf-space", hex::encode(space))
            .header("content-type", media_type)
            .header("content-length", size);
        for fetch in fetched {
            request = request.header(
                FETCHED_HEADER,
                fetch.header().ok_or("A fetch's fields cannot be stated")?,
            );
        }
        let response = http(&host, tls, &self.config, request.body(body)?).await?;
        let receipt: UploadReceipt = serde_json::from_value(response_json(response).await?)?;
        let hash = hash.await?;
        if receipt.size != size
            || receipt.hash != hash
            || receipt.media_type != media_type
            || receipt.receipt.is_empty()
            || hex::decode(&receipt.receipt).is_err()
        {
            return Err("Invalid upload receipt".into());
        }
        Ok(receipt)
    }

    /// Downloads a blob column from an unparameterized view. Publishes the
    /// destination atomically after checking both length and SHA-256.
    pub async fn fetch_to_file(
        &self,
        space: Id,
        instance: Id,
        view: u32,
        row: Id,
        column: u32,
        dest_path: impl AsRef<Path>,
    ) -> ClientResult<()> {
        timeout(
            self.config.request_timeout,
            self.fetch(space, instance, view, row, column, dest_path.as_ref()),
        )
        .await
        .map_err(|_| ClientError::Timeout)?
        .map_err(ClientError::classify)
    }

    async fn fetch(
        &self,
        space: Id,
        instance: Id,
        view: u32,
        row: Id,
        column: u32,
        dest: &Path,
    ) -> Result<()> {
        let (host, tls) = self.blob_endpoint()?;
        let address = Address::new(
            self.authority.clone(),
            Some(MlDsa65Did::from_digest(space).to_string()),
            Some(Entity::Row(instance)),
            vec![],
        )?;
        // Only a live demand can authorize /api/fetch. Keep the matching
        // window open until the server has finished the transfer.
        let count = self.limits.window.min(100);
        let mut after = None;
        let (_guard, file) = loop {
            let read = Read {
                count: Some(count),
                after,
                projection: Some(vec![column]),
                ..Default::default()
            };
            let mut guard = self
                .open_read(&address, instance, view, read, false)
                .await?;
            let baseline = guard.next().await?;
            let mut placed = Vec::new();
            let mut found = None;
            for edit in baseline.changes.into_values().flatten() {
                match edit {
                    TypedEdit::Place { id, at } => placed.push((at, id)),
                    TypedEdit::Update(update) if update.id == row && update.support.is_none() => {
                        found = update
                            .fields
                            .into_iter()
                            .find(|field| field.field_id == column)
                            .and_then(|field| field.value);
                    }
                    _ => {}
                }
            }
            if let Some(value) = found {
                break (guard, value);
            }
            let next = placed.iter().max().map(|(_, id)| *id);
            if placed.len() < count as usize || next == after {
                return Err(ClientError::NotFound("Blob column is not visible".into()).into());
            }
            after = next;
        };
        let mut matches = Vec::new();
        files(&file, &mut Vec::new(), &mut matches);
        let [(path, hash, size)] = matches.as_slice() else {
            return Err(crate::usage("Expected a single blob in the column").into());
        };
        let body = json!({"space":hex::encode(space),"instance":hex::encode(instance),"view":view,"row":hex::encode(row),"column":column,"path":path});
        let request = Request::post("/api/fetch")
            .header("host", &host)
            .header(
                "authorization",
                format!("Bearer {}", hex::encode(self.token())),
            )
            .header("content-type", "application/json")
            .body(Full::new(Bytes::from(serde_json::to_vec(&body)?)))?;
        let response = http(&host, tls, &self.config, request).await?;
        let mut body = response.into_body();
        let parent = dest
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let temp = NamedTempFile::new_in(parent)?;
        let (file, path) = temp.into_parts();
        let mut file = File::from_std(file);
        let mut digest = Sha256::new();
        let mut remaining = *size;
        while let Some(frame) = body.frame().await {
            if let Ok(bytes) = frame?.into_data() {
                remaining = remaining
                    .checked_sub(bytes.len() as u64)
                    .ok_or("Oversized blob")?;
                digest.update(&bytes);
                file.write_all(&bytes).await?;
            }
        }
        if remaining != 0 || Id::from(digest.finalize()) != *hash {
            return Err("Blob length or digest mismatch".into());
        }
        file.flush().await?;
        file.sync_all().await?;
        drop(file);
        path.persist(dest).map_err(|e| e.error)?;
        Ok(())
    }
}

// A mapped export can wrap a file in a record. The server addresses
// children by field ID, array offset or union tag.
fn files(value: &TypedValue, path: &mut Vec<u32>, found: &mut Vec<(Vec<u32>, Id, u64)>) {
    let mut visit = |index, child: &TypedValue| {
        path.push(index);
        files(child, path, found);
        path.pop();
    };
    match value {
        TypedValue::Blob { hash, size, .. } => found.push((path.clone(), *hash, *size)),
        TypedValue::Record(fields) => {
            for (id, value) in fields {
                visit(*id, value);
            }
        }
        TypedValue::Array(items) => {
            for (index, item) in items.iter().enumerate() {
                if let Some(value) = item {
                    visit(index as u32, value);
                }
            }
        }
        TypedValue::Union(tag, Some(value)) => visit(*tag, value),
        _ => {}
    }
}
