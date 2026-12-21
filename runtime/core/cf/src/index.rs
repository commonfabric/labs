//! The pattern index client: enrollment, search, fetching a shared version,
//! and sharing a local bundle. Each signed call carries CF1 first-party
//! request headers, the scheme the index's `functions/src/auth/cf1-verify.ts`
//! verifies. The index records where a shared version came from as
//! `parents`; `cf` learns them from its provenance log, which records every
//! version it fetched against the bundle directory the fetch fed into. The
//! wire shapes are the pattern index's `docs/new-runtime-semantics.md`.

use std::{
    collections::BTreeMap,
    fs,
    io::IsTerminal,
    path::{Path, PathBuf},
    sync::Arc,
};

use base64::{
    Engine,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
};
use commonfabric_core_client::{Failure, Result, usage};
use commonfabric_core_compiler::PlanLock;
use commonfabric_core_identity::SigningKey;
use commonfabric_core_ir::bundle::{SourceManifest, source_bytes, source_text, valid_path};
use http_body_util::{BodyExt, Full, Limited};
use hyper::{Request, Uri, body::Bytes, client::conn::http1};
use hyper_util::rt::TokioIo;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::net::TcpStream;
use tokio_rustls::{
    TlsConnector,
    rustls::{ClientConfig, RootCertStore, pki_types::ServerName},
};

use crate::{
    args::{Channel, Cli, IndexArgs, IndexCommand},
    bundle::bundle,
    keys,
};

pub const DEFAULT_INDEX: &str = "https://us-central1-pattern-index.cloudfunctions.net";

const PROOF_DOMAIN: &str = "common-toolshed-first-party-request-v1";
const PROOF_KIND: &str = "mldsa65";
/// The verifier accepts a proof that lives at most 300 seconds.
const VALID_FOR_SECONDS: u64 = 60;
/// How long one request to the index may take, connection to last byte.
const TIMEOUT: std::time::Duration = std::time::Duration::from_secs(120);
/// A read with source carries a whole bundle.
const RESPONSE_BYTES: usize = 32 * 1024 * 1024;

pub async fn run(cli: &Cli, args: &IndexArgs) -> Result<Value> {
    let index = Index::new(&args.index)?;
    let log = || Provenance::path(args.provenance.as_deref());
    match &args.command {
        IndexCommand::Enroll { no_open } => {
            let key = keys::signer(cli.key.as_deref())?;
            enroll(&index, &key, !no_open).await
        }
        IndexCommand::Search { query, limit } => {
            let key = keys::signer(cli.key.as_deref())?;
            let reply = index
                .call(&key, "searchPatterns", &json!({"text":query,"limit":limit}))
                .await?;
            Ok(json!({"status":"found","index":reply}))
        }
        IndexCommand::Read { reference, into } => {
            let key = keys::signer(cli.key.as_deref())?;
            let into = existing_dir(into.as_deref().unwrap_or(Path::new(".")))?;
            let log = log()?;
            let provenance = Provenance::load(&log)?;
            let fetched = fetch(&index, &key, reference).await?;
            let program = Program::fetched(&fetched.reply)?;
            provenance.record(&into, &fetched).save(&log)?;
            Ok(json!({
                "status":"found",
                "ref":fetched.parent.reference,
                "lineage":fetched.lineage,
                "number":fetched.number,
                "recordedFor":into,
                "entry":program.entry,
                "files":program.texts(),
                "assets":program.assets(),
            }))
        }
        IndexCommand::Take { reference, dir } => {
            let key = keys::signer(cli.key.as_deref())?;
            // The log is read first, so a copy is never written that
            // cannot be recorded.
            let log = log()?;
            let provenance = Provenance::load(&log)?;
            let fetched = fetch(&index, &key, reference).await?;
            let program = Program::fetched(&fetched.reply)?;
            let dir = program.write_copy(dir)?;
            provenance.record(&dir, &fetched).save(&log)?;
            Ok(json!({
                "status":"found",
                "ref":fetched.parent.reference,
                "lineage":fetched.lineage,
                "number":fetched.number,
                "dir":dir,
                "entry":dir.join(&program.entry),
                "message":"Saved as a copy with no lock. Its first save starts a new lineage, and sharing it names this version as a parent.",
            }))
        }
        IndexCommand::Share {
            entry,
            lock,
            root,
            name,
            description,
            tag,
            channel,
            parent,
            brand,
        } => {
            let key = keys::signer(cli.key.as_deref())?;
            let lock_bytes = fs::read(lock)?;
            let lineage = PlanLock::parse(std::str::from_utf8(&lock_bytes)?)
                .map_err(|_| usage("Invalid pattern lock"))?
                .lineage;
            let source = bundle(entry, root.as_deref(), Some(lock_bytes.clone()))?;
            let root = bundle_root(entry, root.as_deref())?;
            let mut parents = Provenance::load(&log()?)?.parents_for(&root, &lineage);
            for text in parent {
                let parent = Parent::parse(text)?;
                if !parents.contains(&parent) {
                    parents.push(parent);
                }
            }
            let body = share_body(
                &lineage,
                &source.entry,
                &source.modules,
                &lock_bytes,
                json!({"name":name,"description":description,"hashtags":tag}),
                Offer {
                    channel: *channel,
                    brand: brand.as_deref(),
                },
                &parents,
            )?;
            let reply = index.call(&key, "publishPattern", &body).await?;
            Ok(json!({
                "status":"committed",
                "lineage":lineage,
                "bundle":body["bundle"],
                "parents":parents,
                "index":reply,
            }))
        }
        IndexCommand::Parents { dir } => {
            let dir = existing_dir(dir.as_deref().unwrap_or(Path::new(".")))?;
            let log = Provenance::load(&log()?)?;
            let fetches: Vec<_> = log.fetches.iter().filter(|f| f.dir == dir).collect();
            Ok(json!({"status":"found","dir":dir,"fetches":fetches}))
        }
    }
}

/// The directory provenance is recorded against: the bundle root, which
/// defaults to the entry's directory as `bundle` resolves it.
fn bundle_root(entry: &Path, root: Option<&Path>) -> Result<PathBuf> {
    Ok(match root {
        Some(root) => root.canonicalize()?,
        None => entry
            .canonicalize()?
            .parent()
            .ok_or("Missing entry directory")?
            .to_owned(),
    })
}

fn existing_dir(path: &Path) -> Result<PathBuf> {
    let dir = path.canonicalize()?;
    if !dir.is_dir() {
        return Err(usage("Expected a directory").into());
    }
    Ok(dir)
}

/// The enroll page takes a DID and a Google sign-in, and adds the key to the
/// signed-in person's member. Opening it is best effort.
async fn enroll(index: &Index, key: &SigningKey, open: bool) -> Result<Value> {
    let did = key.did().as_str();
    let url = format!("{}/enroll?did={did}", index.base);
    let status = index
        .get(&format!("/enrollmentStatus?did={did}"))
        .await
        .ok()
        .and_then(|reply| reply["enrolled"].as_bool());
    let mut reply = json!({"status":"identity","did":did,"url":url,"enrolled":status});
    if status != Some(true) {
        if open && std::io::stdout().is_terminal() && open_browser(&url) {
            reply["opened"] = json!(true);
        } else {
            eprintln!("Open {url} and sign in with Google to enroll this key.");
        }
    }
    Ok(reply)
}

fn open_browser(url: &str) -> bool {
    let program = if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    std::process::Command::new(program)
        .arg(url)
        .status()
        .is_ok_and(|s| s.success())
}

struct Fetched {
    reply: Value,
    lineage: Option<String>,
    number: u64,
    parent: Parent,
}

async fn fetch(index: &Index, key: &SigningKey, reference: &str) -> Result<Fetched> {
    let reply = index
        .call(
            key,
            "getPattern",
            &json!({"ref":reference,"includeSource":true}),
        )
        .await?;
    let lineage = reply["lineage"].as_str().map(str::to_owned);
    let number = reply["number"]
        .as_u64()
        .ok_or("The index named no version number")?;
    let pseudonym = reply["pseudonym"]
        .as_str()
        .filter(|p| !p.is_empty())
        .ok_or("The index named no pseudonym")?;
    Ok(Fetched {
        parent: Parent::of(pseudonym, number),
        reply,
        lineage,
        number,
    })
}

/// How a shared version is offered: its channel, and the brand an admin
/// shares it for.
pub struct Offer<'a> {
    pub channel: Option<Channel>,
    pub brand: Option<&'a str>,
}

/// The share request. Text files travel as text and other files as base64,
/// each exactly as hashed, so the index can recompute the PLAN-92 identity.
pub fn share_body(
    lineage: &str,
    entry: &str,
    sources: &BTreeMap<String, String>,
    lock: &[u8],
    meta: Value,
    offer: Offer<'_>,
    parents: &[Parent],
) -> Result<Value> {
    let invalid = |_| usage("Invalid source bundle");
    let identity = SourceManifest::from_sources(entry, sources, Some(lock))
        .and_then(|m| m.hash())
        .map_err(invalid)?;
    let mut modules = serde_json::Map::new();
    let mut assets = serde_json::Map::new();
    for (path, text) in sources {
        let bytes = source_bytes(path, text).map_err(invalid)?;
        match String::from_utf8(bytes) {
            Ok(text) => modules.insert(path.clone(), json!(text)),
            Err(e) => assets.insert(path.clone(), json!(STANDARD.encode(e.into_bytes()))),
        };
    }
    let mut program = json!({
        "entry":entry,
        "modules":modules,
        "lock":std::str::from_utf8(lock)?,
    });
    if !assets.is_empty() {
        program["assets"] = Value::Object(assets);
    }
    let mut meta = meta;
    if let Some(map) = meta.as_object_mut() {
        map.retain(|_, v| !v.is_null() && v != &json!([]));
    }
    let mut body = json!({
        "lineage":lineage,
        "bundle":hex::encode(identity.0),
        "program":program,
        "meta":meta,
        "parents":parents,
    });
    if let Some(channel) = offer.channel {
        body["channel"] = json!(match channel {
            Channel::Beta => "beta",
            Channel::Stable => "stable",
        });
    }
    if let Some(brand) = offer.brand {
        body["brand"] = json!(brand);
    }
    Ok(body)
}

/// A fetched bundle's files as exact bytes.
#[derive(Debug)]
struct Program {
    entry: String,
    files: BTreeMap<String, Vec<u8>>,
    lock: Option<Vec<u8>>,
}

impl Program {
    /// The program of a `getPattern` reply, refused when its files give a
    /// bundle identity other than the one the reply names. The identity
    /// covers the lock's hash, and the index returns the lock only to its
    /// owner, so the check needs the lock or the reply's `lockHash`; with
    /// neither, the files are taken as the index sent them.
    fn fetched(reply: &Value) -> Result<Self> {
        let program = Self::from_value(&reply["program"])?;
        let claimed = reply["bundle"]
            .as_str()
            .ok_or("The index named no bundle identity")?;
        let lock_hash = match (&program.lock, reply["lockHash"].as_str()) {
            (Some(lock), _) => Some(commonfabric_core_ir::bundle::content_hash(lock)),
            (None, Some(hash)) => Some(commonfabric_core_client::fixed(hash)?),
            (None, None) => return Ok(program),
        };
        let mut manifest = SourceManifest::from_files(&program.entry, &program.files, None)
            .map_err(|_| usage("Invalid file in fetched program"))?;
        manifest.lock_hash = lock_hash;
        let identity = manifest
            .hash()
            .map_err(|_| usage("Invalid file in fetched program"))?;
        if hex::encode(identity.0) != claimed {
            return Err(Failure(json!({
                "status":"fault",
                "message":"The fetched files do not match the bundle identity the index named",
            }))
            .into());
        }
        Ok(program)
    }

    /// The text files, as text.
    fn texts(&self) -> serde_json::Map<String, Value> {
        self.files
            .iter()
            .filter_map(|(path, bytes)| {
                Some((path.clone(), json!(std::str::from_utf8(bytes).ok()?)))
            })
            .collect()
    }

    /// The other files, as base64.
    fn assets(&self) -> serde_json::Map<String, Value> {
        self.files
            .iter()
            .filter(|(_, bytes)| std::str::from_utf8(bytes).is_err())
            .map(|(path, bytes)| (path.clone(), json!(STANDARD.encode(bytes))))
            .collect()
    }

    fn from_value(value: &Value) -> Result<Self> {
        let malformed =
            || Failure(json!({"status":"fault","message":"The index sent a malformed program"}));
        let entry = value["entry"].as_str().ok_or_else(malformed)?.to_owned();
        let mut files = BTreeMap::new();
        let modules = value["modules"].as_object().ok_or_else(malformed)?;
        if !modules.contains_key(&entry) {
            return Err(malformed().into());
        }
        for (path, text) in modules {
            files.insert(path.clone(), text.as_str().ok_or_else(malformed)?.into());
        }
        if let Some(assets) = value.get("assets") {
            for (path, data) in assets.as_object().ok_or_else(malformed)? {
                let bytes = STANDARD
                    .decode(data.as_str().ok_or_else(malformed)?)
                    .map_err(|_| malformed())?;
                if files.insert(path.clone(), bytes).is_some() {
                    return Err(malformed().into());
                }
            }
        }
        if !files.contains_key(&entry) || !files.keys().all(|p| valid_path(p)) {
            return Err(malformed().into());
        }
        let lock = match value.get("lock") {
            None | Some(Value::Null) => None,
            Some(lock) => Some(lock.as_str().ok_or_else(malformed)?.as_bytes().to_vec()),
        };
        Ok(Self { entry, files, lock })
    }

    /// Writes the files into a new or empty directory, without the lock:
    /// LIFE-57's copy, whose first save starts a new lineage.
    fn write_copy(&self, dir: &Path) -> Result<PathBuf> {
        fs::create_dir_all(dir)?;
        let dir = dir.canonicalize()?;
        if fs::read_dir(&dir)?.next().is_some() {
            return Err(usage("Take into a new or empty directory").into());
        }
        for (path, bytes) in &self.files {
            // A path that is not text is checked as the server would check it.
            source_text(path, bytes).map_err(|_| usage("Invalid file in fetched program"))?;
            let target = dir.join(path);
            fs::create_dir_all(target.parent().expect("a file path has a parent"))?;
            fs::write(target, bytes)?;
        }
        Ok(dir)
    }
}

/// One version a shared version came from, named as `PSEUDONYM@NUMBER`.
/// A lineage identifier alone does not name an entry: the index keys
/// entries by member and lineage.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Parent {
    #[serde(rename = "ref")]
    pub reference: String,
}

impl Parent {
    fn of(pseudonym: &str, number: u64) -> Self {
        Self {
            reference: format!("{pseudonym}@{number}"),
        }
    }

    fn parse(text: &str) -> Result<Self> {
        let (pseudonym, number) = text
            .rsplit_once('@')
            .and_then(|(p, n)| Some((p, n.parse::<u64>().ok()?)))
            .filter(|(p, _)| !p.is_empty())
            .ok_or_else(|| usage("Expected a parent as PSEUDONYM@NUMBER"))?;
        Ok(Self::of(pseudonym, number))
    }
}

#[derive(Debug, Deserialize, Serialize)]
struct Fetch {
    dir: PathBuf,
    #[serde(flatten)]
    parent: Parent,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    lineage: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    bundle: Option<String>,
    at: u64,
}

/// Every version fetched from the index, against the bundle directory the
/// fetch fed into. A remix has no lineage until its first save, so the
/// directory, not a lineage, is what the log is keyed by.
#[derive(Debug, Default, Deserialize, Serialize)]
struct Provenance {
    fetches: Vec<Fetch>,
}

impl Provenance {
    fn path(flag: Option<&Path>) -> Result<PathBuf> {
        flag.map(Path::to_owned)
            .or_else(|| {
                std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cf/index/provenance.json"))
            })
            .ok_or_else(|| usage("Specify --provenance").into())
    }

    fn load(path: &Path) -> Result<Self> {
        match fs::read(path) {
            Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e.into()),
        }
    }

    fn record(mut self, dir: &Path, fetched: &Fetched) -> Self {
        self.fetches
            .retain(|f| !(f.dir == dir && f.parent == fetched.parent));
        self.fetches.push(Fetch {
            dir: dir.to_owned(),
            parent: fetched.parent.clone(),
            lineage: fetched.lineage.clone(),
            bundle: fetched.reply["bundle"].as_str().map(Into::into),
            at: commonfabric_core_client::now(),
        });
        self
    }

    fn save(&self, path: &Path) -> Result<()> {
        let parent = path.parent().unwrap_or(Path::new("."));
        fs::create_dir_all(parent)?;
        let temp = tempfile::NamedTempFile::new_in(parent)?;
        serde_json::to_writer_pretty(temp.as_file(), self)?;
        temp.as_file().sync_all()?;
        temp.persist(path)?;
        Ok(())
    }

    /// The versions fetched for `dir`, excluding the shared lineage's own,
    /// which are its history rather than its parents.
    fn parents_for(&self, dir: &Path, lineage: &str) -> Vec<Parent> {
        let mut parents: Vec<Parent> = vec![];
        for fetch in self.fetches.iter().filter(|f| f.dir == dir) {
            if fetch.lineage.as_deref() != Some(lineage) && !parents.contains(&fetch.parent) {
                parents.push(fetch.parent.clone());
            }
        }
        parents
    }
}

/// The CF1 headers for one request, as `cf1-verify.ts` checks them.
pub fn cf1_headers(
    key: &SigningKey,
    method: &str,
    url: &Uri,
    body: &[u8],
    issued_at: u64,
) -> Result<Vec<(&'static str, String)>> {
    let did = key.did().as_str();
    let valid_until = issued_at + VALID_FOR_SECONDS;
    let body_sha256 = URL_SAFE_NO_PAD.encode(Sha256::digest(body));
    let base = [
        PROOF_DOMAIN.to_owned(),
        format!("method: {}", method.to_ascii_uppercase()),
        format!("authority: {}", authority(url)?),
        format!("path: {}", url.path_and_query().map_or("/", |p| p.as_str())),
        format!("user-did: {did}"),
        format!("issued-at: {issued_at}"),
        format!("valid-until: {valid_until}"),
        format!("proof-kind: {PROOF_KIND}"),
        format!("body-sha256: {body_sha256}"),
    ]
    .join("\n");
    // The index verifies an old-style proof: one signed in the context of
    // the signer's DID, with the public key ahead of the signature.
    let proof = key.try_sign_hybrid(base.as_bytes())?;
    Ok(vec![
        ("cf-user-did", did.to_owned()),
        ("cf-request-body-sha256", body_sha256),
        (
            "cf-request-auth",
            format!(
                "CF1 issued-at={issued_at}; valid-until={valid_until}; proof-did={}; proof-kind={PROOF_KIND}",
                did.replace(':', "%3A")
            ),
        ),
        ("cf-request-proof", URL_SAFE_NO_PAD.encode(proof)),
    ])
}

/// The URL's host as a WHATWG URL spells it: lowercase, without a default port.
fn authority(url: &Uri) -> Result<String> {
    let host = url
        .host()
        .ok_or_else(|| usage("Expected an index URL with a host"))?;
    let default = if url.scheme_str() == Some("https") {
        443
    } else {
        80
    };
    Ok(match url.port_u16() {
        Some(port) if port != default => format!("{host}:{port}"),
        _ => host.to_owned(),
    }
    .to_ascii_lowercase())
}

struct Index {
    base: String,
    tls: bool,
}

impl Index {
    fn new(base: &str) -> Result<Self> {
        let base = base.trim_end_matches('/').to_owned();
        let url: Uri = base.parse().map_err(|_| usage("Invalid index URL"))?;
        let tls = match url.scheme_str() {
            Some("https") => true,
            Some("http") if matches!(url.host(), Some("127.0.0.1" | "localhost" | "[::1]")) => {
                false
            }
            _ => return Err(usage("The index URL must be HTTPS, or HTTP on loopback").into()),
        };
        if url.query().is_some() {
            return Err(usage("Invalid index URL").into());
        }
        Ok(Self { base, tls })
    }

    async fn get(&self, path: &str) -> Result<Value> {
        let url: Uri = format!("{}{path}", self.base).parse()?;
        self.send(
            &url,
            Request::get(url.path_and_query().unwrap().as_str()),
            vec![],
        )
        .await
    }

    /// One signed POST of a JSON body to a named function.
    async fn call(&self, key: &SigningKey, function: &str, body: &Value) -> Result<Value> {
        let url: Uri = format!("{}/{function}", self.base).parse()?;
        let body = serde_json::to_vec(body)?;
        let now = commonfabric_core_client::now() / 1000;
        let mut request = Request::post(url.path_and_query().unwrap().as_str())
            .header("content-type", "application/json");
        for (name, value) in cf1_headers(key, "POST", &url, &body, now)? {
            request = request.header(name, value);
        }
        self.send(&url, request, body).await
    }

    /// One exchange, bounded so that a stalled index cannot hold a command.
    async fn send(
        &self,
        url: &Uri,
        request: hyper::http::request::Builder,
        body: Vec<u8>,
    ) -> Result<Value> {
        tokio::time::timeout(TIMEOUT, self.send_unbounded(url, request, body))
            .await
            .map_err(|_| {
                Failure(json!({"status":"fault","message":"The index did not answer in time"}))
            })?
    }

    async fn send_unbounded(
        &self,
        url: &Uri,
        request: hyper::http::request::Builder,
        body: Vec<u8>,
    ) -> Result<Value> {
        let authority = url.authority().ok_or("Missing index authority")?;
        let host = authority.host().trim_matches(['[', ']']).to_owned();
        let port = authority
            .port_u16()
            .unwrap_or(if self.tls { 443 } else { 80 });
        let request = request
            .header("host", authority.as_str())
            .header("connection", "close")
            .body(Full::new(Bytes::from(body)))?;
        let unreachable = |e: std::io::Error| {
            Failure(json!({"status":"fault","message":format!("Cannot reach the index: {e}")}))
        };
        let tcp = TcpStream::connect((host.as_str(), port))
            .await
            .map_err(unreachable)?;
        let response = if self.tls {
            let stream = connector()?
                .connect(ServerName::try_from(host)?, tcp)
                .await
                .map_err(unreachable)?;
            exchange(stream, request).await?
        } else {
            exchange(tcp, request).await?
        };
        let (status, bytes) = response;
        let reply: Value = serde_json::from_slice(&bytes)
            .unwrap_or_else(|_| json!(String::from_utf8_lossy(&bytes)));
        if (200..300).contains(&status) {
            return Ok(reply);
        }
        let class = match status {
            400 => "invalid",
            401 | 403 => "policy",
            404 => "not-found",
            409 => "guard",
            429 => "budget",
            _ => return Err(Failure(json!({"status":"fault","http":status,"index":reply})).into()),
        };
        Err(Failure(json!({"status":"refused","class":class,"http":status,"index":reply})).into())
    }
}

async fn exchange<S>(stream: S, request: Request<Full<Bytes>>) -> Result<(u16, Bytes)>
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
{
    let (mut sender, connection) = http1::handshake(TokioIo::new(stream)).await?;
    tokio::spawn(connection);
    let response = sender.send_request(request).await?;
    let status = response.status().as_u16();
    let bytes = Limited::new(response.into_body(), RESPONSE_BYTES)
        .collect()
        .await
        .map_err(|e| e.to_string())?
        .to_bytes();
    Ok((status, bytes))
}

fn connector() -> Result<TlsConnector> {
    let roots = RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    let config = ClientConfig::builder_with_provider(Arc::new(
        tokio_rustls::rustls::crypto::aws_lc_rs::default_provider(),
    ))
    .with_safe_default_protocol_versions()?
    .with_root_certificates(roots)
    .with_no_client_auth();
    Ok(TlsConnector::from(Arc::new(config)))
}

#[cfg(test)]
mod tests {
    use commonfabric_core_identity::verify_hybrid_signature;

    use super::*;

    fn key() -> SigningKey {
        SigningKey::from_seed(&[7; 32])
    }

    #[test]
    fn the_index_connection_offers_hybrid_post_quantum_key_exchange_first() {
        let connector = connector().unwrap();
        assert_eq!(
            connector.config().crypto_provider().kx_groups[0].name(),
            tokio_rustls::rustls::NamedGroup::X25519MLKEM768
        );
    }

    #[test]
    fn a_cf1_proof_signs_the_request_lines_the_index_rebuilds() {
        let key = key();
        let url: Uri = "https://Example.org:443/publishPattern".parse().unwrap();
        let body = br#"{"a":1}"#;
        let headers: BTreeMap<_, _> = cf1_headers(&key, "post", &url, body, 1_000)
            .unwrap()
            .into_iter()
            .collect();
        let did = key.did().as_str();
        assert_eq!(headers["cf-user-did"], did);
        assert_eq!(
            headers["cf-request-auth"],
            format!(
                "CF1 issued-at=1000; valid-until=1060; proof-did={}; proof-kind=mldsa65",
                did.replace(':', "%3A")
            )
        );
        let digest = URL_SAFE_NO_PAD.encode(Sha256::digest(body));
        assert_eq!(headers["cf-request-body-sha256"], digest);
        let base = format!(
            "common-toolshed-first-party-request-v1\nmethod: POST\nauthority: example.org\npath: /publishPattern\nuser-did: {did}\nissued-at: 1000\nvalid-until: 1060\nproof-kind: mldsa65\nbody-sha256: {digest}"
        );
        let proof = URL_SAFE_NO_PAD
            .decode(&headers["cf-request-proof"])
            .unwrap();
        verify_hybrid_signature(did, base.as_bytes(), &proof).unwrap();
    }

    #[test]
    fn a_relative_entry_records_provenance_against_its_directory() {
        // Tests run in the package directory.
        let here = std::env::current_dir().unwrap().canonicalize().unwrap();
        assert_eq!(bundle_root(Path::new("Cargo.toml"), None).unwrap(), here);
        assert_eq!(
            bundle_root(Path::new("src/main.rs"), None).unwrap(),
            here.join("src")
        );
        assert_eq!(
            bundle_root(Path::new("src/main.rs"), Some(Path::new("."))).unwrap(),
            here
        );
    }

    #[test]
    fn a_non_default_port_is_part_of_the_signed_authority() {
        let url: Uri = "http://127.0.0.1:5001/x".parse().unwrap();
        assert_eq!(authority(&url).unwrap(), "127.0.0.1:5001");
    }

    #[test]
    fn the_index_url_must_not_send_cleartext_off_host() {
        assert!(Index::new("http://example.org").is_err());
        assert!(Index::new("https://example.org/?k=v").is_err());
        assert!(Index::new("http://127.0.0.1:5001/").is_ok());
    }

    /// The PLAN-92 identity of a fixed bundle, as a vector for the index.
    #[test]
    fn a_share_carries_exact_files_and_the_bundle_identity() {
        let mut sources = BTreeMap::new();
        sources.insert("main.tsx".to_owned(), "export default 1;\n".to_owned());
        sources.insert(
            "img.png".to_owned(),
            source_text("img.png", &[0, 255, 1]).unwrap(),
        );
        let lock = br#"{"lineage":"ab"}"#;
        let parents = [Parent::of("quiet-fox", 2)];
        let body = share_body(
            "ab",
            "main.tsx",
            &sources,
            lock,
            json!({"description":"d","name":null,"hashtags":[]}),
            Offer {
                channel: Some(Channel::Beta),
                brand: Some("common-fabric"),
            },
            &parents,
        )
        .unwrap();
        assert_eq!(
            body["program"]["modules"]["main.tsx"],
            "export default 1;\n"
        );
        assert_eq!(
            body["program"]["assets"]["img.png"],
            STANDARD.encode([0, 255, 1])
        );
        assert_eq!(body["program"]["lock"], r#"{"lineage":"ab"}"#);
        assert_eq!(body["meta"], json!({"description":"d"}));
        assert_eq!(body["parents"], json!([{"ref":"quiet-fox@2"}]));
        assert_eq!(body["channel"], "beta");
        assert_eq!(body["brand"], "common-fabric");
        // Recomputed from the wire form, as the index would.
        let mut files = BTreeMap::new();
        files.insert("main.tsx".to_owned(), b"export default 1;\n".to_vec());
        files.insert("img.png".to_owned(), vec![0, 255, 1]);
        let manifest = SourceManifest::from_files("main.tsx", &files, Some(lock)).unwrap();
        assert_eq!(body["bundle"], hex::encode(manifest.hash().unwrap().0));
        assert_eq!(
            body["bundle"],
            "5f7635421910f3129e3c165ae321cf3bdf5fc3acd4cc5f0984bd6e9a48c49054"
        );
    }

    #[test]
    fn a_take_writes_a_copy_and_the_log_names_it_as_a_parent() {
        let temp = tempfile::tempdir().unwrap();
        let program = Program::from_value(&json!({
            "entry":"main.tsx",
            "modules":{"main.tsx":"export default 1;\n","lib/a.ts":"export {};"},
            "assets":{"img.png":STANDARD.encode([0, 255])},
            "lock":"{}",
        }))
        .unwrap();
        let dir = program.write_copy(&temp.path().join("copy")).unwrap();
        assert_eq!(fs::read(dir.join("img.png")).unwrap(), [0, 255]);
        assert_eq!(
            fs::read_to_string(dir.join("lib/a.ts")).unwrap(),
            "export {};"
        );
        assert!(!dir.join("pattern.lock").exists());
        assert!(program.write_copy(&dir).is_err());

        let log_path = temp.path().join("log/provenance.json");
        let fetched = |lineage: &str, number| Fetched {
            reply: json!({}),
            lineage: Some(lineage.into()),
            number,
            parent: Parent::of(&format!("p-{lineage}"), number),
        };
        Provenance::load(&log_path)
            .unwrap()
            .record(&dir, &fetched("aa", 3))
            .save(&log_path)
            .unwrap();
        Provenance::load(&log_path)
            .unwrap()
            .record(&dir, &fetched("bb", 1))
            .record(&dir, &fetched("aa", 3))
            .record(temp.path(), &fetched("cc", 1))
            .save(&log_path)
            .unwrap();
        let log = Provenance::load(&log_path).unwrap();
        assert_eq!(log.fetches.len(), 3);
        assert_eq!(
            log.parents_for(&dir, "new"),
            [Parent::of("p-bb", 1), Parent::of("p-aa", 3),]
        );
        // A lineage's own earlier versions are not its parents.
        assert_eq!(log.parents_for(&dir, "aa"), [Parent::of("p-bb", 1)]);
    }

    #[test]
    fn a_malformed_program_is_refused() {
        for program in [
            json!({"entry":"main.tsx","modules":{}}),
            json!({"entry":"main.tsx","modules":{"main.tsx":"", "../x.ts":""}}),
            json!({"entry":"main.tsx","modules":{"main.tsx":""},"assets":{"main.tsx":""}}),
            json!({"entry":"main.tsx","modules":{"main.tsx":""},"assets":["a"]}),
            json!({"entry":"main.tsx","modules":{"main.tsx":""},"lock":7}),
            json!({"entry":"a.png","modules":{"main.tsx":""},"assets":{"a.png":""}}),
        ] {
            assert!(Program::from_value(&program).is_err(), "{program}");
        }
    }

    #[test]
    fn a_fetched_program_must_match_the_bundle_identity_it_is_named_by() {
        let program = json!({
            "entry":"main.tsx",
            "modules":{"main.tsx":"export default 1;\n"},
            "assets":{"img.png":STANDARD.encode([0, 255, 1])},
            "lock":r#"{"lineage":"ab"}"#,
        });
        // The vector of the share test, rebuilt from the wire form.
        let bundle = "5f7635421910f3129e3c165ae321cf3bdf5fc3acd4cc5f0984bd6e9a48c49054";
        let fetched = Program::fetched(&json!({"bundle":bundle,"program":program})).unwrap();
        assert_eq!(
            fetched.texts(),
            *json!({"main.tsx":"export default 1;\n"})
                .as_object()
                .unwrap()
        );
        assert_eq!(
            fetched.assets(),
            *json!({"img.png":"AP8B"}).as_object().unwrap()
        );
        let mut altered = program.clone();
        altered["modules"]["main.tsx"] = json!("export default 2;\n");
        assert!(Program::fetched(&json!({"bundle":bundle,"program":altered})).is_err());
        assert!(Program::fetched(&json!({"program":program})).is_err());
        // Without the lock, the reply's lock hash stands in for it.
        let mut lockless = program.clone();
        lockless.as_object_mut().unwrap().remove("lock");
        let lock_hash = hex::encode(commonfabric_core_ir::bundle::content_hash(
            br#"{"lineage":"ab"}"#,
        ));
        Program::fetched(&json!({"bundle":bundle,"lockHash":lock_hash,"program":lockless}))
            .unwrap();
        let mut lockless_altered = altered.clone();
        lockless_altered.as_object_mut().unwrap().remove("lock");
        assert!(
            Program::fetched(
                &json!({"bundle":bundle,"lockHash":lock_hash,"program":lockless_altered})
            )
            .is_err()
        );
        // With neither, the files cannot be checked.
        Program::fetched(&json!({"bundle":bundle,"program":lockless})).unwrap();
    }

    #[test]
    fn parents_parse_from_pseudonym_and_number() {
        assert_eq!(Parent::parse("ab@3").unwrap(), Parent::of("ab", 3));
        assert!(Parent::parse("ab").is_err());
        assert!(Parent::parse("@3").is_err());
    }
}
