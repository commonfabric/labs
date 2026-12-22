//! Deployment provisioning and the loopback development session.

use std::{
    env, fs,
    io::Write,
    path::{Path, PathBuf},
    process::Command,
    sync::Arc,
    time::SystemTime,
};

use commonfabric_core_client::{Client, Credentials, Failure, Journal, Result, now, random, usage};
use commonfabric_core_identity::{Delegation as Link, MlDsa65Did};
use commonfabric_core_server::launch::{self, Options, Ready};
use serde_json::{Value, json};

use crate::{
    args::{Cli, Delegation, Dev, Init, Serve},
    install, keys, space,
};

const DAY: u64 = 86_400_000;
const DEV_MAX_FILE_BYTES: usize = 10 * 1024 * 1024;
const DEV_MAX_PENDING_FILE_BYTES: u64 = 50 * 1024 * 1024;
const DEV_UPLOAD_LIFETIME_MS: u64 = 300_000;
const DEV_FILE_RETENTION_MS: u64 = DAY;

/// Fills in each missing development upload limit independently while
/// preserving any explicitly configured value (including `0`).
fn apply_dev_upload_defaults(creation: &mut serde_json::Map<String, Value>) -> bool {
    let mut changed = false;
    for (key, default) in [
        ("max_file_bytes", json!(DEV_MAX_FILE_BYTES)),
        ("max_pending_file_bytes", json!(DEV_MAX_PENDING_FILE_BYTES)),
        ("upload_lifetime_ms", json!(DEV_UPLOAD_LIFETIME_MS)),
        ("file_retention_ms", json!(DEV_FILE_RETENTION_MS)),
    ] {
        if !creation.contains_key(key) {
            creation.insert(key.into(), default);
            changed = true;
        }
    }
    changed
}

/// Atomically replaces `path` via a mode-`0600` sibling temporary file so
/// policy and provider files can be updated without weakening
/// `keys::private`'s create-only guarantee for key material.
fn replace_private(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path
        .parent()
        .filter(|dir| !dir.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let mut builder = tempfile::Builder::new();
    builder.prefix(".replace.");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(fs::Permissions::from_mode(0o600));
    }
    let mut temp = builder.tempfile_in(parent)?;
    temp.write_all(bytes)?;
    temp.as_file().sync_all()?;
    temp.persist(path).map_err(|error| error.error)?;
    Ok(())
}

/// Ensures an existing `cf dev` deployment's creation policy has a default
/// quota and upload limits without clobbering explicit overrides (including `0`).
fn ensure_dev_policy(dir: &Path) -> Result<()> {
    let policy = dir.join("data/creation.json");
    if policy.is_file()
        && let Ok(mut creation) = serde_json::from_slice::<Value>(&fs::read(&policy)?)
        && let Some(map) = creation.as_object_mut()
    {
        let mut changed = false;
        if !map.contains_key("default") {
            map.insert("default".into(), json!(8));
            changed = true;
        }
        if apply_dev_upload_defaults(map) {
            changed = true;
        }
        if changed {
            replace_private(&policy, &serde_json::to_vec_pretty(&creation)?)?;
        }
    }
    Ok(())
}

/// Creates a deployment once without replacing an existing signer.
pub fn init(args: &Init, development: bool) -> Result<Value> {
    let dir = &args.dir;
    let config = dir.join("server.json");
    let seed = dir.join("deployment.seed");
    let data = dir.join("data");
    let policy = data.join("creation.json");
    if config.try_exists()? {
        if !seed.is_file() || !policy.is_file() {
            return Err("Existing deployment is incomplete. Restore the missing files.".into());
        }
        return Ok(json!({"status":"found","config":config}));
    }
    let mut creators = serde_json::Map::new();
    for key in &args.creator_key {
        let did = if key.starts_with("did:") {
            key.parse::<MlDsa65Did>()?.to_string()
        } else {
            keys::signer(Some(Path::new(key)))?.did().to_string()
        };
        creators.insert(did, json!(args.creator_limit));
    }
    let mut creation = json!({"creators":creators,"invitation_lifetime_ms":DAY});
    if let Some(limit) = args.any_creator_limit {
        creation["default"] = json!(limit);
    }
    if development {
        apply_dev_upload_defaults(creation.as_object_mut().expect("creation object"));
    }
    fs::create_dir_all(&data)?;
    if seed.try_exists()? || policy.try_exists()? || data.join("spaces").try_exists()? {
        return Err("Refusing to replace existing deployment files".into());
    }
    if development && !dir.join(".gitignore").try_exists()? {
        keys::private(&dir.join(".gitignore"), b"*\n")?;
    }
    let did = keys::generate(&seed)?;
    let mut settings = json!({
        "listen":args.listen, "data_dir":"data", "server":did,
        "signing_seed_file":"deployment.seed"
    });
    if development {
        // Room for two of the largest frames relayed to one session.
        settings["browser_host"] = json!({"max_unsent_bytes": 1 << 25, "max_channels": 16});
    }
    keys::private(&policy, &serde_json::to_vec_pretty(&creation)?)?;
    keys::private(&config, &serde_json::to_vec_pretty(&settings)?)?;
    Ok(json!({"status":"committed","config":config,"deployment":did}))
}

pub async fn serve(args: &Serve) -> Result<Value> {
    let file = args
        .config
        .clone()
        .unwrap_or_else(|| args.dir.join("server.json"));
    let options = Options {
        base: file.parent().unwrap_or(Path::new(".")).to_owned(),
        listen: args.listen,
        assets: args.assets.clone(),
        compile_mode: args
            .compile_mode
            .clone()
            .map(|mode| serde_json::from_value(mode.into()))
            .transpose()?,
        dev_origins: args.dev_origin.clone(),
        dev_reload: args.dev_reload,
    };
    launch::serve(file, options, None).await?;
    Ok(Value::Null)
}

/// Mirrors the browser build's watched trees. A directory timestamp also
/// captures file removal. Generated target trees are outside these inputs.
fn newer(path: &Path, stamp: SystemTime) -> Result<bool> {
    let info = path.symlink_metadata()?;
    if info.modified()? > stamp {
        return Ok(true);
    }
    if info.is_dir() {
        for child in path.read_dir()? {
            let child = child?;
            if child.file_name() != "node_modules" && newer(&child.path(), stamp)? {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Whether every file the manifest lists is present under both of its names.
fn complete(build: &Value, assets: &Path) -> bool {
    build["files"].as_array().is_some_and(|files| {
        !files.is_empty()
            && files.iter().all(|file| {
                let (Some(name), Some(path)) = (file["name"].as_str(), file["path"].as_str())
                else {
                    return false;
                };
                assets.join(name).is_file() && assets.join(path.trim_start_matches('/')).is_file()
            })
    })
}

fn stale(root: &Path, assets: &Path) -> Result<bool> {
    let manifest = assets.join("build-manifest.json");
    if !manifest.try_exists()? {
        return Ok(true);
    }
    let stamp = manifest.metadata()?.modified()?;
    let Ok(build) = serde_json::from_slice::<Value>(&fs::read(manifest)?) else {
        return Ok(true);
    };
    if !complete(&build, assets) {
        return Ok(true);
    }
    for input in [
        "runtime/client/src",
        "runtime/shell/src",
        "runtime/shell/scripts",
        "runtime/ui/src",
        "runtime/lib-shell/src",
        "base",
        "deno.jsonc",
        "deno.lock",
    ] {
        if newer(&root.join(input), stamp)? {
            return Ok(true);
        }
    }
    let core = root.join("runtime/core");
    for file in [
        "Cargo.toml",
        "Cargo.lock",
        "rust-toolchain.toml",
        "wasm/build-browser.sh",
        "wasm/layout.py",
        "abi/browser-codec.ts",
        "browser-support.json",
    ] {
        if newer(&core.join(file), stamp)? {
            return Ok(true);
        }
    }
    for package in [
        "abi", "exec", "ir", "kernel", "oplib", "store", "verify", "wasm",
    ] {
        let dir = core.join(package);
        if newer(&dir.join("src"), stamp)? || newer(&dir.join("Cargo.toml"), stamp)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Runs the same listener as serve. Dropping the startup handle on a setup
/// failure asks the accept loop to drain before the command returns.
pub async fn dev(cli: &Cli, args: &Dev) -> Result<Value> {
    let root = env::var_os("CF_LABS_ROOT")
        .map(PathBuf::from)
        .or_else(|| {
            env::current_dir()
                .ok()?
                .ancestors()
                .find(|p| p.join("runtime/core/cf/Cargo.toml").is_file())
                .map(Path::to_owned)
        })
        .ok_or_else(|| usage("Run dev from a labs checkout"))?;
    let assets = root.join("runtime/core/target/row-assets");
    if stale(&root, &assets)?
        && !Command::new("deno")
            .current_dir(&root)
            .args(["task", "row-assets"])
            .status()?
            .success()
    {
        return Err("Browser asset build failed".into());
    }
    let local = PathBuf::from(env::var_os("HOME").ok_or("Missing HOME")?).join(".cf");
    fs::create_dir_all(&local)?;
    let key = cli.key.clone().unwrap_or_else(|| local.join("dev.key"));
    if !key.try_exists()? {
        keys::generate(&key)?;
    }
    let dir = args.dir.clone().unwrap_or_else(|| root.join(".cf/dev"));
    let listen = ([127, 0, 0, 1], args.port).into();
    if !dir.join("server.json").try_exists()? {
        init(
            &Init {
                dir: dir.clone(),
                listen,
                creator_key: vec![key.to_str().ok_or("Invalid key path")?.into()],
                creator_limit: 8,
                any_creator_limit: Some(8),
            },
            true,
        )?;
    } else {
        ensure_dev_policy(&dir)?;
    }
    let entry = args
        .home_entry
        .clone()
        .unwrap_or_else(|| root.join("patterns/system/home/main.tsx"));
    let (send, recv) = tokio::sync::oneshot::channel();
    let server = tokio::spawn(launch::serve(
        dir.join("server.json"),
        Options {
            base: dir,
            listen: Some(listen),
            assets: Some(assets),
            dev_reload: true,
            ..Default::default()
        },
        Some(send),
    ));
    if let Ok(ready) = recv.await {
        if let Err(error) = setup(cli, args, &local, &key, &entry, &ready).await {
            let _ = ready.stop.send(());
            server.await??;
            return Err(error);
        }
        server.await??;
    } else {
        server.await??;
        return Err("Server stopped before startup".into());
    }
    Ok(Value::Null)
}

/// The entry a harness profile lists under `providers` to act on the home's
/// root as the delegated agent. It holds paths to the key and link, and
/// neither one's content. It allows only the tools that every target offers.
fn agent_provider(
    home: &str,
    deployment: &str,
    identity: &Path,
    link: &Path,
    local: &Path,
) -> Value {
    json!({
        "name": "fabric",
        "trust": "mediator",
        "mediator": "server",
        "required": true,
        "tools": ["fabric_describe", "fabric_read", "fabric_call"],
        "source": { "built_in": { "provider": "fabric", "settings": {
            "target": format!("{home}/~root"),
            "deployment": deployment,
            "identity": identity,
            "delegation": [link],
            "journal": local.join("agent-journal"),
        }}},
    })
}

/// Gives the key in `agent.key` a delegation for the longest lifetime that
/// the server accepts, and writes the provider entry that uses it. The
/// delegation that `agent.link` held until then is revoked. One that this
/// home cannot revoke is returned with the entry's path if it is still valid.
/// On a failure `agent.link` stays as it is, and the new delegation is revoked.
async fn agent(
    client: &mut Client,
    local: &Path,
    key: &Path,
    ready: &Ready,
) -> Result<(PathBuf, Option<Link>)> {
    let agent = local.join("agent.key");
    if !agent.try_exists()? {
        keys::generate(&agent)?;
    }
    let home = client.home_address()?.to_string();
    let link = local.join("agent.link");
    let earlier = held(&link)?.filter(|old| old.holds_at(now()));
    let (replaced, foreign) = match earlier {
        Some(old)
            if old.issuer == *client.principal()
                && old.server.as_ref() == Some(client.deployment()) =>
        {
            (Some(old), None)
        }
        other => (None, other),
    };
    let temp = tempfile::tempdir_in(local)?;
    let out = temp.path().join("agent.link");
    let issue = Delegation::Issue {
        home: home.clone(),
        delegate: keys::signer(Some(&agent))?.did().to_string(),
        acts_for: true,
        expires: Some(space::valid_from(now()) + ready.acts_for_ms),
        no_expiry: false,
        grant_scope: Some(json!({
            "spaces": [client.principal().as_str()], "further": false, "browse": true
        })),
        out: out.clone(),
    };
    let revoke = |link: &Link| Delegation::Revoke {
        home: home.clone(),
        id: hex::encode(link.id),
    };
    let renewed = async {
        change_delegation(client, &issue, key).await?;
        opens_session(&agent, &out, ready).await?;
        if let Some(old) = &replaced {
            change_delegation(client, &revoke(old), key).await?;
        }
        Ok(fs::rename(&out, &link)?)
    }
    .await;
    if let Err(error) = renewed {
        // The file is gone if the home refused to record the delegation.
        let Ok(Some(new)) = held(&out) else {
            return Err(error);
        };
        let Err(cause) = change_delegation(client, &revoke(&new), key).await else {
            return Err(error);
        };
        return Err(format!(
            "{error}\nThe new delegation {} is not revoked: {cause}\nRevoke it with \
             `cf delegation revoke`.",
            hex::encode(new.id)
        )
        .into());
    }
    let provider = local.join("agent-provider.json");
    let entry = agent_provider(&home, &ready.identity, &agent, &link, local);
    replace_private(&provider, &serde_json::to_vec_pretty(&entry)?)?;
    Ok((provider, foreign))
}

/// The delegation in the file `link`, or `None` if there is no such file.
fn held(link: &Path) -> Result<Option<Link>> {
    let bytes = match fs::read(link) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        bytes => bytes?,
    };
    let held = Link::decode(&bytes).map_err(|_| {
        usage(&format!(
            "{} holds no delegation that can be read, so the command cannot revoke it. Revoke \
             the agent's access with `cf delegation revoke`, then remove the file.",
            link.display()
        ))
    })?;
    Ok(Some(held))
}

async fn change_delegation(client: &mut Client, action: &Delegation, key: &Path) -> Result<()> {
    let result = space::delegate(client, random()?, action, &mut |_| Ok(false), Some(key)).await?;
    if result["status"] != "committed" {
        return Err(Failure(result).into());
    }
    Ok(())
}

/// Checks that the server lets the agent in. It records a delegation to a
/// revoked key, and refuses the key's sessions.
async fn opens_session(agent: &Path, link: &Path, ready: &Ready) -> Result<()> {
    let credentials = Credentials {
        signer: keys::signer(Some(agent))?,
        deployment: Some(ready.identity.parse()?),
        chain: vec![Link::decode(&fs::read(link)?)?],
        scope: None,
    };
    let journal = Journal(link.with_file_name("journal"));
    let server = format!("ws://{}", ready.address);
    match Client::connect(&server, Arc::new(credentials), journal, None).await {
        Err(error)
            if error
                .downcast_ref::<Failure>()
                .is_some_and(|failure| failure.0["reason"] == "authentication") =>
        {
            Err(format!(
                "The server refuses the agent's key {}, as it does after a revocation. \
                 Remove the file and run the command again to give the agent a new key.",
                agent.display()
            )
            .into())
        }
        result => result.map(drop),
    }
}

async fn setup(
    cli: &Cli,
    args: &Dev,
    local: &Path,
    key: &Path,
    entry: &Path,
    ready: &Ready,
) -> Result<()> {
    let credentials = Credentials {
        signer: keys::signer(Some(key))?,
        deployment: Some(ready.identity.parse()?),
        chain: vec![],
        scope: None,
    };
    let journal = cli
        .journal_dir
        .clone()
        .unwrap_or_else(|| local.join("journal"));
    let mut client = Client::connect(
        &format!("ws://{}", ready.address),
        Arc::new(credentials),
        Journal(journal),
        None,
    )
    .await?;
    let home = client.home_address()?.to_string();
    install::home(&mut client, Some(entry), None, args.home_entry.is_none()).await?;
    if args.agent {
        let (provider, foreign) = agent(&mut client, local, key, ready).await?;
        println!("Agent provider {}", provider.display());
        if let Some(old) = foreign {
            println!(
                "The agent's earlier delegation {} is not revoked. It stays valid on {} until \
                 it expires or you revoke it there.",
                hex::encode(old.id),
                old.server.as_ref().map_or("every server", |s| s.as_str())
            );
        }
    }
    println!("Open http://{}/", ready.address);
    println!("Sign in with {}", key.display());
    println!("Home {home}/~root");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use commonfabric_core_server::directory::CreationPolicy;
    use harness_records::{ProviderEntry, ProviderSource};

    fn sample_init(dir: PathBuf) -> Init {
        Init {
            dir,
            creator_key: vec![],
            creator_limit: 8,
            any_creator_limit: Some(8),
            listen: ([127, 0, 0, 1], 8090).into(),
        }
    }

    #[test]
    fn a_build_is_complete_when_every_listed_file_is_present() {
        let dir = tempfile::tempdir().unwrap();
        let names = ["core.wasm", "index.html", "main.js", "map.js", "worker.js"];
        fs::create_dir(dir.path().join("assets")).unwrap();
        for name in names {
            fs::write(dir.path().join(name), name).unwrap();
            fs::write(dir.path().join("assets").join(name), name).unwrap();
        }
        let files = names.map(|name| json!({"name":name,"path":format!("/assets/{name}")}));
        let build = json!({ "files": files });
        assert!(complete(&build, dir.path()));
        fs::remove_file(dir.path().join("assets/map.js")).unwrap();
        assert!(!complete(&build, dir.path()));
        assert!(!complete(&json!({"files":[]}), dir.path()));
    }

    /// The delegations that the home lists, each with whether it is revoked.
    async fn listed(client: &mut Client, key: &Path) -> Vec<(String, bool)> {
        let home = client.home_address().unwrap().to_string();
        let list = Delegation::List { home };
        let id = random().unwrap();
        let reply = space::delegate(client, id, &list, &mut |_| Ok(false), Some(key))
            .await
            .unwrap();
        let updates = reply["edits"].as_array().unwrap().iter();
        updates
            .filter(|edit| edit["op"] == "update")
            .map(|edit| {
                let fields = &edit["fields"];
                let id = fields["1"].as_str().unwrap().to_owned();
                (id, fields["4"].as_bool().unwrap())
            })
            .collect()
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn an_agent_holds_one_link_within_the_limit_of_the_server() {
        const LIMIT: u64 = 3_600_000;
        let [dir, local] = [(); 2].map(|()| tempfile::tempdir().unwrap());
        let (dir, local) = (dir.path(), local.path());
        let key = local.join("dev.key");
        keys::generate(&key).unwrap();
        let mut deployment = sample_init(dir.to_owned());
        deployment.creator_key = vec![key.to_str().unwrap().into()];
        init(&deployment, true).unwrap();
        let config = dir.join("server.json");
        let mut settings: Value = serde_json::from_slice(&fs::read(&config).unwrap()).unwrap();
        settings["acts_for_ms"] = json!(LIMIT);
        fs::write(&config, settings.to_string()).unwrap();
        let options = Options {
            base: dir.to_owned(),
            listen: Some(([127, 0, 0, 1], 0).into()),
            ..Default::default()
        };
        let (send, recv) = tokio::sync::oneshot::channel();
        let server = tokio::spawn(launch::serve(config, options, Some(send)));
        let ready = recv.await.unwrap();
        let credentials = Credentials {
            signer: keys::signer(Some(&key)).unwrap(),
            deployment: None,
            chain: vec![],
            scope: None,
        };
        let journal = Journal(local.join("journal"));
        let server_url = format!("ws://{}", ready.address);
        let mut client = Client::connect(&server_url, Arc::new(credentials), journal, None)
            .await
            .unwrap();
        client.create(true, None, random().unwrap()).await.unwrap();

        let path = local.join("agent.link");
        let held = || held(&path).unwrap().unwrap();
        agent(&mut client, local, &key, &ready).await.unwrap();
        let first = held();
        // The link is signed after its end is chosen, so it can be shorter.
        let lifetime = first.expires.unwrap() - first.not_before;
        assert!((LIMIT / 2..=LIMIT).contains(&lifetime), "{lifetime}");
        let (_, foreign) = agent(&mut client, local, &key, &ready).await.unwrap();
        assert!(foreign.is_none());
        let second = held();
        let mut links = listed(&mut client, &key).await;
        links.sort_by_key(|(_, revoked)| *revoked);
        assert_eq!(
            links,
            [
                (hex::encode(second.id), false),
                (hex::encode(first.id), true)
            ]
        );

        // The agent cannot reach the server at this address. The new link is
        // revoked, and the earlier one stays in use.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let closed = at(&ready, listener.local_addr().unwrap());
        drop(listener);
        let error = agent(&mut client, local, &key, &closed).await.err();
        let error = error.unwrap().to_string();
        assert!(!error.contains("not revoked"), "{error}");
        assert_eq!(held().id, second.id);
        let links = listed(&mut client, &key).await;
        assert_eq!(links.len(), 3);
        let valid: Vec<_> = links.iter().filter(|(_, revoked)| !revoked).collect();
        assert_eq!(valid, [&(hex::encode(second.id), false)]);

        let revoke = Delegation::Revoke {
            home: client.home_address().unwrap().to_string(),
            id: second.delegate.to_string(),
        };
        change_delegation(&mut client, &revoke, &key).await.unwrap();
        let error = agent(&mut client, local, &key, &ready).await.err();
        let error = error.unwrap().to_string();
        let agent_key = local.join("agent.key").display().to_string();
        assert!(error.contains(&agent_key), "{error}");
        assert!(!error.contains("not revoked"), "{error}");
        assert_eq!(held().id, second.id);

        // A link for another deployment stays valid there, and is reported.
        fs::remove_file(local.join("agent.key")).unwrap();
        let elsewhere = Link::issue(
            &keys::signer(Some(&key)).unwrap(),
            second.delegate.clone(),
            Some(second.delegate.clone()),
            second.kind,
            second.scope.clone(),
            first.not_before,
            first.expires,
        )
        .unwrap();
        fs::write(&path, elsewhere.encode().unwrap()).unwrap();
        let (_, foreign) = agent(&mut client, local, &key, &ready).await.unwrap();
        assert!(foreign == Some(elsewhere));
        fs::write(&path, b"no link").unwrap();
        let error = agent(&mut client, local, &key, &ready).await.err().unwrap();
        assert!(
            error.to_string().contains(path.to_str().unwrap()),
            "{error}"
        );
        assert_eq!(fs::read(&path).unwrap(), b"no link");

        // The server stops after it has recorded the new link, so nothing
        // can revoke that link.
        fs::remove_file(&path).unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let closing = at(&ready, listener.local_addr().unwrap());
        let stop = async {
            let _agent = listener.accept().await.unwrap();
            ready.stop.send(()).unwrap();
            server.await.unwrap().unwrap();
        };
        let (renewed, ()) = tokio::join!(agent(&mut client, local, &key, &closing), stop);
        let error = renewed.err().unwrap().to_string();
        let (_, rest) = error.split_once("The new delegation ").expect(&error);
        let (id, rest) = rest.split_once(' ').unwrap();
        assert_eq!(hex::decode(id).unwrap().len(), 16, "{error}");
        assert!(rest.starts_with("is not revoked"), "{error}");
        assert!(!path.exists());
    }

    /// The server of `ready` as an agent sees it that looks for it at `address`.
    fn at(ready: &Ready, address: std::net::SocketAddr) -> Ready {
        Ready {
            address,
            identity: ready.identity.clone(),
            acts_for_ms: ready.acts_for_ms,
            stop: tokio::sync::oneshot::channel().0,
        }
    }

    #[test]
    fn the_harness_accepts_the_agent_provider() {
        let local = Path::new("/home/ada/.cf");
        let value = agent_provider(
            "cf://127.0.0.1:8090/did:peer:3zQmHome",
            "did:peer:3zQmServer",
            &local.join("agent.key"),
            &local.join("agent.link"),
            local,
        );
        let entry: ProviderEntry = serde_json::from_value(value).unwrap();
        let ProviderSource::BuiltIn { provider, settings } = &entry.source else {
            panic!("Expected a built-in provider");
        };
        assert_eq!(provider, "fabric");
        assert!(harness_fabric::Fabric::new(settings).is_ok());
    }

    #[test]
    fn init_sets_upload_defaults_for_dev_only() {
        let dev_dir = tempfile::tempdir().unwrap();
        init(&sample_init(dev_dir.path().to_owned()), true).unwrap();
        let dev_policy: CreationPolicy =
            serde_json::from_slice(&fs::read(dev_dir.path().join("data/creation.json")).unwrap())
                .unwrap();
        assert_eq!(dev_policy.max_file_bytes, DEV_MAX_FILE_BYTES);
        assert_eq!(
            dev_policy.max_pending_file_bytes,
            DEV_MAX_PENDING_FILE_BYTES
        );
        assert_eq!(dev_policy.upload_lifetime_ms, DEV_UPLOAD_LIFETIME_MS);
        assert_eq!(dev_policy.file_retention_ms, DEV_FILE_RETENTION_MS);

        let prod_dir = tempfile::tempdir().unwrap();
        init(&sample_init(prod_dir.path().to_owned()), false).unwrap();
        let prod_policy: CreationPolicy =
            serde_json::from_slice(&fs::read(prod_dir.path().join("data/creation.json")).unwrap())
                .unwrap();
        assert_eq!(prod_policy.max_file_bytes, 0);
        assert_eq!(prod_policy.max_pending_file_bytes, 0);
        assert_eq!(prod_policy.upload_lifetime_ms, 0);
        assert_eq!(prod_policy.file_retention_ms, 0);
    }

    #[test]
    fn dev_upload_defaults_fill_missing_keys_and_preserve_overrides() {
        let mut disabled = json!({"default": 8, "max_file_bytes": 0});
        assert!(apply_dev_upload_defaults(disabled.as_object_mut().unwrap()));
        assert_eq!(disabled["max_file_bytes"], json!(0));
        assert_eq!(
            disabled["max_pending_file_bytes"],
            json!(DEV_MAX_PENDING_FILE_BYTES)
        );
        assert_eq!(
            disabled["upload_lifetime_ms"],
            json!(DEV_UPLOAD_LIFETIME_MS)
        );
        assert_eq!(disabled["file_retention_ms"], json!(DEV_FILE_RETENTION_MS));
        assert!(!apply_dev_upload_defaults(
            disabled.as_object_mut().unwrap()
        ));

        let mut partial = json!({"default": 8, "max_file_bytes": 2048});
        assert!(apply_dev_upload_defaults(partial.as_object_mut().unwrap()));
        assert_eq!(partial["max_file_bytes"], json!(2048));
        assert_eq!(
            partial["max_pending_file_bytes"],
            json!(DEV_MAX_PENDING_FILE_BYTES)
        );
        assert_eq!(partial["upload_lifetime_ms"], json!(DEV_UPLOAD_LIFETIME_MS));
        assert_eq!(partial["file_retention_ms"], json!(DEV_FILE_RETENTION_MS));
        assert!(!apply_dev_upload_defaults(partial.as_object_mut().unwrap()));

        let mut legacy = json!({"default": 8, "creators": {}});
        assert!(apply_dev_upload_defaults(legacy.as_object_mut().unwrap()));
        assert_eq!(legacy["max_file_bytes"], json!(DEV_MAX_FILE_BYTES));
        assert_eq!(legacy["upload_lifetime_ms"], json!(DEV_UPLOAD_LIFETIME_MS));
    }

    #[test]
    fn ensure_dev_policy_replaces_existing_policy_across_consecutive_starts() {
        // Matches `cf init <dir> --any-creator-limit 8` followed by two `cf dev` starts.
        let dir = tempfile::tempdir().unwrap();
        init(&sample_init(dir.path().to_owned()), false).unwrap();
        let policy_path = dir.path().join("data/creation.json");
        ensure_dev_policy(dir.path()).unwrap();
        ensure_dev_policy(dir.path()).unwrap();
        let policy: Value = serde_json::from_slice(&fs::read(&policy_path).unwrap()).unwrap();
        assert_eq!(policy["default"], json!(8));
        assert_eq!(policy["max_file_bytes"], json!(DEV_MAX_FILE_BYTES));
        assert_eq!(
            policy["max_pending_file_bytes"],
            json!(DEV_MAX_PENDING_FILE_BYTES)
        );
        assert_eq!(policy["upload_lifetime_ms"], json!(DEV_UPLOAD_LIFETIME_MS));
        assert_eq!(policy["file_retention_ms"], json!(DEV_FILE_RETENTION_MS));

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&policy_path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }

        // Old policy with explicit zero and custom overrides: fills only missing keys
        // and stays idempotent across two consecutive starts.
        let custom = tempfile::tempdir().unwrap();
        fs::create_dir_all(custom.path().join("data")).unwrap();
        let custom_policy = custom.path().join("data/creation.json");
        fs::write(
            &custom_policy,
            serde_json::to_vec_pretty(&json!({
                "default": 12,
                "creators": {"did:example:alice": 4},
                "max_file_bytes": 0,
                "upload_lifetime_ms": 60_000,
            }))
            .unwrap(),
        )
        .unwrap();
        ensure_dev_policy(custom.path()).unwrap();
        ensure_dev_policy(custom.path()).unwrap();
        let updated: Value = serde_json::from_slice(&fs::read(&custom_policy).unwrap()).unwrap();
        assert_eq!(updated["default"], json!(12));
        assert_eq!(updated["creators"], json!({"did:example:alice": 4}));
        assert_eq!(updated["max_file_bytes"], json!(0));
        assert_eq!(updated["upload_lifetime_ms"], json!(60_000));
        assert_eq!(
            updated["max_pending_file_bytes"],
            json!(DEV_MAX_PENDING_FILE_BYTES)
        );
        assert_eq!(updated["file_retention_ms"], json!(DEV_FILE_RETENTION_MS));

        // Legacy policy missing `default` and upload keys gets all of them filled.
        let legacy = tempfile::tempdir().unwrap();
        fs::create_dir_all(legacy.path().join("data")).unwrap();
        let legacy_policy = legacy.path().join("data/creation.json");
        fs::write(
            &legacy_policy,
            serde_json::to_vec_pretty(&json!({"creators": {"did:example:bob": 2}})).unwrap(),
        )
        .unwrap();
        ensure_dev_policy(legacy.path()).unwrap();
        ensure_dev_policy(legacy.path()).unwrap();
        let migrated: Value = serde_json::from_slice(&fs::read(&legacy_policy).unwrap()).unwrap();
        assert_eq!(migrated["default"], json!(8));
        assert_eq!(migrated["creators"], json!({"did:example:bob": 2}));
        assert_eq!(migrated["max_file_bytes"], json!(DEV_MAX_FILE_BYTES));
        assert_eq!(
            migrated["max_pending_file_bytes"],
            json!(DEV_MAX_PENDING_FILE_BYTES)
        );
        assert_eq!(
            migrated["upload_lifetime_ms"],
            json!(DEV_UPLOAD_LIFETIME_MS)
        );
        assert_eq!(migrated["file_retention_ms"], json!(DEV_FILE_RETENTION_MS));
    }
}
