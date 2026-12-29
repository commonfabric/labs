//! Checks the public command tree built by Clap against the manual and the
//! completion policy. Hidden worker arguments are private to the server.

use std::{fmt::Write as _, io::Write as _, process};

use crate::{args::Cli, completion};
use clap::{Command, CommandFactory};
use clap_complete::Shell;

fn visit(command: &Command, path: &str, check: &mut impl FnMut(&Command, &str)) {
    check(command, path);
    for child in command.get_subcommands().filter(|c| !c.is_hide_set()) {
        let next = format!("{path} {}", child.get_name());
        visit(child, next.trim_start(), check);
    }
}

#[test]
fn command_docs() {
    let manual = include_str!("../../../../../docs/development/cf.md");
    let mut missing = Vec::new();
    visit(&Cli::command(), "", &mut |command, path| {
        if command.has_subcommands() {
            return;
        }
        let mentioned = [
            format!("`{path}"),
            format!("`cf {path}"),
            format!("\ncf {path}"),
        ]
        .iter()
        .any(|prefix| {
            manual
                .match_indices(prefix)
                .any(|(index, _)| manual[index + prefix.len()..].starts_with([' ', '`', '\n']))
        });
        if !mentioned || command.get_about().is_none() {
            missing.push(path.to_owned());
        }
    });
    assert!(
        missing.is_empty(),
        "Missing help or manual entry: {missing:?}"
    );
}

#[test]
fn completion_slots() {
    let mut undecided = Vec::new();
    visit(&Cli::command(), "", &mut |command, path| {
        for arg in command.get_arguments() {
            if !arg.get_action().takes_values() || arg.is_hide_set() {
                continue;
            }
            // Clap exposes finite choices and path hints. All other slots
            // need an explicit reason to leave the value to the caller.
            if !arg.get_possible_values().is_empty()
                || arg.get_value_hint() != clap::ValueHint::Unknown
            {
                continue;
            }
            match arg.get_id().as_str() {
                // Session data and deployment-specific identifiers require a signed lookup.
                "server"
                | "deployment"
                | "address"
                | "space"
                | "space_instance"
                | "instance"
                | "home"
                | "lineage"
                | "plan_hash"
                | "event_id"
                | "event"
                | "subject"
                | "id"
                | "delegate"
                | "source"
                | "publisher"
                | "replacement_source"
                | "replacement_lineage"
                | "successor"
                | "sender"
                | "addressee"
                | "confirm"
                | "target"
                | "deprecation"
                | "entity"
                | "name"
                | "after"
                | "secret"
                | "reference"
                | "parent"
                | "brand" => {}
                // Counts, positions, timestamps and other open numeric ranges.
                "branch" | "revision" | "seed" | "count" | "creator_limit"
                | "any_creator_limit" | "port" | "number" | "base" | "hold_ms" | "position"
                | "uses" | "expires" | "input" | "limit" => {}
                // User text, structured input and mixed forms such as path-or-DID.
                "creator_key" | "listen" | "dev_origin" | "scope" | "grant_scope" | "rename"
                | "retire" | "projection" | "parameters" | "note" | "space_name"
                | "inviter_name" | "reason" | "replacement_map" | "args" | "bindings" | "value"
                | "root" | "query" | "description" | "tag" => {}
                key => undecided.push(format!("{path} {key}")),
            }
        }
    });
    assert!(
        undecided.is_empty(),
        "Unclassified value slots: {undecided:?}"
    );
}

/// Asks the bash script for every subcommand, alias, flag and listed value by
/// completing a line that already holds the whole word.
#[test]
fn completion_script() {
    // Building the tree gives each command its global flags.
    let mut cli = Cli::command();
    cli.build();
    let mut lines = Vec::new();
    visit(&cli, "", &mut |command, path| {
        let line = format!("cf {path}").trim_end().to_owned();
        for child in command.get_subcommands().filter(|c| !c.is_hide_set()) {
            lines.push(format!("{line} {}", child.get_name()));
            lines.extend(
                child
                    .get_visible_aliases()
                    .map(|alias| format!("{line} {alias}")),
            );
        }
        for arg in command.get_arguments().filter(|arg| !arg.is_hide_set()) {
            let flag = arg.get_long().map(|long| format!("{line} --{long}"));
            if arg.get_action().takes_values() {
                let before = flag.as_ref().unwrap_or(&line);
                for value in arg.get_possible_values() {
                    lines.push(format!("{before} {}", value.get_name()));
                }
            }
            lines.extend(flag);
        }
    });
    assert!(lines.contains(&"cf follow --mode review".to_owned()));
    assert!(lines.contains(&"cf grant owner".to_owned()));

    let mut program = String::from_utf8(completion::script(Shell::Bash)).unwrap();
    for line in &lines {
        writeln!(
            program,
            "COMP_WORDS=({line}); COMP_CWORD=$((${{#COMP_WORDS[@]}} - 1))
word=${{COMP_WORDS[COMP_CWORD]}}
_cf cf \"$word\" \"${{COMP_WORDS[COMP_CWORD - 1]}}\"
case \" ${{COMPREPLY[*]}} \" in *\" $word \"*) ;; *) echo '{line}' ;; esac"
        )
        .unwrap();
    }
    let mut file = tempfile::NamedTempFile::new().unwrap();
    file.write_all(program.as_bytes()).unwrap();
    let output = process::Command::new("bash")
        .arg(file.path())
        .output()
        .unwrap();
    let missing = String::from_utf8(output.stdout).unwrap();
    assert!(output.status.success(), "The script did not run");
    assert!(missing.is_empty(), "Not completed:\n{missing}");
}
