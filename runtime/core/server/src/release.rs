//! Assemble a compiled host and verify its immutable startup inputs.

use std::{
    collections::BTreeMap,
    env, fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
};

use crate::static_asset::Asset;
use axum::body::Bytes;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

type Error = Box<dyn std::error::Error>;
type Files = BTreeMap<String, (&'static str, Bytes)>;
pub(crate) type Assets = BTreeMap<String, Asset>;

const MANIFEST: &str = "release.json";
const BINARY: &str = "commonfabric-row-server";
const CATALOG: &str = "demo-catalog.json";
const CHECKLIST: &str = "fixtures/checklist.tsx";
const TRACKER: &str = "implementation.html";
const SHELL: &str = "index.html";
const WASM: &str = "core.wasm";
const LAZY_WASM: &[(&str, &str)] = &[("search", "search.wasm"), ("text", "text.wasm")];
const FORMAT: u32 = 3;

const CLIENT_FILES: &[(&str, &str)] = &[
    ("app.js", "text/javascript"),
    ("src/shared-chat.js", "text/javascript"),
    ("src/render/template.js", "text/javascript"),
    ("src/render/presentation.js", "text/javascript"),
    ("src/render/attachments.js", "text/javascript"),
    ("src/render/installed.js", "text/javascript"),
    ("src/streams/effect.js", "text/javascript"),
    ("src/bindings/text-field.js", "text/javascript"),
    ("style.css", "text/css"),
    ("wasm-worker.js", "text/javascript"),
];
const GENERATED: &[(&str, &[u8])] = &[
    (
        "src/bindings/cf-button.js",
        include_bytes!(concat!(env!("OUT_DIR"), "/row-cf-button.js")),
    ),
    (
        "src/bindings/cf-checkbox.js",
        include_bytes!(concat!(env!("OUT_DIR"), "/row-cf-checkbox.js")),
    ),
    (
        "src/bindings/cf-input.js",
        include_bytes!(concat!(env!("OUT_DIR"), "/row-cf-input.js")),
    ),
    (
        "src/address.js",
        include_bytes!(concat!(env!("OUT_DIR"), "/row-address.js")),
    ),
];

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    format: u32,
    version: String,
    files: BTreeMap<String, String>,
}

fn checksum(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn optimized_wasm(raw: &Path) -> Result<Vec<u8>, Error> {
    const OPTIMIZER_SCRIPT: &[u8] = include_bytes!("../../optimize-wasm.sh");
    const OPTIMIZER_LOCK: &[u8] = include_bytes!("../../wasm-optimizer/package-lock.json");
    let optimized = raw.with_extension("optimized.wasm");
    let stamp = optimized.with_extension("wasm.sha256");
    let read = || -> Result<Vec<u8>, Error> {
        let bytes = fs::read(optimized)?;
        let identity = fs::read_to_string(stamp)?;
        let source = fs::read(raw)?;
        if bytes == source {
            return Err("Release WebAssembly is the raw Cargo module".into());
        }
        let hashes = [
            checksum(OPTIMIZER_SCRIPT),
            checksum(OPTIMIZER_LOCK),
            checksum(&source),
            checksum(&bytes),
        ];
        if !identity.lines().eq(hashes.iter()) {
            return Err("Optimized WebAssembly build identity differs".into());
        }
        Ok(bytes)
    };
    read().map_err(|error| {
        format!("Run bash optimize-wasm.sh to qualify WebAssembly: {error}").into()
    })
}

fn checked_wasm_gzip(bytes: &[u8]) -> Result<Vec<u8>, Error> {
    let mut gzip = Command::new("gzip")
        .args(["-n", "-9", "-c"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    let mut stdin = gzip.stdin.take().ok_or("Cannot open gzip stream")?;
    let encoded = thread::scope(|scope| -> std::io::Result<_> {
        let write = scope.spawn(move || stdin.write_all(bytes));
        let encoded = gzip.wait_with_output();
        write.join().expect("gzip input writer")?;
        encoded
    })?;
    let ceiling: usize = include_str!("../../wasm-size-ceiling.txt").trim().parse()?;
    if !encoded.status.success() || encoded.stdout.len() > ceiling {
        return Err(format!("Compiled host WebAssembly gzip exceeds the {ceiling}-byte ceiling or failed to compress").into());
    }
    Ok(encoded.stdout)
}

struct Release {
    root: PathBuf,
    manifest: Manifest,
}

pub(crate) struct Inputs(Option<Release>);

impl Inputs {
    pub(crate) fn from_env() -> Result<Self, Error> {
        let Some(root) = env::var_os("CF_ROW_RELEASE").map(PathBuf::from) else {
            return Ok(Self(None));
        };
        if env::var_os("CF_ROW_CATALOG").is_some() {
            return Err("CF_ROW_CATALOG cannot override a pinned release catalog".into());
        }
        let root = root.canonicalize()?;
        let manifest: Manifest = serde_json::from_slice(&fs::read(root.join(MANIFEST))?)?;
        if manifest.format != FORMAT || manifest.version != env!("CARGO_PKG_VERSION") {
            return Err("Incompatible compiled host release version".into());
        }
        let compressed = CLIENT_FILES
            .iter()
            .map(|(file, _)| *file)
            .chain(GENERATED.iter().map(|(file, _)| *file))
            .chain([WASM])
            .chain(LAZY_WASM.iter().map(|(_, file)| *file));
        let expected = compressed
            .flat_map(|file| [file.to_owned(), format!("{file}.gz")])
            .chain([BINARY, CATALOG, CHECKLIST, SHELL].map(str::to_owned))
            .collect::<std::collections::BTreeSet<_>>();
        if !manifest.files.keys().eq(expected.iter()) {
            return Err("Unexpected compiled host release inventory".into());
        }
        let executable = env::current_exe()?.canonicalize()?;
        if executable != root.join(BINARY) {
            return Err("Run the executable inside the compiled host release directory".into());
        }
        let inputs = Self(Some(Release { root, manifest }));
        inputs.verify(BINARY, &fs::read(executable)?)?;
        Ok(inputs)
    }

    fn verify(&self, file: &str, bytes: &[u8]) -> Result<(), Error> {
        if let Some(Release { manifest, .. }) = &self.0
            && manifest.files.get(file) != Some(&checksum(bytes))
        {
            return Err(format!("Compiled host release checksum mismatch: {file}").into());
        }
        Ok(())
    }

    fn core() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..")
    }

    fn client() -> PathBuf {
        Self::core().join("../row-client")
    }

    fn read_file(
        &self,
        file: &str,
        development: impl FnOnce() -> PathBuf,
    ) -> Result<Vec<u8>, Error> {
        let path = self
            .0
            .as_ref()
            .map_or_else(development, |release| release.root.join(file));
        let bytes = fs::read(&path).map_err(|error| {
            format!("Cannot read compiled host file {}: {error}", path.display())
        })?;
        self.verify(file, &bytes)?;
        Ok(bytes)
    }

    pub(crate) fn catalog_path(&self) -> PathBuf {
        self.0.as_ref().map_or_else(
            || {
                env::var_os("CF_ROW_CATALOG")
                    .map(PathBuf::from)
                    .unwrap_or_else(|| PathBuf::from(env!("OUT_DIR")).join(CATALOG))
            },
            |release| release.root.join(CATALOG),
        )
    }

    pub(crate) fn catalog(&self) -> Result<Vec<u8>, Error> {
        self.read_file(CATALOG, || self.catalog_path())
    }

    pub(crate) fn checklist_source(&self) -> Result<String, Error> {
        let bytes = self.read_file(CHECKLIST, || {
            Self::core().join("../../row-patterns/samples/checklist.tsx")
        })?;
        Ok(String::from_utf8(bytes)?)
    }

    pub(crate) fn tracker(&self) -> Result<PathBuf, Error> {
        if let Some(path) = env::var_os("CF_ROW_IMPLEMENTATION").map(PathBuf::from) {
            if !path.is_absolute() {
                return Err("CF_ROW_IMPLEMENTATION requires an absolute file path".into());
            }
            return Ok(path);
        }
        Ok(self
            .0
            .as_ref()
            .map_or_else(Self::client, |release| release.root.clone())
            .join(TRACKER))
    }

    fn payload(&self, packaging: bool) -> Result<Files, Error> {
        let mut files = BTreeMap::new();
        for (file, mime) in CLIENT_FILES {
            files.insert(
                (*file).into(),
                (
                    *mime,
                    self.read_file(file, || {
                        if *file == "style.css" {
                            PathBuf::from(env!("OUT_DIR")).join(file)
                        } else {
                            Self::client().join(file)
                        }
                    })?
                    .into(),
                ),
            );
        }
        for (file, bytes) in GENERATED {
            let bytes = if self.0.is_some() {
                self.read_file(file, PathBuf::new)?.into()
            } else {
                Bytes::from_static(bytes)
            };
            files.insert((*file).into(), ("text/javascript", bytes));
        }
        let wasm = if self.0.is_some() {
            self.read_file(WASM, PathBuf::new)?
        } else {
            let raw = Self::core()
                .join("target/wasm32-unknown-unknown/wasm-release/commonfabric_core_wasm.wasm");
            if packaging {
                optimized_wasm(&raw)?
            } else {
                optimized_wasm(&raw).or_else(|_| fs::read(raw))?
            }
        };
        if !wasm.starts_with(b"\0asm\x01\0\0\0") {
            return Err("Invalid compiled host WebAssembly module".into());
        }
        files.insert(WASM.into(), ("application/wasm", wasm.into()));
        for (target, file) in LAZY_WASM {
            let path = Self::core().join(format!(
                "target/{target}/wasm32-unknown-unknown/wasm-release/commonfabric_core_wasm.wasm"
            ));
            if self.0.is_some() || packaging || path.exists() {
                let wasm = self.read_file(file, || path)?;
                if !wasm.starts_with(b"\0asm\x01\0\0\0") {
                    return Err(format!("Invalid compiled host WebAssembly module: {file}").into());
                }
                files.insert((*file).into(), ("application/wasm", wasm.into()));
            }
        }
        let shell = self.read_file(SHELL, || Self::client().join(SHELL))?;
        files.insert(SHELL.into(), ("text/html; charset=utf-8", shell.into()));
        Ok(files)
    }

    pub(crate) fn assets(&self, render: impl FnOnce(&str) -> String) -> Result<Assets, Error> {
        let mut files = self.payload(false)?;
        let (mime, shell) = files.remove(SHELL).ok_or("Missing browser shell")?;
        let mut assets = Assets::new();
        for (file, (mime, body)) in files {
            let gzip = if self.0.is_some() {
                Some(self.read_file(&format!("{file}.gz"), PathBuf::new)?.into())
            } else {
                None
            };
            assets.insert(format!("/{file}"), Asset { mime, body, gzip });
        }
        assets.insert(
            "/".into(),
            Asset {
                mime,
                body: render(std::str::from_utf8(&shell)?).into(),
                gzip: None,
            },
        );
        Ok(assets)
    }

    pub(crate) fn package(&self, destination: &Path) -> Result<(), Error> {
        if self.0.is_some() {
            return Err("Package the release from the build checkout".into());
        }
        let payload = self.payload(true)?;
        let wasm_gzip =
            checked_wasm_gzip(&payload.get(WASM).ok_or("Missing WebAssembly module")?.1)?;
        let catalog = self.catalog()?;
        let checklist = self.checklist_source()?;
        let tracker = fs::read(self.tracker()?)?;
        let executable = env::current_exe()?;
        fs::create_dir(destination)?;
        let mut manifest = Manifest {
            format: FORMAT,
            version: env!("CARGO_PKG_VERSION").into(),
            files: BTreeMap::new(),
        };
        fs::copy(executable, destination.join(BINARY))?;
        manifest.files.insert(
            BINARY.into(),
            checksum(&fs::read(destination.join(BINARY))?),
        );
        for (file, bytes) in payload
            .iter()
            .map(|(file, (_, bytes))| (file.as_str(), bytes.as_ref()))
            .chain([
                (CATALOG, catalog.as_slice()),
                (CHECKLIST, checklist.as_bytes()),
            ])
        {
            let path = destination.join(file);
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::write(&path, bytes)?;
            if file == WASM {
                let name = format!("{file}.gz");
                fs::write(destination.join(&name), &wasm_gzip)?;
                manifest.files.insert(name, checksum(&wasm_gzip));
            } else if file != SHELL && payload.contains_key(file) {
                // Match the compressor and flags used by the Wasm size gate.
                let encoded = Command::new("gzip")
                    .args(["-n", "-9", "-c", "--"])
                    .arg(&path)
                    .output()?;
                if !encoded.status.success() {
                    return Err(format!("Cannot gzip compiled host file {file}").into());
                }
                let name = format!("{file}.gz");
                fs::write(destination.join(&name), &encoded.stdout)?;
                manifest.files.insert(name, checksum(&encoded.stdout));
            }
            manifest.files.insert(file.into(), checksum(bytes));
        }
        fs::write(destination.join(TRACKER), tracker)?;
        let manifest = serde_json::to_vec_pretty(&manifest)?;
        let release_id = checksum(&manifest);
        fs::write(destination.join(MANIFEST), manifest)?;
        println!("Compiled host release {release_id}");
        Ok(())
    }
}
