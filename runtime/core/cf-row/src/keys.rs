//! Local key material stays out of command arguments and output.

use std::{fs, io::Write, path::Path, sync::Arc};

use commonfabric_core_client::{Credentials, Result, fixed, random, usage};
use commonfabric_core_identity::{Covered, Delegation, MlDsa65Did, Role, Scope, SigningKey};
use serde_json::Value;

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

pub fn signer(path: Option<&Path>) -> Result<SigningKey> {
    let seed = if let Some(file) = path {
        let bytes = fs::read(file)?;
        if bytes.len() == 32 {
            bytes.try_into().expect("32 bytes")
        } else {
            fixed(std::str::from_utf8(&bytes)?.trim())?
        }
    } else {
        fixed(
            &std::env::var("CF_ROW_SEED")
                .map_err(|_| usage("Set --key, CF_ROW_KEY_FILE or CF_ROW_SEED"))?,
        )?
    };
    Ok(SigningKey::from_seed(&seed))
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
