# Automated gates

This document describes how `deno task check` decides what to type-check, how
the trees it leaves out are recorded, and what each gate that fails CI on its
own catches. `AGENTS.md` lists the gates.

`deno task check` type-checks a hand-maintained list of paths in
`tasks/typecheck.ts` (`tasks/check.sh` owns the Deno version gate and delegates
there). The list is written by hand; its completeness is not left to hand.
`UNCHECKED_TREES` beside it records every tree the list leaves out together with
the reason, and `tasks/typecheck.test.ts` reads every file the repository holds
— workspace members, and the trees no member owns, such as `.claude/scripts` —
and fails, naming the files, on any module that is neither checked nor covered
by one of those entries or excluded by a manifest. That population is every
extension the checker opens, JavaScript included: `deno check` type-checks a
`.js` file carrying `// @ts-check`, so a claim stated over TypeScript alone
would be narrower than the gate it describes. A directory left out on purpose
and one left out by accident look identical in a list of paths, so the record is
what separates them: a tree nobody decided about fails the test rather than
passing in silence. Adding an exemption means adding an entry that says why.

The compiled patterns in `patterns/` have their own type-check group with
the JSX declarations from `@commonfabric/pattern-language`. Their tests
run with `bin/cf test patterns/`. The root manifest excludes the read-only
porting reference in `patterns-legacy/`. Connector sources have a separate
Cell compiler check through `deno task cfcheck`.

The reasons that do not name another gate say what a tree _is_ rather than
asserting a property of each file in it. That is why the four above are
described as corpora and as an ambient environment: none is a set of modules the
repository builds, which is what earns the exemption. Individual files in them
may well compile alone, so a reason claiming that none of them does would be
false the moment one did — a universal quantifier over a corpus is the shape to
avoid when writing one of these.

Patterns are the exception `deno task check` does not own. It lists some pattern
directories and checks them through the automatic-JSX environment the rest of
the tree uses, but patterns compile under a different (classic-`h`) JSX runtime,
and the two disagree on some advanced pattern types. `deno task cfcheck` (the
`cfcheck` suite of the test topology) type-checks every pattern in the JSX and
runtime-type environment they actually compile under, and is the authoritative
pattern type-check.

Each of these gates fails CI on its own, and none of them run as part of
`deno task check`:

- `deno task check-no-waitfor` — an integration test that imports the polling
  `waitFor`. It reads only `integration/` directories in packages, so its
  green says nothing about a poll in a unit test
- `deno task check-bench-workflow` — a benchmark file the dashboard names by
  path that `.github/workflows/benchmarks.yml` no longer runs, or a workflow
  that stopped checking the report it uploads. The dashboard's machine factor
  and its key benchmarks tile each rest on a benchmark named outright, and a
  name that reaches nothing costs a chart its series without failing anything
- `deno task check-docs` — a TypeScript block under `docs/` that stopped
  compiling
- `deno task check-docs-history-index` — an entry in `docs/history/INDEX.md`
  that is wrapped, duplicated, or points at nothing, or a document in that tree
  that no entry covers
- `deno task check-conflict-markers` — an unresolved merge-conflict marker left
  in a file, which `docs/` has no other mechanical gate against
- `deno task check-control-characters` — a literal control codepoint below 0x20,
  other than newline, in tracked source. Written as an escape (`\x00`, `\t`) the
  string is identical; written as the byte, a single NUL makes the whole file
  read as binary, so `grep` skips it silently
- `deno task check-test-shuffle` — a command that starts a test runner without a
  seed to shuffle its order by. Every test run reorders its tests, so that a
  test needing another test to have run before it fails on a schedule rather
  than when somebody happens to move a test. A `deno test` takes
  `--shuffle=$(deno task -q test-seed)`, and one that TypeScript builds as an
  array of arguments takes `shuffleFlag(shuffleSeed())` in that array; a runner
  this repository owns either shuffles in its own code or forwards that flag,
  and each is recorded in the task with which of the two it does. A runner
  whose order is the test — a scenario whose every step acts on what the step
  before it left — is recorded there too, with that reason
- `deno task check-skill-facts` — a path or import cited by a skill, an
  `AGENTS.md`, a rule, or a hook script under `.claude/scripts/` that stopped
  resolving
- `deno task check-address-examples` — a cell address written into a document, a
  skill, or a source comment that the reference parser refuses. A grammar change
  retires a spelling and says nothing about the places teaching it, so the
  tree's examples are held to the parser itself. A string written on purpose —
  the retired form quoted as retired, a spelling of the shell's page URL, a
  grammar line — is recorded in `EXEMPTIONS` in the task, naming the file, the
  string and the reason, so nothing a scanned file says can exempt itself. It
  fails the other way round too, on an entry whose file no longer writes its
  string. `tasks/check-address-examples.ts` states what counts as an example
- `deno task check-cfc-correspondence` — the runtime's claim about which
  Contextual Flow Control specification it implements, held to the snapshot
  committed at `tasks/spec-snapshot.json`: a kernel
  function whose `@spec` header hash the snapshot no longer carries or that
  imports past the kernel, a manifest row in
  `runtime/runner/src/cfc/kernel/manifest.ts` naming a function the snapshot
  lacks or a kernel symbol that does not exist, a `missing` row whose
  `decidedToday` names a symbol its file does not declare at top level, or a
  file that does not exist, a `§` citation in
  the CFC sources (`CITATION_SOURCE`, the runner's and the memory package's)
  naming a section the specification has not, or more
  than forty `SPEC-PENDING` markers in the files it governs (`GOVERNED_SOURCE`
  in `tasks/check-cfc-correspondence.ts`), or one naming no specs pull request. The specification is private and the snapshot is what crosses:
  `deno task cfc-spec-snapshot` regenerates it from a specs checkout, and labs
  CI never reads the specification itself. A citation written on purpose to
  something else is recorded in `EXEMPTIONS` in the task, and an entry whose
  file stopped writing its citation fails the same way
- `deno task check-host-boundary` — a workload name or fixed slot reference in
  compiled row production sources, or code in a host adapter that interprets
  plan instructions. The Compiled row core workflow runs this SERVER-6 check
  on every pull request. It scans comments and string literals as well as code
- `deno task check-single-copy-deps`, `check-unused-deps`, `check-deno-pins` —
  dependency declarations across the workspace
- `deno task check-package-cycles` — two packages that import each other
- `deno task check-dependency-direction` — a production import that runs against
  the order in `AGENTS.md`, "Pace Layers": from a package to one in a later
  layer, or from a pattern to one in a later category
- `deno task check-completion-slots` checks the Rust CLI's value-taking
  arguments against Clap's hints, enumerated values and the explicit
  classifications in `runtime/core/cf/src/surface.rs`.
- `deno task check-command-docs` checks the public leaf commands in the
  same tree against their help and [manual](cf.md).
- `deno task check-test-topology` checks each test surface against the lane
  suites and their explicit exclusions. `FROZEN_CELL_PACKAGES` in
  `tasks/test-topology/unit.ts` keeps Cell tests and measured sets out of
  the lanes while Deno resolves the harness imports. The compiled row
  workflow runs the harness kit, row adapter, native patterns and browser
  tests. The workspace type check still covers the harness.
- `deno task check-action-pins` checks the release named beside each external
  action against its pinned commit.
- `deno task check-ruling-markers` validates compiled row ruling markers.
- `deno task check-key-creation` — production code outside `base/identity`
  that makes an Ed25519 or P-256 key: through WebCrypto's `generateKey()` or
  `importKey()`, through Node's `generateKeyPair()`, `generateKeyPairSync()` or
  `createPrivateKey()`, or by importing `@noble/ed25519` or the Ed25519,
  NIST-curve, generic Edwards-curve, generic Weierstrass-curve or WebCrypto
  modules of `@noble/curves`, or `tweetnacl`. Every principal's keys come from `base/identity`,
  which signs with ML-DSA-65 keys and keeps Ed25519 only for identities made
  before them (`docs/specs/hybrid-identity.md`); a key made elsewhere would
  sign with a forgeable algorithm alone. Tests are exempt, by name or by the
  `test` Git attribute
- `deno task check-test-aliases` — a test-identity alias line that was edited or
  removed rather than appended, mapped an identity twice, or formed a cycle. The
  lines live under `tasks/test-identity-aliases/`, in files named after the last
  path segment of the test file they cover, so that renames in test files of
  different names do not meet in one file
- `deno task check-iframe-bundles` — a committed `guest.js` that differs from
  the bundle its sibling `guest.ts` or `guest.tsx` builds. The gate checks
  compiled guests under any pattern name in `patterns/`, excluding baselines.
  Each bundle needs exactly one guest source beside it. Its source map must
  show that the connection code from `@commonfabric/pattern-language/guest`
  contributes to the emitted script. A type-only import disappears at build
  time and fails this check. Changes to the guest module, its package manifest,
  or other inlined dependencies can make a committed bundle stale.
  `tasks/iframe-guest-bundles.ts` defines the `deno bundle` command. The gate
  freezes the lockfile, compares the output byte for byte, and writes nothing.
  A Deno upgrade can also change the output. Run `deno task bundle-iframe-guests`
  to rebuild stale bundles in place.

`check-test-aliases` reads the merge base of `HEAD` with a base revision,
which an argument names. A pull request's lanes name the pull request's
base. A run that names none, such as a run on the default branch or a local
run, uses `upstream/main` where the checkout has it, which is where a fork's
pull request is based, and `origin/main` otherwise. CI's checkouts have no
`upstream`, so there it is `origin/main`. `defaultBase` in
`tasks/repository-files.ts` makes that choice for this gate, for
`deno task test-gap`, and for `deno task refresh-fabrichat-rehearsal`.

The detail behind each of these lives in `.claude/rules/`, one file per kind of
file it governs. Claude Code loads the matching rule on its own when it reads a
file the rule names. An agent without that mechanism can read the rule directly
— they are ordinary Markdown, and `.claude/rules/README.md` says which covers
what.
