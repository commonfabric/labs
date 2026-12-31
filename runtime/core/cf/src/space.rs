//! Command-specific arguments for the reserved space interface.

use commonfabric_core_client::{
    Address, Client, Confirmation, Entity, Id, Result, at, fixed, now, random, usage,
};
use commonfabric_core_identity::{
    Delegation as Link, Kind, Revocation, Scope, Target, parse_mldsa65_did,
};
use commonfabric_core_server::lifecycle::chain::DEFAULT_LIFETIME_MS;
use serde_json::{Value, json};

use crate::{
    address,
    args::{Cli, Command, Delegation as Action, RuntimeUpdates as Setting},
    event_id, keys,
};

fn export(space: &str, name: &str) -> Result<Address> {
    let base = address(space)?;
    if base.entity().is_some() || base.space().is_none() {
        return Err(usage("Expected space address").into());
    }
    at(&base, Entity::SpaceInstance, vec![name.into()])
}

fn digest(did: &str) -> Result<String> {
    Ok(hex::encode(
        parse_mldsa65_did(did).map_err(|_| usage("Invalid DID"))?,
    ))
}

fn subject(did: &str) -> Result<String> {
    if did == "everyone" {
        Ok(String::new())
    } else {
        digest(did)
    }
}

fn row(space: &str, entity: &str) -> Result<String> {
    if let Ok(bytes) = fixed::<32>(entity) {
        return Ok(hex::encode(bytes));
    }
    let a = address(entity)?;
    let base = address(space)?;
    if let Some(Entity::Row(id)) = a.entity()
        && a.authority() == base.authority()
        && a.space() == base.space()
        && a.tokens().is_empty()
    {
        return Ok(hex::encode(id));
    }
    Err(usage("Expected canonical entity address in this space or hex ID").into())
}

/// When a link issued at `issued` becomes valid. The minute before it admits
/// a server whose clock is behind, and it counts toward the link's lifetime.
pub(crate) fn valid_from(issued: u64) -> u64 {
    issued.saturating_sub(60_000) / 1000 * 1000
}

pub(crate) async fn delegate(
    client: &mut Client,
    event: Id,
    action: &Action,
    review: Confirmation<'_>,
    key: Option<&std::path::Path>,
) -> Result<Value> {
    let home = match action {
        Action::Issue { home, .. } | Action::List { home } | Action::Revoke { home, .. } => home,
    };
    if address(home)?.space() != Some(client.principal().as_str()) {
        return Err(usage("Expected the principal's home space").into());
    }
    if matches!(action, Action::List { .. }) {
        return client
            .read(&export(home, "delegations")?, Default::default())
            .await;
    }
    let root = keys::signer(key)?;
    if root.did() != client.principal() {
        return Err(usage("Expected issuer's root key").into());
    }
    let mut lifetime = None;
    let (name, arguments) = match action {
        Action::Issue {
            delegate,
            acts_for,
            expires,
            no_expiry,
            grant_scope,
            out,
            ..
        } => {
            let scope = grant_scope
                .as_ref()
                .map(keys::scope)
                .transpose()?
                .unwrap_or(Scope::ALL);
            let kind = if *acts_for {
                Kind::ActsFor
            } else {
                Kind::Represents
            };
            let delegate = delegate.parse()?;
            if *no_expiry && &delegate == root.did() {
                return Err(usage("Profile control requires a distinct person's DID").into());
            }
            // The home writer checks uses at the server's one-second event time.
            let issued = now();
            let expires =
                expires.or_else(|| acts_for.then(|| valid_from(issued) + DEFAULT_LIFETIME_MS));
            if expires.is_none() && (!no_expiry || kind != Kind::Represents || scope != Scope::ALL)
            {
                return Err(usage("Only a full profile control statement may omit expiry").into());
            }
            if expires.is_some_and(|end| end <= issued) {
                return Err(usage("Expected a future expiry").into());
            }
            // A home that does not exist records nothing, so no link is
            // signed for it.
            client.resolve(&address(home)?).await?;
            let link = Link::issue(
                &root,
                delegate,
                (!no_expiry).then(|| client.deployment().clone()),
                kind,
                scope,
                valid_from(issued),
                expires,
            )?;
            lifetime = expires.map(|end| end - link.not_before);
            let bytes = link.encode()?;
            keys::private(out, &bytes)?;
            eprintln!(
                "Signed delegation {} saved locally. Recording it in the home space.",
                hex::encode(link.id)
            );
            (
                "record-delegation",
                json!({"delegation":hex::encode(bytes)}),
            )
        }
        Action::Revoke { id, .. } => {
            let target = if let Ok(did) = id.parse() {
                Target::Delegate(did)
            } else {
                Target::Id(fixed(id)?)
            };
            let proof = Revocation::sign(&root, root.did().clone(), target)?;
            (
                "revoke-delegation",
                json!({"revocation":hex::encode(proof.encode()?)}),
            )
        }
        Action::List { .. } => unreachable!(),
    };
    let mut reply = client
        .call(&export(home, name)?, arguments, event, review)
        .await?;
    // Without a definite refusal the home can hold the link, so its file stays.
    if let Action::Issue { acts_for, out, .. } = action
        && matches!(reply["status"].as_str(), Some("refused" | "rejected"))
    {
        std::fs::remove_file(out)?;
        if let Some(lifetime) = lifetime.filter(|_| reply["class"] == "policy") {
            let setting = if *acts_for {
                "acts_for_ms"
            } else {
                "represents_ms"
            };
            reply["message"] = json!(format!(
                "The server refused to record the delegation and gave no reason. {} is removed. \
                 One possible reason is the lifetime of {:.1} days: the server's setting \
                 `{setting}` limits it, to 30 days by default. For a shorter delegation, set \
                 --expires to an earlier Unix time in milliseconds.",
                out.display(),
                lifetime as f64 / 86_400_000.0,
            ));
        }
    }
    Ok(reply)
}

pub async fn run(client: &mut Client, cli: &Cli, review: Confirmation<'_>) -> Result<Value> {
    use Command::*;
    let (space, name, args) = match &cli.command {
        Delegation(action) => {
            return delegate(client, event_id(cli)?, action, review, cli.key.as_deref()).await;
        }
        Members { space } => (space, "members", Value::Null),
        Lineages { space } => (space, "lineages", Value::Null),
        Instances { space } => (space, "instances", Value::Null),
        History { space } => (space, "history", Value::Null),
        Branches { space } => (space, "branches", Value::Null),
        Names { space } => (space, "names", Value::Null),
        Instantiate {
            space,
            lineage,
            bindings,
            root,
        } => {
            let base = address(space)?;
            let id = fixed(lineage)?;
            let mut purpose = None;
            if *root && bindings.as_object().is_some_and(|m| m.is_empty()) {
                use commonfabric_core_client::releases::RootPurpose;
                for name in [RootPurpose::Home, RootPurpose::Profile] {
                    if (name != RootPurpose::Home
                        || base.space() == Some(client.principal().as_str()))
                        && client.default_root(name)?.is_some_and(|s| s.lineage == id)
                    {
                        purpose = Some(name);
                        break;
                    }
                }
            }
            let args = if let Some(name) = purpose {
                crate::install::default_arguments(id, name)
            } else {
                let bindings =
                    crate::source::instance_bindings(client, &base, id, bindings.clone(), *root)
                        .await?;
                json!({"lineage":lineage,"bindings":bindings,"root":root})
            };
            (space, "instantiate", args)
        }
        SetRoot { space, instance } => {
            return client
                .set_root(
                    &address(space)?,
                    fixed(&row(space, instance)?)?,
                    event_id(cli)?,
                )
                .await;
        }
        Bind {
            space,
            instance,
            input,
            value,
        } => (
            space,
            "bind",
            json!({"instance":row(space,instance)?,"input":input,"binding":value}),
        ),
        Remove { space, instance } => (space, "remove", json!({"instance":row(space,instance)?})),
        RuntimeUpdates {
            space,
            lineage,
            setting,
        } => (
            space,
            "runtime-updates",
            json!({
                "lineage": lineage,
                "neverRelax": *setting == Setting::NeverRelax,
            }),
        ),
        Forget { space, lineage } => (space, "forget", json!({"lineage":lineage})),
        Branch { space, position } => (
            space,
            "branch",
            json!({"position":hex::encode(position.to_le_bytes())}),
        ),
        Recover { space, position } => (
            space,
            "recover",
            json!({"position":hex::encode(position.to_le_bytes())}),
        ),
        Merge { space, id } => (
            space,
            "merge",
            json!({"branch":hex::encode(id.to_le_bytes())}),
        ),
        Discard { space, id } => (
            space,
            "discard",
            json!({"branch":hex::encode(id.to_le_bytes())}),
        ),
        Undo {
            space,
            event,
            sender,
        } => {
            let mut args = json!({"event":event});
            if let Some(did) = sender {
                args["sender"] = json!(digest(did)?)
            }
            (space, "undo", args)
        }
        Delete { space } => (
            space,
            "delete",
            json!({"space":digest(address(space)?.space().ok_or_else(||usage("Missing space"))?)?}),
        ),
        Grant {
            space,
            subject: s,
            role,
        } => (
            space,
            "grant",
            json!({"subject":subject(s)?,"role":*role as u8}),
        ),
        Revoke { space, subject: s } => (space, "revoke", json!({"subject":subject(s)?})),
        Leave { space } => (space, "leave", json!({})),
        Name {
            space,
            name,
            entity,
        } => (
            space,
            "name",
            json!({"name":name,"entity":row(space,entity)?}),
        ),
        Unname { space, name } => (space, "unname", json!({"name":name})),
        Invite {
            space,
            role,
            expires,
            uses,
            note,
            space_name,
            inviter_name,
            addressee,
            secret,
        } => {
            let mut args = json!({"id":hex::encode(random::<16>()?),"role":*role as u8,"expiresAtMs":expires,"uses":uses,"note":hex::encode(note)});
            if let Some(name) = space_name {
                args["spaceName"] = json!(hex::encode(name));
            }
            if let Some(name) = inviter_name {
                args["inviterName"] = json!(hex::encode(name));
            }
            if let Some(did) = addressee {
                args["addressee"] = json!(digest(did)?)
            }
            if let Some(secret) = secret {
                args["secret"] = json!(secret)
            }
            (space, "invite", args)
        }
        Withdraw { space, id } => (space, "withdraw", json!({"id":id})),
        _ => unreachable!(),
    };
    let address = export(space, name)?;
    if args.is_null() {
        return client.read(&address, Default::default()).await;
    }
    client.call(&address, args, event_id(cli)?, review).await
}
