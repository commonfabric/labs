//! Conditional saves and first-run installation over the signed client session.

use std::{fs, io::Write, path::Path};

use commonfabric_core_client::releases::RootPurpose;
use commonfabric_core_client::{
    Address, Client, Condition, Entity, Failure, Result, Save, SourceBundle, at, fixed, random,
    usage,
};
use commonfabric_core_compiler::{
    CompileRequest, CompileResponse, LockMode, PlanLock, compile_in_process,
};
use commonfabric_core_ir::plan::decode_executable;
use commonfabric_core_server::exec_core::collection_refusal;
use notify::{RecursiveMode, Watcher};
use serde_json::{Value, json};

use crate::{
    address,
    args::{Cli, Command, Install},
    bundle::bundle,
    event_id,
    revisions::{self, Target},
};

fn read_lock(path: Option<&Path>) -> Result<Option<Vec<u8>>> {
    match path.map(fs::read).transpose() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        result => Ok(result?),
    }
}

fn parse_lock(bytes: &[u8]) -> Result<PlanLock> {
    Ok(PlanLock::parse(std::str::from_utf8(bytes)?).map_err(|_| usage("Invalid pattern lock"))?)
}

/// Replaces the file whole, so a partial write leaves the prior text intact.
pub fn write_file(path: &Path, text: &str) -> Result<()> {
    let mut temp = tempfile::NamedTempFile::new_in(path.parent().unwrap_or(Path::new(".")))?;
    temp.write_all(text.as_bytes())?;
    temp.as_file().sync_all()?;
    temp.persist(path)?;
    Ok(())
}

/// The server identifies compatibility failures by diagnostic rule. A
/// compiler message can quote the same words for an unrelated error.
fn describe_refusal(reply: &mut Value, json_only: bool) {
    let status = reply["status"].as_str();
    let class = reply["class"].as_str();
    let rule = reply["diagnostics"][0]["rule"].as_str();
    let message = match (status, class, rule) {
        (Some("rejected"), Some("invalid"), Some("upgrade" | "migration-required")) => {
            reply["class"] = json!("incompatible");
            "Incompatible upgrade. The installed source is unchanged."
        }
        (Some("refused"), Some("guard"), _) if reply["unanswered"].is_string() => {
            "Revision mismatch. An earlier try of this save got no answer, and the server can no \
             longer say what became of it. The installed source can be yours: compare it with your files. \
             `cf lineages` and `cf source` show it."
        }
        (Some("refused"), Some("guard"), _) if reply["revision"].is_u64() => {
            "Revision mismatch. The installed source is unchanged."
        }
        (Some("refused"), Some("guard"), _) => {
            "Source guard failed. The installed source is unchanged."
        }
        _ => return,
    };
    reply["message"] = json!(message);
    if !json_only {
        eprintln!("{message}");
    }
}

/// The error of a save. One without an answer says how to find out more.
fn unanswered(error: Box<dyn std::error::Error + Send + Sync>) -> Failure {
    let mut reply = crate::failure(error);
    // The same command gets no other answer once the session has lost its rights.
    let closing = reply["status"] == "closing" && reply["reason"] != "authority";
    if reply["status"] == "unreachable" || closing {
        let message = reply["message"]
            .as_str()
            .unwrap_or("The server closed the session");
        reply["message"] = json!(format!(
            "{message}. The save can still have been installed. Repeat the same command to get its \
             result."
        ));
    }
    Failure(reply)
}

/// The local refusal of a save whose source has no recorded revision. The
/// present revision is left out, because naming it would invite a save over
/// source that nobody has read.
fn unknown_revision(json_only: bool) -> Value {
    let message = "No record of the revision this source was read at. The installed source is \
        unchanged. Compare your source with the installed one, which `cf lineages` and `cf source` \
        show, then pass --revision with the revision that `cf source` printed.";
    if !json_only {
        eprintln!("{message}");
    }
    json!({"status":"refused","class":"guard","message":message})
}

/// Without `--first` or `--revision`, a save is conditional on the revision
/// recorded beside the lock (LIFE-64). Each watched save pins the revision
/// returned by the last committed save.
pub async fn save(client: &mut Client, cli: &Cli, args: &Install) -> Result<Value> {
    let check = matches!(cli.command, Command::Check(_));
    if check && args.watch {
        return Err(usage("Only save accepts --watch").into());
    }
    let space = address(&args.space)?;
    let path = args.lock.as_deref();
    let mut lock = read_lock(path)?;
    if (check || args.revision.is_some() || !args.rename.is_empty() || !args.retire.is_empty())
        && path.is_some()
        && lock.is_none()
    {
        return Err(usage("Missing input lock").into());
    }
    let mut revision = args.revision;
    if !args.first
        && revision.is_none()
        && let Some(path) = path
        && let Some(bytes) = &lock
    {
        let lineage = parse_lock(bytes)?.lineage;
        revision = revisions::read(path, &Target::new(&space, cli.branch, &lineage)?)?;
        if revision.is_none()
            && client
                .installed_lineage(&space, fixed(&lineage)?)
                .await?
                .is_some()
        {
            return Ok(unknown_revision(args.json));
        }
    }
    let (tx, mut events) = tokio::sync::mpsc::unbounded_channel();
    let _watcher = if args.watch {
        let entry = args.entry.canonicalize()?;
        let root = args
            .root
            .as_deref()
            .unwrap_or(entry.parent().ok_or("Missing entry parent")?);
        let mut watcher =
            notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
                if event.as_ref().map_or(true, |e| {
                    !e.kind.is_access()
                        && (e.need_rescan()
                            || e.paths
                                .iter()
                                .any(|p| p.extension().is_some_and(|s| s == "ts" || s == "tsx")))
                }) {
                    let _ = tx.send(event);
                }
            })?;
        watcher.watch(&root.canonicalize()?, RecursiveMode::Recursive)?;
        Some(watcher)
    } else {
        None
    };
    let mut previous = None;
    loop {
        let source = match bundle(&args.entry, args.root.as_deref(), lock.clone()) {
            Ok(source) => Some(source),
            Err(e) if args.watch => {
                eprintln!("{e}");
                None
            }
            Err(e) => return Err(e),
        };
        if let Some(bundle) = source
            && previous.as_ref() != Some(&bundle.modules)
        {
            if args.watch {
                previous = Some(bundle.modules.clone());
            }
            let save = Save {
                condition: revision.map_or(Condition::First, Condition::Revision),
                edits: args.rename.iter().chain(&args.retire).cloned().collect(),
                update_lock: lock.is_some() && (args.update_lock || args.watch),
                bundle,
                check,
                event_id: event_id(cli)?,
            };
            // A caller that names the event decides itself what to send again.
            let mut result = if cli.event_id.is_some() || check || revision.is_none() {
                crate::source::save(client, &space, save).await?
            } else {
                let result = crate::source::save_again(client, &space, save).await;
                result.map_err(unanswered)?
            };
            describe_refusal(&mut result, args.json);
            if result["status"] == "committed" && !check && (path.is_some() || args.watch) {
                let text = result["lock"].as_str().ok_or("Missing committed lock")?;
                let saved = result["revision"]
                    .as_u64()
                    .ok_or("Missing committed revision")?;
                if let Some(path) = path {
                    write_file(path, text)?;
                    let lineage = parse_lock(text.as_bytes())?.lineage;
                    revisions::write(path, Target::new(&space, cli.branch, &lineage)?, saved)?;
                }
                lock = Some(text.as_bytes().to_vec());
                revision = Some(saved);
            }
            if !args.watch || !matches!(result["status"].as_str(), Some("committed" | "rejected")) {
                return Ok(result);
            }
            println!("{result}");
            std::io::stdout().flush()?;
        }
        // FSEvents can coalesce or drop a source edit. Recheck the reachable
        // modules after a quiet interval. Unchanged bundles never submit.
        #[cfg(target_os = "macos")]
        let event =
            match tokio::time::timeout(std::time::Duration::from_secs(2), events.recv()).await {
                Ok(event) => event,
                Err(_) => continue,
            };
        #[cfg(not(target_os = "macos"))]
        let event = events.recv().await;
        event.ok_or("File watcher stopped")??;
    }
}

async fn resolve(client: &mut Client, target: &Address) -> Result<Option<Value>> {
    match client.resolve(target).await {
        Ok(v) => Ok(Some(v)),
        Err(e)
            if e.downcast_ref::<Failure>()
                .is_some_and(|f| f.0["status"] == "not-found") =>
        {
            Ok(None)
        }
        Err(e) => Err(e),
    }
}

fn committed(reply: Value) -> Result<Value> {
    if reply["status"] != "committed" {
        return Err(Failure(reply).into());
    }
    Ok(reply)
}

/// Whether the server's lock is the one in `text`. Two builds can write one
/// lock in different ways, so the locks are compared and not their texts.
fn same_lock(server: &Value, text: &str) -> Result<bool> {
    let server = server.as_str().ok_or("Missing lock from the server")?;
    let server = PlanLock::parse(server).map_err(|_| "Cannot read the server's lock")?;
    Ok(server == parse_lock(text.as_bytes())?)
}

/// Whether an installed plan was compiled from this source under this lock.
/// Two builds of the compiler can give one source two plans, so a plan that
/// differs from the one this program compiles does not show other source.
async fn installed_from(
    client: &mut Client,
    base: &Address,
    hash: [u8; 32],
    source: &SourceBundle,
    lock: &str,
) -> Result<bool> {
    let installed = client.source(base, hash).await?;
    Ok(installed["entry"] == source.entry
        && installed["modules"] == json!(source.modules)
        && same_lock(&installed["lock"], lock)?)
}

/// Returns the same instance on a repeat and resumes after a committed
/// genesis or save. An existing root is never replaced by setup.
pub async fn home(
    client: &mut Client,
    entry: Option<&Path>,
    path: Option<&Path>,
    discover: bool,
) -> Result<Value> {
    use commonfabric_core_client::releases::{Mode, Settings};
    use commonfabric_core_server::directory::system::{HOME_ROOT, PROPOSALS, PROPOSALS_SOURCE};

    let lock = read_lock(path)?;
    let source = match entry {
        Some(path) => bundle(path, None, lock),
        None => Ok(SourceBundle {
            entry: HOME_ROOT.request.entry.clone(),
            modules: HOME_ROOT.request.modules.clone(),
            lock,
        }),
    };
    let advertised = if discover {
        client.default_root(RootPurpose::Home)?
    } else {
        None
    };
    let bundled = HOME_ROOT.plan.header.lineage.0;
    let expected = advertised.as_ref().map_or(bundled, |root| root.lineage);
    let system = discover
        && (advertised.is_some() || client.system_source("home_root", bundled).is_some())
        && source.as_ref().is_ok_and(|b| {
            b.entry == HOME_ROOT.request.entry && b.modules == HOME_ROOT.request.modules
        })
        && source
            .as_ref()
            .ok()
            .and_then(|b| b.lock.as_deref())
            .map(parse_lock)
            .transpose()?
            .is_none_or(|lock| lock.lineage == hex::encode(expected));
    let default = advertised.as_ref().filter(|_| system);
    let mut home = home_root(client, source, path, system, default).await?;
    let system = system && home["lineage"] == hex::encode(expected);
    let base = client.home_address()?;
    let lock = &PROPOSALS.compiled.updated_lock;
    let lineage = fixed(&lock.lineage)?;
    let text = lock.to_json().map_err(|_| "Invalid proposals lock")?;
    let bundle = SourceBundle {
        entry: "main.tsx".into(),
        modules: [("main.tsx".into(), PROPOSALS_SOURCE.into())].into(),
        lock: Some(text.as_bytes().to_vec()),
    };
    if let Some((hash, _)) = client.installed_lineage(&base, lineage).await? {
        if hash != PROPOSALS.hash().0
            && !(system && client.system_source("proposals", lineage).is_some())
            && !installed_from(client, &base, hash, &bundle, &text).await?
        {
            return Err("Installed proposals pattern differs from the bundled source".into());
        }
    } else {
        let saved = committed(
            client
                .send_save(
                    &base,
                    Save {
                        bundle,
                        condition: Condition::First,
                        check: false,
                        edits: vec![],
                        update_lock: false,
                        event_id: random()?,
                    },
                )
                .await?,
        )?;
        if !same_lock(&saved["lock"], &text)? {
            return Err("Server and bundled proposals locks disagree".into());
        }
    }
    home["proposals"] = if let Some(row) = client.catalog_row(&base, "instances", lineage).await? {
        let instance = fixed(row["1"].as_str().ok_or("Missing proposals instance")?)?;
        json!(at(&base, Entity::Row(instance), vec![])?.to_string())
    } else {
        let owner = lock.principal_input("owner").ok_or("Missing owner")?;
        let bindings = json!({owner.to_string():client.principal().as_str()});
        let args = json!({"lineage":lock.lineage,"bindings":bindings,"root":false});
        let verb = at(&base, Entity::SpaceInstance, vec!["instantiate".into()])?;
        committed(
            client
                .call(&verb, args, random()?, &mut |_| Ok(false))
                .await?,
        )?["instance"]
            .clone()
    };
    if system {
        let settings = Settings {
            mode: Mode::Auto,
            hold_ms: 0,
            keeps_source: true,
        };
        let local = client.system_source("home_root", expected);
        let proposals = client.system_source("proposals", lineage);
        for source in [default.or(local.as_ref()), proposals.as_ref()]
            .into_iter()
            .flatten()
        {
            let id = source.lineage;
            if client.catalog_row(&base, "follows", id).await?.is_none() {
                eprintln!("{}", crate::releases::disclosure(Some(source), settings));
                committed(
                    client
                        .follow_releases(&base, Some(source), settings, random()?)
                        .await?,
                )?;
            }
        }
    }
    Ok(home)
}

/// A fresh installation follows the publication in the signed description.
/// A resumed installation keeps the release and follow chosen by its owner.
async fn install_default(
    client: &mut Client,
    base: &Address,
    source: &commonfabric_core_client::releases::Source,
    path: Option<&Path>,
) -> Result<Value> {
    use commonfabric_core_client::releases::{Apply, Mode, Settings};
    let lineage = source.lineage;
    if let Some((hash, _)) = client.installed_lineage(base, lineage).await? {
        if !client.published_plan(source, hash).await? {
            return Err("Installed root differs from the advertised publication".into());
        }
    } else {
        let release = client.initial_release(&source.address, lineage).await?;
        if release["publisher"] != source.publisher.as_str() {
            return Err("Unexpected root publisher".into());
        }
        let number = release["number"]
            .as_u64()
            .ok_or("No initial root release")?;
        let mut settings = Settings {
            mode: Mode::Review,
            hold_ms: 0,
            keeps_source: true,
        };
        let fresh = client
            .catalog_row(base, "follows", lineage)
            .await?
            .is_none();
        if fresh {
            committed(
                client
                    .follow_releases(base, Some(source), settings, random()?)
                    .await?,
            )?;
        } else if !client.follows_source(base, source).await? {
            return Err("Home setup needs its advertised release. The owner changed or withdrew the follow.".into());
        }
        committed(
            client
                .apply(base, lineage, Apply::Release(number), random()?)
                .await?,
        )?;
        if fresh {
            settings.mode = Mode::Auto;
            eprintln!("{}", crate::releases::disclosure(Some(source), settings));
            committed(
                client
                    .follow_releases(base, Some(source), settings, random()?)
                    .await?,
            )?;
        }
    }
    if let Some(path) = path {
        let (hash, _) = client
            .installed_lineage(base, lineage)
            .await?
            .ok_or("Missing Home plan")?;
        let source = client.source(base, hash).await?;
        write_file(path, source["lock"].as_str().ok_or("Missing Home lock")?)?;
    }
    let verb = at(base, Entity::SpaceInstance, vec!["instantiate".into()])?;
    let args = default_arguments(lineage, RootPurpose::Home);
    let result = committed(
        client
            .call(&verb, args, random()?, &mut |_| Ok(false))
            .await?,
    )?;
    Ok(
        json!({"status":"committed","address":base.to_string(),"instance":result["instance"],"lineage":hex::encode(lineage)}),
    )
}

pub(crate) fn default_arguments(lineage: [u8; 32], purpose: RootPurpose) -> Value {
    json!({"lineage":hex::encode(lineage),"bindings":{},"root":true,"purpose":purpose as u32})
}

async fn home_root(
    client: &mut Client,
    source: Result<SourceBundle>,
    path: Option<&Path>,
    system: bool,
    default: Option<&commonfabric_core_client::releases::Source>,
) -> Result<Value> {
    let base = client.home_address()?;
    let root = at(&base, Entity::Root, vec![])?;
    let exists = resolve(client, &base).await?.is_some();
    if exists && let Some(found) = resolve(client, &root).await? {
        if let Some(path) = path
            && !path.try_exists()?
        {
            let source = client
                .source(
                    &base,
                    fixed(
                        found["target"]["plan_hash"]
                            .as_str()
                            .ok_or("Missing root hash")?,
                    )?,
                )
                .await?;
            write_file(
                path,
                source["lock"].as_str().ok_or("Missing installed lock")?,
            )?;
        }
        return Ok(
            json!({"status":"found","address":base.to_string(),"instance":found["address"],"lineage":found["target"]["lineage"]}),
        );
    }
    // The owner catalog remains available when the root cannot execute.
    if exists && system {
        let lineage = default.map_or_else(
            || {
                commonfabric_core_server::directory::system::HOME_ROOT
                    .plan
                    .header
                    .lineage
                    .0
            },
            |root| root.lineage,
        );
        if let Some(row) = client.root_instance(&base, lineage).await? {
            if let Some(path) = path
                && !path.try_exists()?
            {
                let (hash, _) = client
                    .installed_lineage(&base, lineage)
                    .await?
                    .ok_or("Missing Home plan")?;
                let source = client.source(&base, hash).await?;
                write_file(
                    path,
                    source["lock"].as_str().ok_or("Missing installed lock")?,
                )?;
            }
            let instance = fixed(row["1"].as_str().ok_or("Missing Home instance")?)?;
            return Ok(
                json!({"status":"found","address":base.to_string(),"instance":at(&base, Entity::Row(instance), vec![])?.to_string(),"lineage":hex::encode(lineage)}),
            );
        }
    }
    if let Some(publication) = default {
        if !exists {
            committed(
                client
                    .create(true, Some(publication.lineage), random()?)
                    .await?,
            )?;
        }
        return install_default(client, &base, publication, path).await;
    }
    let mut source = source?;
    let lock = source.lock.as_deref().map(parse_lock).transpose()?;
    let request = CompileRequest {
        entry: source.entry.clone(),
        modules: source.modules.clone(),
        edits: Default::default(),
        lock_mode: if lock.is_some() {
            LockMode::Check
        } else if system {
            LockMode::InitWithLineage(
                commonfabric_core_server::directory::system::HOME_ROOT
                    .plan
                    .header
                    .lineage
                    .0,
            )
        } else {
            LockMode::Init
        },
        lock,
        limits: Default::default(),
    };
    let plan = match compile_in_process(&request) {
        CompileResponse::Analyzed {
            executable: Some(plan),
            ..
        } => plan,
        CompileResponse::Rejected(errors) => {
            return Err(Failure(json!({"status":"rejected","diagnostics":errors})).into());
        }
        _ => return Err(usage("Expected a root pattern").into()),
    };
    let lock = &plan.updated_lock;
    let lineage = fixed(&lock.lineage)?;
    let text = lock.to_json().map_err(|_| "Invalid compiler lock")?;
    let executable = decode_executable(&plan.plan_bytes).map_err(|_| "Invalid compiled plan")?;
    if let Some(reason) = collection_refusal(&executable, lock) {
        return Err(usage(&reason).into());
    }
    if !exists {
        committed(client.create(true, Some(lineage), random()?).await?)?;
    }
    let mut revision = None;
    if let Some((hash, _)) = client.installed_lineage(&base, lineage).await? {
        if hash != plan.plan_hash && !installed_from(client, &base, hash, &source, &text).await? {
            return Err("Installed root differs from the local source".into());
        }
    } else {
        source.lock = Some(text.as_bytes().to_vec());
        let saved = committed(
            crate::source::save(
                client,
                &base,
                Save {
                    bundle: source,
                    condition: Condition::First,
                    check: false,
                    edits: vec![],
                    update_lock: false,
                    event_id: random()?,
                },
            )
            .await?,
        )?;
        // The server runs the plan that its own compiler made. The lock holds
        // the identities that this setup and the file at `path` use.
        if !same_lock(&saved["lock"], &text)? {
            return Err("Server and local locks disagree".into());
        }
        revision = saved["revision"].as_u64();
    }
    if let Some(path) = path {
        write_file(path, &text)?;
        // A plan installed earlier can come from source that differs from
        // this in comments, so only a save made here is recorded.
        if let Some(revision) = revision {
            revisions::write(path, Target::new(&base, None, &lock.lineage)?, revision)?;
        }
    }
    // A custom Home or a deployment that advertises only lineages
    // receives the caller's explicit bindings.
    let mut initial = serde_json::Map::new();
    let profile_lineage = commonfabric_core_server::directory::system::PROFILE_ROOT
        .plan
        .header
        .lineage
        .0;
    if client
        .system_source("profile_root", profile_lineage)
        .is_some()
        && let Some(&input_id) = lock.exports.active.get("input:entry#Home.profileRoot")
    {
        initial.insert(input_id.to_string(), json!(hex::encode(profile_lineage)));
    }
    let bindings =
        crate::source::instance_bindings(client, &base, lineage, Value::Object(initial), true)
            .await?;
    // An explicit empty seed asks the server to materialize the authenticated
    // principal bindings. The pattern supplies its own collection defaults.
    let args = json!({
        "lineage": lock.lineage,
        "bindings": bindings,
        "root": true,
        "initial": hex::encode(b"[]"),
    });
    let verb = at(&base, Entity::SpaceInstance, vec!["instantiate".into()])?;
    let result = committed(
        client
            .call(&verb, args, random()?, &mut |_| Ok(false))
            .await?,
    )?;
    Ok(
        json!({"status":"committed","address":base.to_string(),"instance":result["instance"],"lineage":lock.lineage}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lock_is_the_same_however_it_is_written() {
        let lock = &commonfabric_core_server::directory::system::PROPOSALS
            .compiled
            .updated_lock;
        let text = lock.to_json().unwrap();
        let compact = json!(serde_json::to_string(lock).unwrap());
        assert_ne!(compact, text);
        assert!(same_lock(&compact, &text).unwrap());
        assert!(same_lock(&json!(text), &text).unwrap());

        let mut other = lock.clone();
        other.lineage = "11".repeat(32);
        assert!(!same_lock(&json!(other.to_json().unwrap()), &text).unwrap());
        // A lock that cannot be read is not one that differs.
        assert!(same_lock(&json!("{}"), &text).is_err());
        assert!(same_lock(&Value::Null, &text).is_err());
    }
}
