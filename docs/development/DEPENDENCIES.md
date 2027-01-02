# Dependencies

This is the maintenance guide for adding and rolling dependencies, diagnosing
dependency failures, and preserving the repository's dependency boundaries. For
workstation setup, including installing Deno with mise, follow the
[development quick start](../../README.md#quick-start-development).

## Adding dependencies

### Declare dependencies at the narrowest scope

Add a dependency to the `deno.jsonc` of the workspace member that imports it.
Do not add a package-specific dependency to the root import map. A dependency
declared at the root becomes available throughout the workspace, which makes a
package appear lighter than it is and can make browser or worker code resolve a
dependency intended only for a server.

From the workspace member's directory, `deno add` writes the dependency to the
right config and updates `deno.lock`:

```bash
deno add npm:<package>
deno add jsr:<package>
```

Use an exact version only when the repository depends on that exact release.
Record the reason in this guide when future rolls need to preserve it. Otherwise
keep a compatible range so routine updates can move without rewriting every
import map.

Prefer JSR when a package is maintained there. Use npm when it is the package's
canonical distribution or the required release is unavailable from JSR.

After adding a dependency, import it from that member and run:

```bash
deno task check-unused-deps
deno task check
deno task test
```

Use a focused package test while iterating, then run the repository checks
before the change lands.

### Types for packages that ship none

Some npm packages carry no type declarations of their own and are described by a
separate `@types/*` package. Declaring that package in an import map is not what
makes it apply. Deno looks for an `@types` package when it resolves through a
`node_modules` directory, and this workspace does not use one, so the
declaration alone leaves the package fetched and unused. The import then types
as `any`, and nothing reports it: the import still resolves, and the type
positions still fill, so a name like `ScaleBand` reads as a real type while
standing for `any`.

Point the import at its types with a `@ts-types` comment. Write the specifier
bare so that it resolves through the import map, which keeps the version pinned
in one place rather than repeated in every file that imports the package:

```ts
// Shown for illustration only.
// @ts-types="@types/d3-scale"
import { scaleBand } from "d3-scale";
```

Declare both packages in the import map of the package that imports them: the
one supplying the code, and the one supplying its types.

### Declared dependencies must be imported

An import map that declares a dependency nothing imports carries dead weight: the
package still downloads on install, and it can pin a second copy of something the
rest of the tree already resolves. `deno outdated` never catches this, because it
only reports packages that are behind — an unused dependency at its newest
release is invisible to it. `deno task check-unused-deps` catches it instead. The
check fails when an import map alias is imported by no source file in that map's
scope, where a member's map covers only that member's files and the root map
covers the whole workspace. It runs in CI alongside the other lockfile and lint
checks.

An `@types/*` alias reached only through a `@ts-types` comment still counts as
imported, so wiring one up as above satisfies the check. A dependency that is
declared without a local import on purpose goes in the allowlist in
`tasks/check-unused-deps.ts` with a one-line reason.

## Packages that must resolve to a single copy

The browser controls share Lit templates, a reactive base class and context
providers. Roll `lit`, `@lit/reactive-element` and `@lit/context` together.
`deno task check-single-copy-deps` requires exactly one resolution of each
in `deno.lock`. The list and the reason for each entry live in
`tasks/check-single-copy-deps.ts`.

## Rolling dependencies

Start with `deno outdated --recursive`. It reports each workspace member's
declared range, the version in the lockfile, and available releases. Before
updating anything, check the package-specific sections below for dependencies
that must move together or stay on an older release.

To update within declared ranges:

```bash
deno outdated --update --recursive <aliases>
```

Add `--latest` only when the change is meant to rewrite the declared ranges and
take new major versions. Filters select import-map aliases, not necessarily the
published package names. When editing import maps by hand, run `deno install`
afterward to refresh `deno.lock`.

Review both the import-map changes and the lockfile graph. A small declaration
change can introduce a second transitive copy or a native binary. Then run the
checks named by the relevant section, followed by `deno task check` and
`deno task test`.

### Deno toolchain

`mise.toml` is the canonical pin. Everything else follows it or is checked
against it:

- `.github/actions/deno-setup` reads `mise.toml` at job time, so CI uses the
  pinned version.
- `tasks/check.sh` (run by `deno task check` and by CI) reads the pin for its
  version warning, and accepts the surrounding range set in its
  `DENO_VERSION_MIN`/`DENO_VERSION_MAX` variables.
- `dashboard/Dockerfile` repeats the version in its `FROM` line, which cannot read another file.

To bump the toolchain: update the version in `mise.toml` and every
`denoland/deno` `FROM` line in the deployment Dockerfiles, and move the
`tasks/check.sh` range if the new version falls outside it.

`deno task check-deno-pins` (also a CI step) catches a bump that misses one of
those. It checks that every `denoland/deno` tag in the deployment
Dockerfiles equals the pin, that the `tasks/check.sh` range contains the pin,
that `check.sh` and the `deno-setup` action both still read `mise.toml` rather
than a hardcoded version, and that the action holds no version literal that
disagrees with the pin.

The pin must be a release whose TLS clients list the hybrid post-quantum key
exchange X25519MLKEM768 first and send their first key share for it. Deno 2.9.9
is the first such release. Earlier releases list X25519 first and send an
X25519 key share alone, so a server that honors the client's order negotiates
a classical key exchange. `deno task check-deno-tls` (also a CI step, which
runs under the pin) checks this. It reads the ClientHello that `fetch`,
`fetch` with `Deno.createHttpClient`, `Deno.connectTls`, `WebSocket` and
`node:https` send, and fails if any of them lists another group first or sends
its first key share for another group.

Every Deno on a machine shares one cache directory, unless `DENO_DIR` names
another. A Deno of another version that opens one of its SQLite caches empties
it: the type-check, fast-check, lint, format, module-analysis, and
CommonJS-analysis caches, and V8's compiled-code cache. So where another
repository on the same machine pins another version, each run of that
repository's Deno makes the next labs command type-check, analyze, and compile
everything again, and `cf` starts without compiled code. When the pin here
changes, the pins of the other Common Fabric repositories worked on alongside
this one, such as infra and web-weaver, should change with it.

### Rust toolchain

`runtime/core/rust-toolchain.toml` is the canonical pin.
`runtime/client/integration/native/rust-toolchain.toml` and
`base/ci/test/cargo/fixture/rust-toolchain.toml` repeat it, because each of them
belongs to a workspace of its own. CI runs every Cargo build with the toolchain
that `runtime/core` pins (`tasks/ci-capabilities.ts`), so the three files must
name the same toolchain.
The pin takes effect only when rustup's `cargo` and `rustc` come first on
`PATH`. A Rust installed by another package manager, such as Homebrew's `rust`
formula, ignores the file.

To bump the toolchain, change all three files. Then run the checks and tests that
`tasks/test-topology/cargo.ts` lists, at least `cargo fmt` and the three clippy
runs, locally. Each release adds lints, and CI rejects every warning.

The runtime's text operations follow one pinned Unicode version, whatever the
toolchain. Search reads `base/pattern-language/src/unicode-data.json`, casing
reads `runtime/core/oplib/casing.json`, and normalization uses the exact
release of the `unicode-normalization` crate that `runtime/core/oplib/Cargo.toml`
names. `runtime/core/oplib/build.rs` checks that the three report the same
version. So that the toolchain can move to any release, code that decides a
result must not use the Unicode tables of Rust's standard library. It takes
letter and case classes from the pinned data, not from methods such as
`char::is_alphanumeric` or `char::to_uppercase`, and it quotes strings that
persist or are compared across builds as JSON, not with `Debug`, whose escapes
follow those tables. The conversion from HTML to Markdown still breaks this rule
(top/4910).

The TypeScript search tokenizer, `base/pattern-language/src/tokenizer.ts`,
reads the same `unicode-data.json`, so it moves with the runtime. Two kinds of
test take expected results from the JavaScript engine itself:
`runtime/core/oplib/generate-vectors.ts`, which records the text library's
reference vectors by running the operations in Deno, and
`base/pattern-language/test/harness/compare.test.ts`, which compares compiled
programs with JavaScript. The ICU in the pinned Deno is Unicode 17, so their
inputs use only characters whose casing, normalization and properties are the
same in Unicode 17 and in the pinned version. A test that breaks this rule
fails, because the runtime and Deno then give different results.

The Unicode version belongs to the build of the core, not to a plan's
execution profile, so moving to another version needs no recompile.
[Changing Unicode or time zone data](../common/concepts/updating-patterns-and-the-runtime.md#changing-unicode-or-time-zone-data)
explains why. To move, change these together:

- `VERSION` in `base/pattern-language/scripts/generate-unicode.py`, then run it
  to rebuild `base/pattern-language/src/unicode-data.json`;
- the version and the source digests in `runtime/core/oplib/generate-casing.py`
  and `runtime/core/oplib/generate-emoji.py`, then run them to rebuild
  `casing.json` and `emoji.bin`;
- the `unicode-normalization` crate in `runtime/core/oplib/Cargo.toml`, to a
  release with the new version, in both lockfiles;
- `FORMAT` in `runtime/core/store/src/search/index.rs`, so that the store
  rebuilds each text index from its rows;
- the version named in the READMEs of `runtime/core/oplib` and
  `base/pattern-language`, and the counts of emoji sequences in
  `runtime/core/oplib/src/collections/regexp/machine.rs`.

Stored rows stay as they are. Unicode 18, for example, gave U+0277 LATIN SMALL
LETTER CLOSED OMEGA an uppercase form, and a row written before the change keeps
the text its handler wrote.

Cargo 1.100 and later store each crate's intermediate build artifacts in a
directory of their own. The tools that link a test program against workspace
libraries with `rustc` therefore pass the directory of every file Cargo
reports, never one shared `deps` directory.

### SQLite

The `rusqlite` crate brings its own SQLite. Every crate of `runtime/core` that
names `rusqlite` or `libsqlite3-sys` must name the same version, and the lock
files of `runtime/core` and `runtime/client/integration/native` move together.

`runtime/core/store/src/binding/probe.c` stands between SQLite and the file
system. On macOS and Linux it stops the build at any SQLite version but the one
it names. Compare these parts of the new amalgamation with the old one before
you change that number:

- the start of `struct unixFile`, and `UNIXFILE_DIRSYNC`;
- the writes and syncs in `sqlite3WalFrames` and `walWriteOneFrame`, and their
  order;
- the same in `walCheckpoint`, and the place of `nBackfill` in the index of the
  log.

Then run all tests of the store, also on Linux. Its crash tests end the process
in the middle of a commit and of a checkpoint. The version is part of the format
of a text index, so each store rebuilds its text indexes from their rows after
the update.

The browser module gets the same SQLite from the crate `sqlite-wasm-rs`, a
dependency of `rusqlite`. Two things in `runtime/core/.cargo/` are for this
build. `config.toml` names the parts of SQLite that it leaves out, because each
page downloads the rest. `wasm-ar.sh` takes the place of `ar`, because the one
of macOS writes an empty library from WebAssembly objects. The build also needs
a `clang` that can compile for WebAssembly, as the one of Xcode and those of the
Linux distributions can. Cargo reads `config.toml` only if it starts in
`runtime/core` or below.

Rust exports every C function of a library from the published module, which would
keep all of SQLite in it whether a page calls it or not. `wasm/link.sh` links that
module with only the exports that a page calls.

### GitHub Actions

Every step under `.github/` that names an action outside this repository
selects it by a 40-character commit, with the release as a trailing comment:

```
      uses: actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1 # v7.0.1
```

Both halves of that line defend against something. The commit defends against
the publisher: a tag is a name they can move, so a step naming one runs
whatever the name points at when the job starts, and several of these steps
share a job with a Google Cloud access token or a deploy key. The comment
defends against us: nobody checks a 40-character commit by eye, so a commit
that is not the release it claims to be would pass review on the strength of
the comment beside it.

`deno task check-action-pins`, a gate of the `repo-gates` suite in the test
topology, holds both. It asks GitHub which commit the named release points at
and fails when a step names no commit, carries no release comment, or names a
commit that release does not point at.

The comment names the release itself, `# v4.2.0` and not `# v4`. A publisher
moves `v4` onto each release, so a comment naming one says only which major
version a commit belongs to, hides how far behind it is, and stops being true
without anybody touching the file. The check rejects such a comment and names
the release to write instead.

The check reaches api.github.com, which means a GitHub outage fails it. That
is the accepted cost of having one check that proves the thing rather than a
local record of a proof made earlier, which would need its own verification to
be worth anything. Set `GITHUB_TOKEN` in any context where the rate limit
matters; CI passes it from `secrets.GITHUB_TOKEN`.

To roll a pin, find the release to move to, resolve it to its commit, and
write both:

```bash
gh api repos/actions/checkout/releases/latest --jq '.tag_name'
gh api repos/actions/checkout/git/ref/tags/v7.0.1 --jq '.object.sha'
```

An annotated tag answers with the tag object rather than the commit; follow it
through with `gh api repos/OWNER/REPO/git/tags/SHA --jq '.object.sha'`.
Because the comments name releases, how far behind a pin is reads off the
line itself, and the releases page says what is newer.

The `setup-deno` pin touches the Deno toolchain pin in one place.
`deno task check-deno-pins` rejects any version literal in
`.github/actions/deno-setup/action.yml` that disagrees with `mise.toml`, so
that pin's comment keeps its `v` prefix, `# v2.0.5` rather than `# 2.0.5`, and
the release is not read as a Deno version.

### TypeScript

Check the root import map and `deno.lock` together. The workspace
[checker](../../tasks/typecheck.ts) uses Deno's type checker.
[Pattern verification](../../tasks/check-row-patterns.ts) uses TypeScript
to parse static imports and re-exports. Rust checks the pattern language.
After a roll run both checks and the compiler tests.

#### The vendored type libraries

`base/static/assets/types/es2023.d.ts` is flattened from a TypeScript
checkout by `base/static/scripts/compile-type-lib.ts`. The DOM declarations
in `dom.d.ts` are maintained by hand. The JSX declarations link to
`base/pattern-language/src/dom.d.ts`. Verify the targets before changing
the [static package](../../base/static/README.md).

### esbuild

Check [felt](../../base/felt/) and [the browser test harness](../../runtime/deno-web-test/)
for consumers. After a roll build the shell with `deno task row-assets`
and run browser tests to exercise the generated code.

### Viz.js

The scripts workspace pins `@viz-js/viz` exactly. `scripts/docs-links.ts`
embeds the renderer's serialized SVG in its HTML output and records the renderer
version in that file. A renderer update can change the graph layout and the
generated bytes, so update the dependency pin and the recorded version together
and inspect the generated HTML before accepting a new release.

### `@types/node`

Nothing here imports `@types/node`, and no import map names it. It reaches the
dependency tree only because `protobufjs`, pulled in by the OpenTelemetry proto
exporters, depends on it with a `>=13.7.0` range. An open-ended range resolves
to the newest release each time the lockfile is regenerated, so this package's
version moves on its own rather than when someone decides to roll it.

Whether its globals reach a given package's type graph is not something
`deno info` will tell you. They arrive as a type-only injection rather than
through the module graph, and which packages they reach shifts with the rest of
the dependency tree and with the Deno version. At 26.1.1 under Deno 2.8.1 they
reach several package graphs, and `typeof fetch` there resolves to a type whose
`init` parameter is the union `global.RequestInit | RequestInit`. Fields such as
`signal` and `body` are not available on that union, so reading them stops type
checking. At 24.2.0 the same code checks clean, and so does 26.1.1 under Deno
2.8.3.

The practical trap is that `typeof fetch` is not a dependable way to name a
fetch-shaped value. Write the signature out instead.

CI uses the exact Deno pin in `mise.toml`. Setting
`DENO_CHECK_VERSION_LENIENT=1` lets `tasks/check.sh` accept other releases in its
supported range, so an off-pin local check and CI can disagree about what type
checks.

### Astral

Common Fabric uses the published `@astral/astral` package. The root import map
pins version 0.5.6.

#### Local compatibility code

Common Fabric keeps its application-specific browser behavior at the integration
boundary:

| Behavior | Common Fabric owner | Published Astral surface |
| --- | --- | --- |
| Query open shadow roots with `strategy: "pierce"` | `runtime/integration/astral-adapter.ts` | Raw page protocol bindings and the public `ElementHandle` constructor |
| Wait for a matching shadow element | `runtime/integration/astral-adapter.ts` | Raw page protocol bindings |
| Observe clicks and typing for presentation recordings | `runtime/integration/page.ts` | `ElementHandle`, page mouse, and page keyboard |
| Apply a default per-character typing delay | `runtime/integration/page.ts` | Keyboard's per-call `delay` option |
| Treat an already-exited browser process as closed | `runtime/integration/astral-adapter.ts` | Published browser lifecycle |
| Start and acknowledge screencast frames | `runtime/integration/page.ts` | Raw page protocol bindings |

The pierce strategy searches the whole page: everything a native query matches
in the light DOM, plus every element inside an open shadow root at any depth. It
walks in document order and searches an element's shadow tree as soon as it
reaches that element. One traversal definition is serialized into each in-page
resolver, so an immediate query and a wait for the same selector settle on the
same elements. Immediate `$` and `$$` calls perform one query. A
`waitForSelector` call observes DOM, selector state, and shadow-root changes in
the page and resolves when a match appears. The event-driven wait has no
elapsed-time deadline. Protocol shadow-root notifications cover roots attached
through a cached or replaced `attachShadow` function. Common form-control state
setters trigger a selector check directly. Closing the page rejects pending
waits and skips protocol cleanup that can no longer complete.

#### Updating Astral

Update the version in the root `deno.jsonc`, refresh `deno.lock`, and run:

```sh
deno test -A runtime/integration/test/astral-adapter.test.ts
deno fmt --check
deno lint
```

The focused integration test covers native, light-DOM, and shadow-root
selection, agreement between the immediate queries and the wait, dynamic
element and selector-state changes, shadow roots attached after a wait starts,
browser lifecycle compatibility, interaction callbacks, transformed element
coordinates, and the default typing delay.

#### Upstream history

[Astral pull request 166](https://github.com/lino-levan/astral/pull/166)
proposed shadow-root selector support on July 22, 2025. The maintainer asked for
an options-based API. The maintainer then approved the revised API, in which
the `strategy` option is either `native` or `pierce`. There was no formal
review or merge. The last discussion was July 31, 2025, and the pull request
remained open and mergeable on July 24, 2026.

The pull request's macOS check passed. Its Linux and Windows checks ended after
ten minutes in tests that depended on `example.com`. The proposed local test
server was split into
[Astral pull request 167](https://github.com/lino-levan/astral/pull/167),
which also remained open. Common Fabric does not depend on either pull request.

## Debugging dependency problems

Start with the declaration and the resolved graph:

- `deno outdated --recursive` shows the declared ranges and selected versions.
- `deno info <entrypoint>` shows the module graph for one entry point.
- `deno task check-unused-deps` reports declarations with no corresponding
  import.
- `deno task check-single-copy-deps` reports duplicate AI and OpenInference
  packages covered by the repository's central single-copy check. The
  dependency-specific sections above name checks for their other constraints.
- `deno install --frozen=true` reports when `deno.lock` no longer matches the
  import maps.

### SSL certificate failures

An environment with a missing or outdated certificate-authority bundle can fail
while Deno downloads npm packages:

```
error: Failed caching npm package: invalid peer certificate: UnknownIssuer
```

Install or update the operating system's certificate bundle:

```bash
# Debian/Ubuntu
sudo apt-get update && sudo apt-get install -y ca-certificates

# Alpine Linux
apk add --no-cache ca-certificates

# Refresh the certificate store
sudo update-ca-certificates
```
