//! Local key material stays out of command arguments, logs and output. The
//! one exception is `cf recovery-phrase`, whose answer is the 24 words a
//! person writes down; they are read back only from standard input.

use std::{
    fs,
    io::{Read, Write},
    path::Path,
    sync::Arc,
};

use commonfabric_core_client::{Credentials, Result, fixed, random, usage};
use commonfabric_core_identity::{
    Covered, Delegation, MlDsa65Did, Role, Scope, SigningKey, recovery_phrase_from_seed,
    seed_from_recovery_phrase,
};
use serde_json::{Value, json};
use zeroize::Zeroizing;

use crate::args::Cli;

pub fn private(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut options = fs::OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    Ok(())
}

pub fn generate(path: &Path) -> Result<String> {
    let seed = random()?;
    private(path, &seed)?;
    Ok(SigningKey::from_seed(&seed).did().to_string())
}

/// The seed of the selected key: the file's 32 bytes or 64 hex digits, or
/// `CF_SEED` when no file is named.
fn seed(path: Option<&Path>) -> Result<Zeroizing<[u8; 32]>> {
    let mut seed = Zeroizing::new([0; 32]);
    if let Some(file) = path {
        let bytes = Zeroizing::new(fs::read(file)?);
        if bytes.len() == 32 {
            seed.copy_from_slice(&bytes);
        } else {
            *seed = fixed(std::str::from_utf8(&bytes)?.trim())?;
        }
    } else {
        let text = Zeroizing::new(
            std::env::var("CF_SEED").map_err(|_| usage("Set --key, CF_KEY_FILE or CF_SEED"))?,
        );
        *seed = fixed(&text)?;
    }
    Ok(seed)
}

pub fn signer(path: Option<&Path>) -> Result<SigningKey> {
    Ok(SigningKey::from_seed(&*seed(path)?))
}

/// The selected key's DID and the 24 words that restore it. The words go to
/// standard output only, as the command's answer.
pub fn recovery_phrase(path: Option<&Path>) -> Result<Value> {
    let seed = seed(path)?;
    let phrase = recovery_phrase_from_seed(&seed);
    Ok(json!({
        "status": "identity",
        "did": SigningKey::from_seed(&seed).did().as_str(),
        "phrase": phrase.as_str(),
    }))
}

/// Longest standard input a restore reads: 24 of the longest words, with
/// room for any whitespace a person pastes around them.
const PHRASE_INPUT_LIMIT: u64 = 4096;

/// Writes, as a new private file at `path`, the key that the recovery phrase
/// on `input` encodes, and returns its DID. The phrase is read from standard
/// input so that it never appears in a process list or a shell's history.
pub fn restore(path: &Path, input: impl Read) -> Result<String> {
    let mut text = Zeroizing::new(String::new());
    input
        .take(PHRASE_INPUT_LIMIT + 1)
        .read_to_string(&mut text)?;
    if text.len() as u64 > PHRASE_INPUT_LIMIT {
        return Err(usage("The recovery phrase input is longer than any phrase").into());
    }
    let seed = seed_from_recovery_phrase(&text).map_err(|error| usage(&error.to_string()))?;
    private(path, seed.as_slice())?;
    Ok(SigningKey::from_seed(&seed).did().to_string())
}

pub fn credentials(cli: &Cli) -> Result<Arc<Credentials>> {
    Ok(Arc::new(Credentials {
        signer: signer(cli.key.as_deref())?,
        deployment: cli.deployment.as_deref().map(str::parse).transpose()?,
        chain: cli
            .delegation
            .iter()
            .map(|path| Ok(Delegation::decode(&fs::read(path)?)?))
            .collect::<Result<_>>()?,
        scope: cli.scope.as_ref().map(scope).transpose()?,
    }))
}

fn dids(value: &Value) -> Result<Vec<MlDsa65Did>> {
    let mut list = value
        .as_array()
        .ok_or_else(|| usage("Expected a list of DIDs"))?
        .iter()
        .map(|v| Ok(v.as_str().ok_or_else(|| usage("Expected DID"))?.parse()?))
        .collect::<Result<Vec<_>>>()?;
    list.sort();
    list.dedup();
    Ok(list)
}

pub fn scope(json: &Value) -> Result<Scope> {
    let mut scope = Scope::ALL;
    for (key, value) in json
        .as_object()
        .ok_or_else(|| usage("Expected scope object"))?
    {
        match key.as_str() {
            "spaces" => scope.spaces = Covered::Only(dids(value)?),
            "reads" => scope.reads = Some(dids(value)?),
            "further" => {
                scope.further = value.as_bool().ok_or_else(|| usage("Expected boolean"))?
            }
            "role" => {
                scope.role = match value.as_str() {
                    Some("reader") => Role::Reader,
                    Some("writer") => Role::Writer,
                    Some("owner") => Role::Owner,
                    Some("sender") => Role::Sender,
                    _ => return Err(usage("Unknown role").into()),
                }
            }
            "verbs" => {
                let mut verbs = serde_json::from_value::<Vec<(String, String)>>(value.clone())
                    .map_err(|_| usage("Expected lineage and verb pairs"))?
                    .into_iter()
                    .map(|(lineage, verb)| Ok((fixed(&lineage)?, verb)))
                    .collect::<Result<Vec<_>>>()?;
                verbs.sort();
                verbs.dedup();
                scope.verbs = Covered::Only(verbs);
            }
            _ => return Err(usage("Unknown scope key").into()),
        }
    }
    scope.encode()?;
    Ok(scope)
}
