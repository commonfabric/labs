# Repository layout

This document says what each file and directory at the top of this repository
holds, and so where new code belongs.

Two terms recur. A _pattern_ is a program that runs on Common Fabric, such as an
app that a user opens. A _package_ is a directory of related source code. Most
packages are also one _workspace member_: a directory with its own `deno.jsonc`
configuration file, listed in the root `deno.jsonc`.

## Packages

A package is either a directory directly inside one of two parent directories
(`base/` and `runtime/`), or one of two directories at the top level
(`dashboard/` and `patterns/`). The file `tasks/package-layout.ts` encodes this
rule for the repository's tools.

The places are listed below in the order that dependencies run between them. A
package imports only from packages in its own place or an earlier one, and
`dashboard/` and `patterns/` share the last place.
`deno task check-dependency-direction` fails on a production import that runs
the other way. The section of `AGENTS.md` titled "Pace Layers" says more.

- `base/` holds code that the runtime is built on and that does not itself use
  the runtime. `base/pattern-language/` defines the TypeScript authoring surface
  and JSX types. Its tests compare compiled programs with JavaScript. This layer
  also holds identity, byte and text encodings, hashing, logging, UI handles,
  test support and CI infrastructure.
- `runtime/core/` holds the Rust engine, server, compiler, native client, CLI
  and agent harness, whose browsing provider (`runtime/core/harness/browsing/`)
  holds the harness's side of agents browsing on the person's browser host. The
  browser shell in `runtime/shell/` uses `runtime/lib-shell/` and `runtime/ui/`.
  Its [location builder](runtime/shell/src/row/location.ts) uses `rowPath()`
  from `@commonfabric/client/address`. The shell and `runtime/fuse/` share the
  row client in `runtime/client/`. `runtime/state-inspector/` and
  `runtime/harness-console/` provide inspection tools. `runtime/integration/`
  and `runtime/deno-web-test/` support testing.
- `dashboard/` is one package: the dashboard that reports on the state of
  development, such as continuous integration. It stands apart from the product,
  and uses only the libraries in `base/`.
- `patterns/` is one package. It holds the patterns, each in a directory of its
  own inside a directory for its category. The categories are listed in the
  order that dependencies run between them, and a pattern imports only from its
  own category or an earlier one:
  - `system/` holds Home, Proposals, FabriChat and shared pattern helpers.
  - `product/` holds parts of the product that the runtime does not start by
    name.
  - `apps/` holds apps that people use but that the platform does not depend on.
  - `examples/` holds patterns that each demonstrate one capability.
  - `showcase/` holds larger demonstrations, such as games.
  - `dev/` holds patterns used to develop the platform, such as test fixtures.

  [Pattern authoring and verification](patterns/README.md) covers entry modules
  and tests. The read-only porting reference in `patterns-legacy/` sits outside
  the workspace.

A package that is deployed as a container image keeps its `Dockerfile` in its
own directory. See `dashboard/Dockerfile`.

## Tooling

- `tasks/` holds the repository's checks and build steps. The root `deno.jsonc`
  makes each one available as `deno task <name>`. The program that runs every
  package's tests is here too.
- `scripts/` holds scripts that a developer runs by hand. Examples are the
  scripts that start and stop the local servers, and the scripts that export and
  restore the team's Topics board.
- `bin/cf` selects the nearest checkout and builds its Rust binary on demand.
  `deno task install-cf` copies the wrapper to a directory on PATH.

## Documentation and agent instructions

- `README.md` introduces the project. `SECURITY.md` says how to report a
  security problem.
- `AGENTS.md` holds instructions for AI coding agents. `CLAUDE.md` includes
  `AGENTS.md` for Claude Code.
- `docs/` holds the documentation. `docs/README.md` describes how it is
  organized and where a new document belongs. `docs/history/` holds records of
  past work, which are not updated.
- `skills/` holds instructions that AI coding agents load for specific tasks.
  `.agents/skills/` and `.claude/skills/` make the same files available to Codex
  and to Claude Code.
- `.claude/` holds the rest of the configuration for Claude Code, including
  instructions that it loads when it reads a file whose path matches a given
  pattern.

## Configuration

- `deno.jsonc` configures Deno for the whole repository. It lists the workspace
  members, defines the tasks that `deno task` runs, configures the formatter and
  the linter, and declares dependencies the members share. `deno.lock` records
  the exact version of each dependency.
- `mise.toml` sets the version of Deno that the `mise` tool installs.
- `ports.json` records the port each local server listens on by default. Other
  repositories, such as `loom`, read it to compute the ports that these servers
  use.
- `cubic.yaml` configures Cubic, a service that reviews pull requests.
- `.github/` holds the continuous-integration workflows. `.githooks/` holds a
  git pre-commit hook, which `scripts/install-git-hooks.sh` installs.
- `.vscode/` and `.zed/` hold settings for those editors.
- `.gitattributes`, `.gitignore`, `.denoignore`, and `.dockerignore` say how
  git, Deno, and Docker treat the files in the repository.
