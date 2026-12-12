# Adopting test-run records in another repository

This guide is written for an agent implementing the test-run record
system — designed in [an archived
plan](../history/plans/test-run-telemetry.md) — in another repository of
the organization. The storage, schema, library, and personal keys already
exist; an adopting repository adds its own identities, producers, and relay
and leans on everything shared.

## What already exists to lean on

- **The store**: the `cf-ci-metadata` bucket, publicly readable under each
  repository's `<repo>/test-records/` and `<repo>/test-selection/` dataset
  areas. The infra repository's `tofu/test-records` root manages the
  areas, one pair per reporting repository. They are public even for a
  private repository, so its test names and file paths become public too.
  A repository names its store in its `Repository` value, and
  `commonfabricStore()` in `@commonfabric/ci/record-store`, the shared store
  of the organization, gives `commonfabric/<repo>` its areas, so no two
  repositories of the organization are handed one area.
- **The record schema and library**:
  `@commonfabric/test-support/records` in this repository — the identity
  with three required parts and an optional variant, the NDJSON line codecs
  with untrusted-input validation, the spool lifecycle with kernel-released
  locks, the reader that turns the results a test process spools into
  records, the create-only store client, and the validating reader. Vendor or import it rather than reimplementing; the schema version
  (`v1` in object paths) is shared across repositories.
- **Personal keys**: scoped to people, not repositories. The minting
  workflow here creates a person's
  `<repo>/test-records/submissions/local/<username>/` folder in the records
  area, as `commonfabricStore()` derives it, of every repository that
  `REPORTING_REPOSITORIES` in `tasks/test-records-config.ts` lists, at the
  moment it mints. A key minted before a repository joined that list has
  no folder in its area, and its holder runs
  `deno task test-records-key setup --rotate` to get one that does. The
  lease janitor counts pull-request activity in every repository on the
  same list.
- **The continuous-integration machinery**: the workspace package
  `@commonfabric/ci` (`base/ci`) in this repository holds the relay, the
  compactor, the records report, and, for a repository that declares a test
  topology, the lanes, the coverage gate, and the test-selection publisher.
  None of it is particular to a repository. A repository describes itself
  with one `Repository` value (`@commonfabric/ci/repository`), or the part
  of one an entry point reads; this repository's is `LABS` in
  `tasks/ci-repository.ts`.

## What the adopting repository adds

1. **An infra entry.** Add the repository to `relay_repositories` in the
   infra repository's `tofu/test-records` root: its short area name, its
   immutable numeric GitHub id, the path of its relay workflow file, and
   the paths of its test-selection publisher and compaction workflow files
   if it has them. Applying creates the dataset folders, one keyless
   identity for each of those workflow files, each pinned to that file on
   the default branch with create-only access to its own folder, and the
   repository's Actions variables naming those identities. That root's
   README, under "Adding a repository", lists the variables. None of them
   names a store: the store is the repository's `Repository.store`, which
   `commonfabricStore()` builds from its name. The identities exist before
   the workflow files do, and nothing can use one until its file is on the
   default branch.
2. **Its place in the key tooling here.** Append the repository to
   `REPORTING_REPOSITORIES`, which puts its records area in the minting
   workflow's folder list, `DATASET_PREFIXES`, and add it to the
   `repositories` of the janitor workflow's GitHub App token, which a test
   holds to that list. The repository's name after the organization must
   be its area name in infra. The janitor searches each repository on its
   own, and a search of a repository its token cannot read fails, which
   leaves alone every key holder with no activity elsewhere. A private
   repository therefore needs that token. Land this after the infra apply:
   until then the broker cannot grant anything on the new area's folders,
   so every mint fails.
3. **A canonical `repo` constant.** The context line carries the canonical
   repository name as a constant owned by the adopting repository's
   tooling — never derived from git remotes, which clones and forks get
   wrong. See `tasks/test-records-config.ts` here for the shape.
4. **A relay workflow.** A `workflow_run` follower on the workflows that
   run tests, in two jobs: one holding no credential that decides whether
   the run ships, with the `test-records-relay-decide` composite action, and
   one holding `id-token: write`, run only where the first said yes, that
   authenticates against the repository's own provider, downloads every
   `test-records-*` artifact of the triggering run, and ships one object per
   artifact with deterministic names, with the `test-records-relay`
   composite action. Copy `.github/workflows/test-records-relay.yml`, which
   uses both actions from the checkout of the default branch, and an entry
   point like the `records-relay` tool of `tasks/ci.ts`,
   which hands `main` from `@commonfabric/ci/records-relay` the
   repository's `RecordsRepository` value: its name, store, and alias
   directory, the part of its `Repository` the relay reads. The tool holds
   the store's write credentials, so it loads that subset alone and nothing
   of the repository's topology. The only repository-specific parts are
   that value and the watched workflow names. The relay, publisher, and
   compactor hold write access to the store, so run their composite actions
   (`test-selection-publish`, `test-records-compact`) only from the checkout
   of the default branch, as `base/ci/README.md` states, and only on runners
   that take one job each and are then discarded: GitHub's hosted runners,
   or a self-hosted fleet built that way.
5. **An identity table.** For each test surface: its kind, its scope, what
   its runner reports as the name, and any non-default configuration that
   needs a separate variant. Keep the default configuration unmarked. Hold
   the line on the rules that keep identities durable — names from the
   runner, shard labels never in identity, file paths only where the file
   genuinely is the test.
6. **Producers.** Three classes cover every surface:
   - Deno test files: register every test through
     `@commonfabric/test-support/test`, which writes how each test went
     into the spool `CF_TEST_RECORDS_DIR` names, each test file named
     relative to the working tree `CF_TEST_ROOT` names. The lane sets both
     for every command a suite hands it. The runner that starts the tests
     reads those lines back with `readResults`, placing each file's under a
     kind and scope, and gets one record per test. A group (a `describe`, or
     a test that runs steps) becomes a record only when it failed on its own
     account, as the record spec's "CI movement" section describes.
   - Harnesses with per-result callbacks: append through the library's
     `FragmentWriter`, gated on `CF_TEST_RECORDS_DIR`.
   - Command-level checks: declare them as the checks of a suite
     `commandSuite()` (`@commonfabric/ci/suite`) builds, and the lane
     records each from its command's exit status.
   Each job points `CF_TEST_RECORDS_DIR` at a workspace spool, naming
   the workspace's real path as `CF_TEST_ROOT` in the same step, and ends
   with the credential-free gather-and-upload step, `if: always()`. Set the
   step's `variant` input only for a stable non-default configuration whose
   history must remain separate.
   The relay checks out its parser from the default branch. Land support for
   a new optional record field before a later change starts emitting it from
   test workflows. An older relay drops an unknown field before writing the
   create-only store object.

   This repository does not wire its own surfaces this way: each is a suite of
   its test topology, and the lanes that run the suites gather and mark every
   record before the ship step ([covering a new test
   surface](test-records.md#covering-a-new-test-surface)). An adopting
   repository without such a topology uses the ship step's own inputs.
7. **Local ownership.** The task entry points that people actually run
   stamp a spool when the personal key the lookup picks exists (the file
   `CF_TEST_RECORDS_KEY_FILE` names; with it unset, the one the key tool
   installs; with it empty, none), ship it at the end, and sweep the spool
   root for orphans. `./records-local` of `@commonfabric/ci` is that
   lifecycle, handed the repository's `RecordsRepository`, its
   `topology()`, and the `KeyNames` its key broker names. Shipping turns the
   results files a spool holds into records, as a lane running each test file
   would. A TypeScript entry point calls `startRunRecording()` and
   `finishRunRecording()` around its run, as `tasks/run-recorded.ts` here does,
   and any other wraps its command in the module's `main()`: the repository adds
   a `records-local` tool to its own dispatcher that calls
   `main(args, { repository })` with its `LocalRepository`, as cfs does, and
   wraps a command as `<dispatcher> records-local -- <command...>`, which runs
   it in the dispatcher's working directory. Shipping comes before the process
   exits, since nothing ships a spool whose owner exited first but a later
   sweep. `./records-key` is the key tool, handed a `KeyBroker` naming labs'
   minting workflow, the branch it runs from, and the command the repository's
   people type to run the tool (`LABS_KEY_BROKER` in
   `tasks/test-records-config.ts` here), so the key tool works from the checkout
   of every reporting repository and mints the same key in each.

## The rules that are not optional

- Records carry public material only: no usernames, hostnames, tokens, or
  log text. This is what keeps the store publicly readable.
- A reporting failure never fails a run, and every shipper makes exactly
  one attempt; deterministic object names make retries a collision
  instead of a duplicate.
- Test jobs never hold store credentials. Team members' fork pull
  requests must report, and only the artifact-plus-relay shape does
  that; the relay's member-list gate is what keeps everyone else's fork
  runs out of the store.
- Every test finishes within sixty seconds in CI, not counting setup.
  Name the violators before wiring them in, and split containers rather
  than recording them as one slow test.
