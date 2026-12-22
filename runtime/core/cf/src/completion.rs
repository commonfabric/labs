//! Shell completion scripts, generated from the public command tree.

use clap::{Command, CommandFactory, ValueHint};
use clap_complete::Shell;

use crate::args::Cli;

/// Copies what completion reads from a command. Hidden subcommands are left
/// out, because the generators in `clap_complete` offer them. A value with no
/// path hint is marked as one the shell cannot complete, because the
/// generators offer file names for an unmarked value.
fn public(command: &Command) -> Command {
    let mut copy = Command::new(command.get_name().to_owned())
        .visible_aliases(command.get_visible_aliases().map(str::to_owned))
        .args(command.get_arguments().map(|arg| {
            if arg.get_action().takes_values() && arg.get_value_hint() == ValueHint::Unknown {
                arg.clone().value_hint(ValueHint::Other)
            } else {
                arg.clone()
            }
        }))
        .subcommands(
            command
                .get_subcommands()
                .filter(|child| !child.is_hide_set())
                .map(public),
        );
    if let Some(about) = command.get_about() {
        copy = copy.about(about.clone());
    }
    copy
}

/// The script that a shell evaluates to complete `cf`.
pub fn script(shell: Shell) -> Vec<u8> {
    let mut script = Vec::new();
    clap_complete::generate(shell, &mut public(&Cli::command()), "cf", &mut script);
    script
}
