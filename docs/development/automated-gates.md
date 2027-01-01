# Automated gates

This document describes how `deno task check` decides what to type-check, how
the trees it leaves out are recorded, and what each gate that fails CI on its
own catches. `AGENTS.md` lists the gates.

`deno task check` type-checks a hand-maintained list of paths in
`tasks/typecheck.ts` (`tasks/check.sh` owns the Deno version gate and delegates
there). The list is written by hand; its completeness is not left to hand.
`UNCHECKED_TREES` records each tree outside both the Deno and native checks
and the reason for its exclusion. `tasks/typecheck.test.ts` reads every file the repository holds
— workspace members, and the trees no member owns, such as `.claude/scripts` —
and fails, naming the files, on any module that is neither checked nor covered
by one of those entries or excluded by a manifest. That population is every
extension the checker opens, JavaScript included: `deno check` type-checks a
`.js` file carrying `// @ts-check`, so a claim stated over TypeScript alone
would be narrower than the gate it describes. A directory left out on purpose
and one left out by accident look identical in a list of paths, so the record is
what separates them: a tree nobody decided about fails the test rather than
passing in silence. Adding an exemption means adding an entry that says why.

`tasks/pattern-files.ts` assigns the [pattern files](../../patterns/README.md)
to the two checks. Deno checks the browser modules and shared contracts.
`deno task check-row-patterns` checks import boundaries and runs the Rust
compiler on every entry with its dependencies and on every native test file.
It verifies the emitted plans and checks lineage locks. `bin/cf test patterns/`
executes the tests. The root manifest excludes the read-only porting
reference in `patterns-legacy/`.

`deno task compare-row-plans` runs where a change reaches the compiler. It
compiles the patterns of the base commit with that commit's compiler and with
the changed one, and writes how the plans differ into the job summary, by kind.
Beside `patterns/` it reads the directories of `base/pattern-language/survey/`
that tests install, such as `chat-extensions`.
These also raise a warning: a label that became looser, other writers of a
field, a lock number that is no longer used, a pattern that one of the
compilers refuses, and an earlier plan that the verifier now refuses. `code`
stands for a difference that the comparison did not look into. The task fails
where it cannot compare. It also fails where a plan differs, the changed
compiler refuses a pattern or the lock of its earlier plan, or its verifier
refuses an earlier plan, and the change adds no file to
`runtime/core/compiler/plan-changes/`. The `README.md` in that folder says what
to write. The task fails as well where a file that the base has is missing or
changed, and where the closed list of `src/version.rs` beside it is not the one
of the base.

The line in the new file has to name these effects at its end where an unchanged
pattern shows them: `confidentiality relaxed`, `integrity relaxed`, `writers`,
`identifier retired`, `refused`, and `only on one side`. The last one stands for
a plan that only one of the compilers makes, so its labels and writers were
compared with nothing. An example is
`A list keeps its order. [refused, writers]`. Naming an effect is enough. It
records that the effect is intended, and nobody has to approve it. The task
prints the patterns and the line to use. Where a label of stored data becomes
looser, it also advises to wait with the merge, because a handler can be refused
when it writes back a value stored under the old label.

The task covers pull requests and local branches. On `main` it compares nothing,
because the base is then the commit itself.

`deno task check-system-patterns` checks that a server can update its own
patterns: Home, Proposals and Profile. A server saves them at its start. Where
the save is refused, it keeps the earlier version, and only its log and
`/health` say so. A test in `runtime/core/server/tests/system_update.rs`
compiles the versions of the base commit with that commit's compiler, installs
each in an empty deployment, and then updates it with the code that the start of
the changed server runs. It also makes an instance of the earlier version in a
person's own space, calls each verb that takes plain values, and lets the space
follow the update, which rewrites rows. The task fails where an update is
refused. It prints the pattern, the reason, and the fields and numbers that
differ. It runs where a
change reaches the compiler, one of these patterns or the code that saves them,
and like the comparison it finds nothing to do on `main`.

A pattern with the same plan in both commits is `unchanged`, and nothing is
saved. A pattern is `unchecked`, with a warning, where the base commit does not
have it, or where the changed server would update the earlier plan but not
install it. If the server cannot even read the earlier plan, the update is
`refused`, as in a deployment.

Two cases are not covered. A deployment can run a version from before the base
commit, for example where its last releases failed. It then skips the versions
between, and an update that the check accepts can be refused there. And a Home
can hold data that the calls of the check do not make, and that does not fit the
update. For each pattern that the update changed, the output says how many
relations had rows. The check fails if any changed pattern had no rows in any
of its relations.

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
  imports past the kernel, a section citation in the Rust decisions or
  harness that the snapshot lacks, more
  than sixty `SPEC-PENDING` markers in the files it governs (`GOVERNED_SOURCE`
  in `tasks/check-cfc-correspondence.ts`), or one naming no specs pull request. The specification is private and the snapshot is what crosses:
  `deno task cfc-spec-snapshot` regenerates it from a specs checkout, and labs
  CI never reads the specification itself. A citation written on purpose to
  something else is recorded in `EXEMPTIONS` in the task, and an entry whose
  file stopped writing its citation fails the same way
- `deno task check-host-boundary` — a workload name or fixed slot reference in
  compiled row production sources, or code in a host adapter that interprets
  plan instructions. The lanes run this SERVER-6 check on every pull request
  it reaches. It scans comments and string literals as well as code
- `deno task check-single-copy-deps`, `check-unused-deps`, `check-deno-pins` —
  dependency declarations across the workspace
- `deno task check-deno-tls` — a Deno whose TLS clients do not list the hybrid
  post-quantum key exchange X25519MLKEM768 first, or do not send their first
  key share for it; CI runs it under the Deno that `mise.toml` pins
- `deno task check-package-cycles` — two packages that import each other
- `deno task check-dependency-direction` — a production import that runs against
  the order in `AGENTS.md`, "Pace Layers": from a package to one in a later
  layer, or from a pattern to one in a later category
- `deno task check-completion-slots` checks the Rust CLI's value-taking
  arguments against Clap's hints, enumerated values and the explicit
  classifications in `runtime/core/cf/tests/support/surface.rs`.
- `deno task check-command-docs` checks the public leaf commands in the
  same tree against their help and [manual](cf.md).
- `deno task check-test-topology` checks each test surface against the lane
  suites and their explicit exclusions. `FROZEN_CELL_PACKAGES` in
  `tasks/test-topology/unit.ts` keeps Cell tests and measured sets out of
  the lanes. The runtime's Rust tests, its native and pattern tests and its
  checks are suites in `tasks/test-topology/cargo.ts` and
  `tasks/test-topology/native.ts`.
- `deno task check-action-pins` checks the release named beside each external
  action against its pinned commit.
- `deno task check-ruling-markers` validates compiled row ruling markers.
- `deno task check-key-creation` — production code that makes an Ed25519 or
  P-256 key: through WebCrypto's `generateKey()` or
  `importKey()`, through Node's `generateKeyPair()`, `generateKeyPairSync()` or
  `createPrivateKey()`, or by importing `@noble/ed25519` or the Ed25519,
  NIST-curve, generic Edwards-curve, generic Weierstrass-curve or WebCrypto
  modules of `@noble/curves`, or `tweetnacl`. Every principal's keys come from
  `base/identity`, which signs with ML-DSA-65 keys
  (`docs/specs/hybrid-identity.md`); a key made elsewhere would sign with a
  forgeable algorithm alone. Tests are exempt, by name or by the
  `test` Git attribute
- `deno task check-test-aliases` — a test-identity alias line that was edited or
  removed rather than appended, mapped an identity twice, or formed a cycle. The
  lines live under `tasks/test-identity-aliases/`, in files named after the last
  path segment of the test file they cover, so that renames in test files of
  different names do not meet in one file
- `deno task work-limits` — a main action in Topics, FabriChat, Lunch Poll or
  Home that needs more database work, messages or bytes than its limit in
  `runtime/client/bench/work-limits.json`. A change that needs the extra work
  raises the limit with `--update`. [Benchmarks](BENCHMARKS.md) says what the
  check counts and what it does not see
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
`tasks/repository-files.ts` makes that choice for this gate, and for
`deno task test-gap`.

The detail behind each of these lives in `.claude/rules/`, one file per kind of
file it governs. Claude Code loads the matching rule on its own when it reads a
file the rule names. An agent without that mechanism can read the rule directly
— they are ordinary Markdown, and `.claude/rules/README.md` says which covers
what.
