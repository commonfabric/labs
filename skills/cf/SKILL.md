---
name: cf
description: Use the Rust Common Fabric CLI to run a server, test and install patterns, manage spaces, and inspect or invoke an instance.
---

# Using cf

Read `docs/development/cf.md` for the command reference. Run `bin/cf --help` or
`bin/cf COMMAND --help` in a checkout. The wrapper selects the nearest checkout
and builds the Rust binary as needed. Use `bin/cf which` to confirm the
checkout. `deno task cf` invokes the wrapper from the caller's directory.

## Local work

- Run `bin/cf test patterns/` for all pattern tests or pass a single test file
  or directory. Use `--json` for diagnostics and `--seed N` for reproducibility.
  Tests need no server or signing key.
- Run `bin/cf dev` to start the local server at <http://127.0.0.1:8090/>. Choose
  `~/.cf/dev.key` in the browser. For command-line access, set
  `CF_SERVER=ws://127.0.0.1:8090` and `CF_KEY_FILE=$HOME/.cf/dev.key`.

## Working with a deployment

Confirm the target, identity and scope before writing. Use `cf identity` to
verify the principal and `CF_DEPLOYMENT` to pin a deployment. Keep private keys,
invitation secrets and the journal out of logs and version control.

Use `cf describe ADDRESS` to find the views and verbs available to this
principal. Use `cf read VIEW` to inspect state and `cf call VERB JSON` for an
authorized operation. Use `cf agent ls` to find the principal's agent requests,
`cf agent show ID` to read one, `cf agent cancel ID` to stop it and
`cf agent remove ID` to delete it once it has ended. Add `--queue INSTANCE` to
any of them to use a queue directly, for a request that the home does not list.
A session with an acts-for delegation cannot use these commands. If a reply is
interrupted, look up the journal and event outcome before deciding whether to
retry. The manual covers signed delegations, branches, source locks and
releases.
