//! Publication and follow commands share the authenticated client's event
//! journal. The disclosure for a follow requires no response.

use commonfabric_core_client::{
    Client, Result, fixed,
    releases::{self, Settings, Source},
    usage,
};
use commonfabric_core_identity::releases::{Replacement, ReplacementMap};
use serde_json::Value;

use crate::{
    address,
    args::{self, Cli, Command},
    event_id,
};

fn replacement_map(value: &Value) -> Result<ReplacementMap> {
    let fields = value
        .as_object()
        .ok_or_else(|| usage("Expected a replacement map object"))?;
    if fields
        .keys()
        .any(|k| !matches!(k.as_str(), "publisher" | "number" | "sinks" | "verbs"))
    {
        return Err(usage("Unknown replacement map field").into());
    }
    let pairs = |key: &str| -> Result<Vec<(u32, u32)>> {
        let mut pairs = fields
            .get(key)
            .map(|v| serde_json::from_value::<Vec<(u32, u32)>>(v.clone()))
            .transpose()
            .map_err(|_| usage("Expected pairs of numeric declaration IDs"))?
            .unwrap_or_default();
        pairs.sort_unstable();
        if pairs.windows(2).any(|p| p[0].0 == p[1].0) {
            return Err(usage("Duplicate replacement source ID").into());
        }
        Ok(pairs)
    };
    Ok(ReplacementMap {
        publisher: value["publisher"]
            .as_str()
            .ok_or_else(|| usage("Expected publisher DID"))?
            .parse()?,
        number: value["number"]
            .as_u64()
            .filter(|n| *n > 0)
            .ok_or_else(|| usage("Expected positive release number"))?,
        sinks: pairs("sinks")?,
        verbs: pairs("verbs")?,
    })
}

fn disclosure(source: Option<&Source>, settings: Settings) -> String {
    let subject = match source {
        Some(s) => format!("Source {} · lineage {} · publisher {}",s.address,hex::encode(s.lineage),s.publisher),
        None => "Standing follow. Every pattern a member brings in by reference with a readable publication will follow its home publisher's later releases.".into(),
    };
    let policy = match settings.mode {
        releases::Mode::Auto => {
            "auto installs the publisher's later releases whole with no owner present."
        }
        releases::Mode::Review => {
            "review waits for an owner's apply. In auto mode, later releases install whole with no owner present."
        }
    };
    format!(
        "{subject}\nMode {policy} Hold {} ms. Keep source {}.\nThe follow continues after the recording owner leaves. The source server learns which server reads the publication and, for members-only releases, which principal reads it.",
        settings.hold_ms, settings.keeps_source
    )
}

pub async fn run(client: &mut Client, cli: &Cli) -> Result<Value> {
    use Command::*;
    match &cli.command {
        Follow(f) => {
            if cli.branch.is_some() {
                return Err(usage("Record follows on the main line").into());
            }
            let target = match (&f.lineage, &f.source, &f.publisher, f.standing) {
                (Some(l), Some(s), Some(p), false) => Some(releases::Source {
                    lineage: fixed(l)?,
                    address: address(s)?,
                    publisher: p.parse()?,
                }),
                (None, None, None, true) => None,
                _ => {
                    return Err(
                        usage("Expected a lineage, source and publisher or --standing").into(),
                    );
                }
            };
            let settings = Settings {
                mode: match f.mode.ok_or_else(|| usage("Specify --mode"))? {
                    args::Mode::Auto => releases::Mode::Auto,
                    args::Mode::Review => releases::Mode::Review,
                },
                hold_ms: f.hold_ms.ok_or_else(|| usage("Specify --hold-ms"))?,
                keeps_source: f.keep_source,
            };
            eprintln!("{}", disclosure(target.as_ref(), settings));
            client
                .follow_releases(
                    &address(&f.view.address)?,
                    target.as_ref(),
                    settings,
                    event_id(cli)?,
                )
                .await
        }
        Publish {
            space,
            lineage,
            audience,
            base,
            offer_source,
        } => {
            let options = releases::Publish {
                audience: audience.map(|a| match a {
                    args::Audience::Members => releases::Audience::Members,
                    args::Audience::Everyone => releases::Audience::Everyone,
                }),
                base: *base,
                offer_source: *offer_source,
            };
            client
                .publish(
                    &address(space)?,
                    fixed(lineage)?,
                    options,
                    event_id(cli)?,
                    |diff| eprintln!("Reach difference\n{diff}"),
                )
                .await
        }
        Retract {
            space,
            lineage,
            number,
            reason,
        } => {
            client
                .retract(
                    &address(space)?,
                    fixed(lineage)?,
                    *number,
                    reason.clone(),
                    event_id(cli)?,
                )
                .await
        }
        HandOver {
            space,
            lineage,
            successor,
        } => {
            client
                .hand_over(
                    &address(space)?,
                    fixed(lineage)?,
                    successor.parse()?,
                    event_id(cli)?,
                )
                .await
        }
        Deprecate {
            space,
            lineage,
            note,
            replacement_source,
            replacement_lineage,
            replacement_map: map,
        } => {
            let replacement = if let (Some(s), Some(l)) = (replacement_source, replacement_lineage)
            {
                let source = address(s)?;
                if source.entity().is_some() {
                    return Err(usage("Expected replacement space").into());
                }
                Some(Replacement {
                    source_space: source
                        .space()
                        .ok_or_else(|| usage("Expected replacement space"))?
                        .parse()?,
                    lineage: fixed(l)?,
                    map: map.as_ref().map(replacement_map).transpose()?,
                })
            } else {
                None
            };
            client
                .deprecate(
                    &address(space)?,
                    fixed(lineage)?,
                    note.clone(),
                    replacement,
                    event_id(cli)?,
                )
                .await
        }
        Unfollow { space, lineage, .. } => {
            client
                .unfollow(
                    &address(space)?,
                    lineage.as_deref().map(fixed).transpose()?,
                    event_id(cli)?,
                )
                .await
        }
        Apply {
            space,
            lineage,
            number,
            deprecation,
        } => {
            let target = match (number, deprecation) {
                (Some(n), None) => releases::Apply::Release(*n),
                (None, Some(d)) => releases::Apply::Replacement(fixed(d)?),
                _ => return Err(usage("Specify a release number or --deprecation").into()),
            };
            client
                .apply(&address(space)?, fixed(lineage)?, target, event_id(cli)?)
                .await
        }
        Publications { space } => client.publications(&address(space)?).await,
        Releases { space, lineage } => client.releases(&address(space)?, fixed(lineage)?).await,
        Follows { space } => client.follows(&address(space)?).await,
        _ => unreachable!(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::{CommandFactory, Parser};

    #[test]
    fn every_release_command_has_help_and_a_manual_entry() {
        let command = Cli::command();
        command.debug_assert();
        let mut command = Cli::command();
        let docs = include_str!("../../../../docs/development/cf-row.md");
        for name in [
            "publish",
            "retract",
            "deprecate",
            "hand-over",
            "follow",
            "unfollow",
            "apply",
            "publications",
            "releases",
            "follows",
            "wake-followers",
        ] {
            let sub = command.find_subcommand_mut(name).unwrap();
            assert!(sub.get_about().is_some());
            assert!(sub.render_long_help().to_string().contains("Usage"));
            assert!(docs.contains(&format!("`{name} ")), "{name}");
        }
    }

    #[test]
    fn follow_stream_and_release_forms_are_distinct() {
        for args in [
            vec!["follow", "view", "--count", "3"],
            vec![
                "follow",
                "space",
                "--standing",
                "--mode",
                "review",
                "--hold-ms",
                "0",
            ],
            vec![
                "follow",
                "space",
                "lineage",
                "--source",
                "source",
                "--publisher",
                "did",
                "--mode",
                "auto",
                "--hold-ms",
                "2300",
            ],
            vec!["unfollow", "space", "--standing"],
            vec!["apply", "space", "lineage", "--deprecation", "digest"],
        ] {
            Cli::try_parse_from(std::iter::once("cf-row").chain(args)).unwrap();
        }
        assert!(
            Cli::try_parse_from(["cf-row", "follow", "space", "lineage", "--standing"]).is_err()
        );
        assert!(Cli::try_parse_from(["cf-row", "unfollow", "space"]).is_err());
        assert!(
            Cli::try_parse_from([
                "cf-row",
                "apply",
                "space",
                "lineage",
                "7",
                "--deprecation",
                "d"
            ])
            .is_err()
        );
    }

    #[test]
    fn replacement_pairs_are_sorted_and_duplicate_sources_refused() {
        let mut map = serde_json::json!({"publisher":commonfabric_core_identity::MlDsa65Did::from_digest([3;32]).as_str(),"number":1,"sinks":[[3,4],[1,2]],"verbs":[[8,9]]});
        let result = replacement_map(&map).unwrap();
        assert_eq!(result.sinks, vec![(1, 2), (3, 4)]);
        assert_eq!(result.verbs, vec![(8, 9)]);
        map["sinks"] = serde_json::json!([[1, 2], [1, 3]]);
        assert!(replacement_map(&map).is_err());
    }
}
