# Test-run records

When recording is enabled, a top-level test run produces one record per test.
Each record contains the test's identity, outcome, and duration. The run ships
those records with its context to a public store. A repository test that drives
a harness as a library over fixture files produces its own record, not records
for the fixture runs.
[The spec](../specs/test-records.md) is the contract (identity
rules, line formats, store guarantees, trust boundaries), and the
reasoning that produced it is in [the archived
plan](../history/plans/test-run-telemetry.md). This document is how the
running system is operated: what gets recorded, the environment surface,
how to opt a workstation in, and how to read the data.

## What a record is

A test's identity has three required parts: **kind** (`unit`, `browser`,
`pattern`, `integration`, `typecheck`, `lint`, `format`, `gate`), **scope**
(the owning workspace member, or `repo`), and **name** (whatever the test's
own runner reports — a describe chain, a pattern file path, a task name,
a script step). An optional **variant** separates the same test running
in a non-default configuration. The default configuration is unmarked. The
server-execution deployed-topology lanes use stable `default` and `opposite`
roles. `default` follows the first-party constant and stays unmarked;
`opposite` uses `server-execution` when it resolves ON and
`server-execution-off` when it resolves OFF. Which posture is unmarked
follows the constant (the registry's summary table states it); each marker
is the continuous history of its posture whenever that posture is not the
default, across flips in either direction. `deno task integration` marks the
records of a package that runs against servers the same way. The single-process
default suites (the unit suites, `cf test`, the no-server `pattern-unit` suite)
never read that default and stay ambient-OFF, so they are unmarked for the older
reason: the flip does not reach them (`docs/specs/test-records.md`). One record
is one JSON line; one uploaded object is a run's context line followed by its
record lines. The schema, the line codecs, and their validators live in
`base/test-support/src/records/`.

Records carry only public-repository material: names, hashes, durations. No
usernames, hostnames, tokens, or log text — that discipline is what makes
the store publicly readable, and the schema validators drop anything else
at every read boundary. Publicly readable means the whole internet:
branch names, agent labels, and test file paths relative to the run's root in
records are world-visible, the same as the repository itself. A branch
whose name should not be public should not report from a workstation.

Renaming a test renames its identity and splits its history. When the
continuity matters, append a line mapping the old identity to the new one
with the date. The line goes in `tasks/test-identity-aliases/`, in the file
named after the test file that holds the test: a rename in
`runtime/runner/test/link-utils.test.ts` is a line in
`link-utils.test.ts.jsonl`, and a test file with no alias file yet gets a
new one. Only the last path segment names the file,
so test files of one name share one, and a test file that moves keeps the
one it has. An identity no test file holds, such as a gate, takes the name of
the file that names it: a coverage gate's line is in `coverage-gates.ts.jsonl`,
after the module that builds the gates' identities. A line mapping a whole
scope, for a package rename, goes in
`whole-scope.jsonl`. A line mapping a moved directory or file to its new path
goes in `moved-paths.jsonl`. It renames every identity whose name holds that
path, such as a pattern test's file or an item that `deno task cfcheck` reports.
It also moves the file a record names, so a unit test whose name holds no path
is still found in the file it moved to. Date a path line later than the day the
move lands, so that it applies to every record made before the move:

```json
{"date": "2026-12-01", "from": {"p": "packages/runner"}, "to": {"p": "runtime/runner"}}
```

Every reader takes the directory as a single set of
aliases, so which file holds a line changes nothing about what it means;
the division keeps two changes that rename tests in different test files
from appending to the same file, and so from conflicting when they merge.
Two renames that land in one alias file — the same test file, or test files
sharing a last path segment — do still append to it, and `.gitattributes` gives
the directory's files the `union` merge driver, which keeps both sides' lines
rather than raising a conflict. Keeping both is usually right, and the merge is
then silent.

A silent merge is not evidence that the result is good. The driver settles only
the hunks it has to resolve, and the merge behaves normally everywhere else, so
it can drop a line one side deleted, and it can leave two copies of a line both
sides appended. `deno task check-test-aliases` judges whatever the merge
produced, and its message names what broke. Read that message rather than
assuming which case you are in. A run that finds nothing means the rules it
checks hold, which is less than the aliases saying where every test went.

Resolve what the gate named on your branch, rather than in the file's history.
The gate takes its merge base against main, so in the merge commit GitHub builds
to test a pull request, every line already on main counts as committed: a line
the merge dropped goes back, and the line you can still change is one your
branch added.

`deno task check-test-aliases` holds the directory to append-only,
no-double-mapping, acyclic rules: each file only ever grows, none goes
away, and no identity is mapped twice across all of them. It also fails a
line that does not parse, naming the file and line, and anything no reader
would load: an entry of the directory other than a `.jsonl` file directly
inside it, or a `test-identity-aliases.jsonl` beside the directory, whose
lines belong in the files inside. It measures what changed from the merge base
with a base revision; `docs/development/automated-gates.md` says which revision
that is when none is named. The same rename applies to every variant.

## The environment surface

- `CF_TEST_RECORDS_DIR` — the active run's spool directory. Producers
  append record fragments here; when it is unset, recording is off
  everywhere. A CI lane job sets it to a workspace directory, and the lane gives
  each batch execution a spool of its own in the lane's working directory; local
  entry points set it themselves when they own a run. Never point two concurrent
  runs at one directory by hand — each run owns its own spool.
- `CF_TEST_ROOT` — the absolute path of the root of the working tree the run
  tests, with every symbolic link resolved. Whatever sets `CF_TEST_RECORDS_DIR`
  or `CF_TEST_SKIP_LIST` for a test process sets it beside them: a CI job to its
  workspace's real path, `$(pwd -P)`, in the step that names its spool, since
  an expression cannot resolve a link; the lane to its own root; and a local
  entry point that owns a run (`deno task run-recorded`, `records-local`),
  `deno task test` for each package, and `deno task integration` to the
  directory they run in, whichever directory the commands they run start in;
  for a task of the root manifest, that is the repository's root, whichever
  member directory it was typed in. The test module,
  `@commonfabric/test-support/test`, the pattern runner behind `cf test` and the
  browser harness `deno-web-test` each name a test file relative to it, never by
  climbing to a `.git`, so a repository that runs them from another checkout,
  such as a vendored copy of this one, records its own files under their own
  names. Each compares the paths as written, reading nothing of the root, and
  each asked to record (or, for the test module, to skip) with no root, or given
  a test file the root does not hold as written, refuses to run. Each package's
  test task lets its tests read it, as it does the other two.
- `CF_TEST_RECORDS_KEY_FILE` — the path of a personal reporting key (see
  below). Unset, it defaults to the key `deno task test-records-key setup`
  installs, `~/.config/commonfabric/test-records-key.json` (or under
  `$XDG_CONFIG_HOME/commonfabric/` when that variable is set and not
  empty), so nothing
  needs to set it. Set, it replaces that default: a run uses the file it
  names, and records nothing, with a warning, when that file is missing.
  The key a run finds is the local opt-in: with one, `deno task test`,
  `deno task integration`, and `deno task run-recorded` stamp a spool,
  ship it when the run ends, and sweep any orphaned spools a killed run
  left behind. Because the
  default is a file rather than a variable, it reaches every run on the
  workstation, an agent's included, however the run was started, as long
  as the run sees the same `XDG_CONFIG_HOME` that setup did. Set the
  variable to the empty string to turn recording off while a key is
  installed. One key file serves every repository that records local runs.
- `CF_TEST_SKIP_LIST` — a file naming the tests this invocation is not to run,
  keyed by test file and by name. The test module,
  `@commonfabric/test-support/test`, reads it as each test file loads and
  registers a listed test as ignored rather than dropping it, so a skipped test
  appears in the run's output and its results as skipped instead of
  disappearing. A name enclosing others, such as a `describe`, skips every test
  it encloses, and a `describe` none of whose tests will run does not run its
  `beforeAll` or `afterAll`. A step the list names runs anyway wherever its test
  runs, since the steps before it may have set up what it reads. The results
  mark what the list named as listed, and a lane ships no record of a test it
  listed because its plan gave the test to another lane, or to none. A test a
  configuration declares unavailable is listed by every lane that opens its
  file, and its skip is recorded by the lane its plan gave it to. An identity
  the file does not name runs, so a test added or renamed since the list was
  built runs. A list that cannot be read, or that is not a skip list, stops the
  test file from loading, since running everything is not what was asked.
- `CF_TEST_RECORDS_VARIANT` — the variant the CLI's shell scripts mark their
  records with, and the test module its results. `deno task integration` sets
  it for the packages it runs, empty for the default configuration. The
  `test-records-ship` action reads the same name as its fallback, in a job's
  environment.
- `CF_TEST_AGENT` — an opaque label for the operating agent, recorded
  verbatim in the run context. Set it to tell one agent from another, or
  one checkout of a fleet from the next; it is never required. Left
  unset, a run started by an agent is still labeled, by the harness that
  started it — `claude-code`, `cursor`, `codex`, or `agent` for anything
  that announces itself only as one. A person's own terminal carries
  none of those, so their runs stay unlabeled, and a consumer that wants
  human runs alone reads the ones with no `agent` field.
- `CF_TEST_RECORDS_SPOOL_ROOT` — overrides the per-user spool root, which
  is otherwise under the user cache directory
  (`~/.cache/common-fabric/test-records`). The root is deliberately not in
  the temporary directory: a spool must survive a reboot to be swept.

Where records go is not read from the environment. Every repository's record
store is the `store` of its `Repository` value. A repository of the
`commonfabric` organization builds it with `commonfabricStore()` in
`base/ci/src/record-store.ts`, the organization's shared store: a repository
named `commonfabric/<key>` keeps its records in the `<key>/test-records` dataset
area of the `cf-ci-metadata` bucket, and its manifests in the
`<key>/test-selection` area beside it. This repository's name is `REPO` in
`tasks/test-records-config.ts`, so its areas are `labs/test-records` and
`labs/test-selection` (`LABS_STORE` there), and a workflow and a workstation
both write and read there.

The machinery that moves and reads records in continuous integration, the lanes,
the relay, the compactor, the report and the test-selection publisher among it,
is the workspace package `@commonfabric/ci` (`base/ci`), and so are a local
run's lifecycle (`./records-local`) and the key tool (`./records-key`). A
repository describes itself to it with one `Repository` value
(`base/ci/src/repository.ts`), and this repository's is `LABS` in
`tasks/ci-repository.ts`, which its entry scripts under `tasks/` hand the
package. [The test-selection guide](test-selection.md#where-the-machinery-lives)
says what that value holds.

## Getting a key

A key is what lets a person's local runs report. Everyone who works in
this repository regularly is encouraged to set one up; it takes a
couple of minutes, and every run it records makes the shared history
more useful to everyone. A key stays active while its holder has recent
pull-request activity (see below), so it fits best once you are
contributing regularly. There is no need to set one up for a first
change or an occasional fix: local tests run identically without a key,
and you are welcome to set one up whenever it suits you.

With commit access the whole path is self-service. Without it, the path
is the same command plus one workflow run that a team member will start
for you, described below. If you don't have commit access, CI does not
record your pull requests' runs, so a key is how your runs join the
history.

A key takes only a GitHub identity, and one command:

```
deno task test-records-key setup
```

makes a key pair on your machine, dispatches the minting workflow to
register the public half, watches until Google accepts the key, and
installs the key file with owner-only permissions where test runs look
for it. Every test run started after that records, an agent's included.
The command writes no shell profile or agent configuration, beyond
keeping pointed at the key the lines an earlier version of it wrote
there. When `CF_TEST_RECORDS_KEY_FILE` is set in the environment the
command runs in and names another file, the command says so, since test
runs use what the variable names. Rerun the command, with `--rotate` or
without, and it takes up the key it already made rather than making a
second one, which is what makes an interrupted setup resume. Asking
again for a key that is already registered does not add it twice.

The command signs in to GitHub with the first token that works of
those in `GH_TOKEN`, in `GITHUB_TOKEN`, and stored by the `gh` command
line for github.com, so a stale token left in a variable does not hide
a working `gh` sign-in. When none works, it names each token GitHub
refused and the status it answered with.

The workflow the command dispatches belongs to the key broker its
repository names, which for labs and every repository that reports is
labs' own `test-records-mint.yml` (`LABS_KEY_BROKER` in
`tasks/test-records-config.ts`), so the command and the key it installs
are the same from any of their checkouts. The dispatch is the
authorization check, which is why it takes write access to labs. With a
token that can only read, the command prints the workflow page to open
in a browser, and the three values to fill in there, then follows the
newest run of the workflow since the key was made whose title is
"Register reporting key for" and the login. A run that fails is reported
with a link, and the command goes on waiting for the person to start it
again; a run another of their machines asked for at the same time would
be followed as readily. The wait has no bound, since a run takes as long
as it takes; Ctrl-C stops watching, and `deno task test-records-key
setup` picks up where it left off. Run it on a workstation that already
holds a working key and it says which key test runs use rather than
making a second one, unless a key it made is still waiting to be
accepted, or the one installed was made somewhere else and delivered,
which it replaces.

The key file lives in `~/.config/commonfabric/` (or
`$XDG_CONFIG_HOME/commonfabric/` when that variable is set), and a key
not accepted yet waits beside it as `test-records-key.json.pending`. A
workstation that holds its key in the `~/.config/common-fabric/`
directory is moved by whichever key tool command runs next there. The
key file goes to the new directory, the profile line this tool wrote,
and every harness entry naming the old path, are rewritten to name it,
and the old directory is removed once it is empty. A shell started
before the move still names the old path, and the uploader follows that
path to the key's new place. A key file that already exists in the new
directory is kept, and its counterpart in the old directory is reported
and left in place until `uninstall` removes both. Files named
`test-records-identity.json`, `test-records-pending-identity.json` or
`test-records-key.json.new` in either directory are removed, since no
key is delivered.

Starting the workflow takes write access, so for someone without commit
access a team member starts it for them. The person signs in with `gh
auth login` (setup needs a GitHub login before it does anything else),
runs `deno task test-records-key setup`, and sends a team member the
certificate, the username and the revoke value the command prints. None
of them is secret, so any channel will do. The team member opens the
workflow page, chooses "Run workflow", and fills in the three. Whoever
holds the private half of that certificate can then report as that
login, so the team member first makes sure that the username is the
asking person's own GitHub login. The workflow cannot: the certificate
names the login too, which catches a value copied wrongly, but whoever
made the certificate chose the name. A revoke value of `all` revokes
every key that login had when the certificate was made, so the team
member also checks that the person meant it. The person's waiting
command installs the key once it is registered. The dispatch log records
who started the workflow for whom.

`request` and `collect` are the same path in two invocations, for
somewhere a watching command is unwanted — a shell without a terminal to
interrupt, or a key registered on a different day than it was asked for.
Like `setup`, `request` leaves a working key made on the machine alone:

```
deno task test-records-key request
deno task test-records-key collect
```

The private half of the key never leaves the machine that made it, so
nothing secret is sent, published or logged on the way. The machine
writes its whole key file before it asks for anything: it knows which
account its login reports as, and the id Google gives an uploaded key is
the SHA-1 of the text it was uploaded as, which is the certificate in
PEM. The workflow takes the certificate, checks that it is of an RSA key
of at least 2,048 bits and names the login, and uploads it to the
person's service account. If Google gave the key any other id the
workflow would take the upload back and fail. The certificate does not
expire; a key ends when it is revoked.

Keys stay valid while you stay active: a daily janitor disables the
accounts of people with no pull-request activity for a month, in any
repository that reports test records, and re-enables them when they
return — the same key file simply starts working again.

One key reports to every repository that records tests (this one and
cfs). A key gets its folder in each of them when it is registered, so a
key registered before a repository joined cannot write there; `deno task
test-records-key setup --rotate` makes one that can.

Each machine holds a key of its own, so a second machine runs setup the
same way the first did. The workflow revokes the key a new one replaces:
the key installed on the machine that asked for it, which `deno task
test-records-key setup --rotate` replaces, and none on a machine with no
key yet. It adds the new key first and then revokes the old one, and the
machine, which holds the old key, installs the new one once Google
accepts it and refuses the old. The keys of the person's other machines
go on working. After a leak, `deno task test-records-key setup
--everywhere`, run on the machine the key leaked from, makes that
machine a new key and revokes every key of that login made before it.
Then the keys go first, so that Google accepting the new key shows they
have gone. To run it on another machine instead, first run `deno task
test-records-key uninstall` on the one the key leaked from, which also
drops a key still waiting there. Each other machine then runs setup
again to get a new key. A request left unfinished spares the keys made
after it when it is taken up again. A key waiting to be accepted is kept
with what was to be revoked for it, so any of the commands takes up the
same request, except a rotation everywhere, which always makes a new
key. The workflow runs one login's registrations one at a time, so a
revocation of every key never runs while another registration is going.
They start in the order they began to wait, though GitHub does not
guarantee that order. A leaked key that nobody knows about lives until
its machine rotates, a rotation everywhere, or the ten-key limit; a team
member can register a key for someone without revoking theirs, which
only the dispatch log records. A key file copied from another machine is
that machine's key, so a rotation on either one revokes it on both, and
setup on the other then makes it a key of its own. An account holds at
most ten keys, so registering one with a full account first revokes the
keys that are to go anyway and then the oldest, by when it was made:
usually a machine no longer in use, and otherwise one whose next setup
notices and makes another. A key file that does not say which key it is
cannot be told apart from the others, so replacing it revokes them all.
A file in the key's place that holds no key at all is left alone, and
setup says how to replace it. A registration that fails leaves the
machine with the key it had, except after a leak or in a full account,
where keys go first; running setup again asks for the same key, and a
workflow that finds it added already does not add it again.

A key file on disk is not the same thing as a key that works, so setup
asks whether the one installed here is still accepted before it stands
down. A key that has been revoked — by a rotation everywhere, or by the
ten-key limit — is replaced rather than mistaken for a working one, and
no flag is needed to recover. Where the question cannot be put at all,
setup says so and leaves the key alone. Google refuses a good key when
the machine's clock is wrong, so the key tool compares the clock with
the time in each answer it gets, and stops when they are more than five
minutes apart.

## Taking it off a workstation

```
deno task test-records-key uninstall
```

removes what setup put there: the key file, and a key still waiting to be
accepted. Earlier versions of setup also exported the key from the shell's
profiles and from each agent harness's configuration; uninstall takes
out those lines and entries too. A profile line a person wrote is left
alone; a harness entry naming the key file comes out whoever wrote it,
since the key file it names goes with it. Whichever key tool command
runs first on such a workstation keeps them pointing at the key's
current place, as the legacy-directory move above describes.

Changing those lines writes a profile the way a profile should be
written. A profile that is a symbolic link, which is what a dotfiles
repository leaves behind, is followed: the link stays a link and the
file it points at is what changes. A file's permissions carry over, so
one kept readable only by its owner comes back that way. Each
replacement happens in one step, because a shell startup file left half
written is a shell that will not start. And a profile that cannot be
read or rewritten is left alone; uninstall names it and keeps the key,
which that profile may still export.
Records that were spooled and never shipped stay where they are, since a
later key ships them; the command says where they sit and what removing
them would throw away.

Two things it deliberately does not do. The service account and its key
still exist, so a key that has leaked is made useless by `deno task
test-records-key setup --everywhere`, from this machine or any other,
and not by uninstalling.
And records already in the store stay there: they carry no personal
material, and no key this tool installs can change or remove anything
that is already stored.

## How records move

Locally, the entry point that owns the run stamps the spool with the
context at start (commit, branch, dirty flag, machine, agent label), holds
an advisory file lock the kernel releases on any process death, and ships
one gzipped object at the end — exactly one attempt, warning and moving on
if it fails. A line on standard error names the repository and the store
each run shipped went to. An entry point that wraps one command
(`run-recorded`, `records-local`) passes a signal asking it to stop on to
that command, and ships the run once the command has ended. Every opted-in
run also sweeps the spool root and ships any
spool whose owner's lock is free. Object names are deterministic, so
shipping twice collides on create rather than writing a second copy. The CI
area holds some second copies from before the relay dated each attempt by its
own start; [the specification](../specs/test-records.md#the-store) says how a
reader recognizes one.

In CI, jobs hold no record-store credential. A lane gathers each batch's records,
and its tests' results, into its spool as the batch finishes, marking each record
with its suite's variant. Each suite declares in the topology what its tests'
results are recorded as, so the lane needs nothing from the workflow. The lane
ends with that credential-free step, which packs the spool into a
`test-records-tests-<lane>-a<attempt>` artifact. A lane's records leave out
the siblings of the tests it was asked to run, which it registers as ignored
because its plan gave them to another lane or to none. The Test Records Relay
workflow — the only CI principal that can write to the store — runs once per
attempt, composes each of that attempt's artifacts' context from the
trusted event payload, and creates one object per artifact, dated by that
attempt's start.
Same-repository runs always ship. A fork run ships only when both the account
that owns the fork and the run's actor are on the infra-managed team member
list, which is what lets team members' personal-fork pull requests report while
the store accepts nothing authored by anyone else;
other fork runs still run their tests normally and ship no records. Re-running
the relay, or dispatching it with a run id and an attempt number, re-ships that
attempt idempotently; a dispatch naming no attempt re-ships the run's latest.

The shared `test-records-ship` action accepts an optional `variant` input and
reads `CF_TEST_RECORDS_VARIANT` from its job as a fallback. An explicit input
wins. This lets a workflow resolve a stable role to a variant once at job scope
without duplicating that expression at every shipping step. The action applies
the resolved value to every spooled record in that job; leave
both surfaces unset for the default configuration. The lanes set neither, since
a lane's batches can run in different configurations and the lane has already
marked each one.

The relay runs its parser from the default branch. Land parser, relay, reader,
and action support for a new optional record field before any test workflow
starts emitting it. Enabling a field in the same change makes the old relay
drop it from that change's pull-request artifacts before writing them to the
create-only store.

## Reading the data

Everything under the dataset is publicly readable:

```
https://storage.googleapis.com/storage/v1/b/cf-ci-metadata/o?prefix=labs/test-records/
```

Objects are gzip-encoded NDJSON served with transcoding, so a plain fetch
receives text. `base/test-support/src/records/store-reader.ts` is the
validating reader; the readers built on it:

- `tasks/ci.ts records-report` — collisions, high-churn identity
  families, and the over-sixty-seconds list (`--gate` turns that list into
  the ratchet's exit status). A single day holds tens of thousands of
  objects, so it reads them several at a time, and a day it cannot list or
  an object it cannot read is left out rather than ending the run. Every
  such day is named on the standard error stream, as are the first fifty
  such objects, after which one line says the rest are not named. The
  printed report counts the objects it could not read, however many were
  named, and the days it could not list, whose objects it has no count of;
  every figure under those counts is over the objects that were read. A
  gated run exits 1 for a test over the rule, which is work to do, and 3
  for a window read in part, which is a ratchet that could not check
  rather than one that failed. It is run by hand: no workflow and no
  `deno task` entry invokes it.
- `tasks/ci.ts records-compact` — rewrites each closed day of raw
  records as a manifest and a few tens of rollup shards under
  `aggregated/`, sized so that a shard is a string a reader can hold;
  `--plan` reads the listing alone and shows what it would do without
  credentials. It writes from `.github/workflows/test-records-compact.yml`
  on a daily schedule, which is the only place its identity can be
  assumed; there is no key for it and no way to run the writing half by
  hand. A day closes seven days after its date, to leave room for late
  arrivals, so each run rolls up the CI days from one to two weeks back
  that have no rollup yet, and the newest seven days exist only as raw
  objects under `submissions/ci/`. A day left without a rollup for longer
  than that stays without one until a dispatched run is given a wider
  `days` input, and a day with no records never gets one. A reader that
  uses rollups, such as the test-selection publisher, reads a day without
  one from its objects under `submissions/ci/`.
- `dashboard/test-records-history.ts` — the dashboard's collector:
  cached per-identity daily series shaped for `trend.ts`.

Readers that join history across renames apply the alias files through
`loadAliasResolver` in `@commonfabric/test-support/records`, handed the
repository's alias directory (`ALIAS_DIRECTORY` in
`tasks/test-records-config.ts` here), as the report tool and the dashboard
collector do. A duration a consumer
reports or fits comes from passing records alone, for the reason the
specification gives; run, failure and skip counts come from every record.

Not every record in the store is a test. A lane measures its own setup and
each of its batches through the same machinery, so those measurements sit
alongside the tests, on kind `gate` and scope `ci` with a name opening
`ci-lane `. A consumer building anything per test leaves them out:
`isLaneMeasurement` from `@commonfabric/test-support/records` recognizes
one, and it is asked of `record.test` before any alias is resolved. The
report tool, the dashboard collector, the test-selection fold and the
topology check all do this. Leaving them in does more than add an identity
to the output. The figures are not all durations: of the four a lane writes
per batch about what it ran, two are counts, of the times it opened a unit and
of its passes, and one holds time another already counts, since what the
batch's tests took is part of what the batch spent, so a sum over them is a
number that means nothing. A fifth per batch is what the packer charged the
lane for the batch rather than anything it spent, and the three a lane writes
about its work as a whole overlap the batches' figures in the same way.
`Status`, the job that scores a push run's coverage, writes its figures as
measurements too, named `ci-lane coverage …`, each holding a count of
uncovered lines, and three things read them back: the test-selection
publisher's coverage baselines, the dashboard's coverage debt tile, and the
report a `main` run posts on its pull request. ["Coverage figures in the
record store"](COVERAGE.md#coverage-figures-in-the-record-store) says how.
`base/ci/src/lane-measurement.ts` composes the lane's names this recognizes. The
normative account is ["Recording" in the
specification](../specs/test-records.md#recording).

Consumers that feed decisions read only `submissions/ci/`, whose writer
credential never exists as key material. The relay's member gate means
everything stored was authored under the write-access group's trust —
`ci.fork` marks a team member's fork run — so the only distinction left
for a decision consumer is code provenance, not author trust:
pull-request runs execute unmerged code, and failure-rate or duration
baselines come from runs of the head of the default branch — `ci.event`
`"push"`, `"schedule"`, `"workflow_dispatch"` or `"workflow_run"` — whose
code the tree itself carries. `isMainRun` in
`@commonfabric/test-support/records` is that rule, given the default branch
of the repository the records are of, which a repository's `Repository`
value names as `defaultBranch` (`main` in this one). Both fields are
stamped from the trusted event payload. A fork run and a same-repository run of
a pull request are therefore read alike, and what `ci.fork` keeps a run out of
is a baseline rather than the data. It is set for a payload that did not name
both repositories as well, so a run the relay could not place is never taken for
one of this repository's own pushes.

Two attribution facts worth knowing when reading `local/` prefixes: the
minting workflow takes a username input, so anyone with repository write
access can mint a key for any username. A `local/<username>/` prefix
therefore attributes records to the key's named holder under the trust
of the whole write-access group, and the minting workflow's dispatch log
is the record of who minted what for whom.

## Covering a new test surface

A new test surface is a suite of the test topology, `tasks/test-topology.ts` and
the modules under `tasks/test-topology/`, and never a new job: the lanes run
what the topology declares and ship its records. A suite whose runner is
`deno test` declares, in each invocation its `command()` returns, the kind and
scope its tests' results are recorded as (`Invocation.results`).

A test file registers its tests through `@commonfabric/test-support/test`, which
does what recording needs of a test process. It reads the skip list, it writes
each test's result into the spool as the test finishes, and it names each test's
file: the test file its realm runs, which Deno exposes as `Deno.mainModule`
whichever module registers the test. So a file that registers its cases through
a shared module, such as `defineFixtureSuite`, is the file its records carry and
the file its skip list is keyed by, which is the path the command named and the
one a topology suite knows as its unit. The `cf-test/registration` lint rule
reports a test registered any other way, since a lane could neither skip nor
record it.

Recording needs permissions. Reading `CF_TEST_RECORDS_DIR`, `CF_TEST_ROOT` and
`CF_TEST_SKIP_LIST` needs `--allow-env`, and that one the test task grants:
a task naming a restricted list of variables names those three among them —
`readEnv` swallows the refusal, so a task that leaves out the first two
records nothing and skips nothing, silently, and one that leaves out the root
refuses to load its test files.

The rest the task cannot grant, because it cannot name the paths. The test
module reads the skip list and writes its results into the spool, and each
of those is a path only the run owner knows: `deno task` expands `$VAR` but
not `${VAR:-default}`, `--allow-write=` with an unset variable ends the run
with `Empty values are not allowed`, and a `$` costs its member the file
granularity `tasks/test-topology/deno-task.ts` reads its task for — every
`$` but the one command substitution that file resolves, which is the
`deno eval` naming the executable that several tasks already carry. So the
caller that asks an invocation to record appends the permissions.
`recordingArguments()` from `@commonfabric/test-support/records` builds them,
given the invocation's own flags, the spool, and the skip list where there
is one. The module opens its results file before any test of the file runs,
so a test that narrows its own permissions still has its result written.

It grants the read as an `--allow-read` list and the write as an
`--allow-write` list, and leaves out a list for a permission the flags
already hold everywhere. Deno merges two path lists for one permission,
so an invocation naming a list of its own takes these on top of it. A
blanket grant is the one that cannot take a list beside it: `-A` and
`--allow-all` refuse the combination outright, ending the run with `the
argument '--allow-all...' cannot be used with '--allow-write[=<PATH>...]'`,
and a bare `--allow-read` or `--allow-write`, or `-R` or `-W`, is cut
down to whatever list joins it. Short flags cluster, so `-RW` is a
blanket grant of both, and `-A` is one of everything.

Three callers go through `recordingArguments()`. `tasks/workspace-tests.ts`
appends its result to each member's `deno task test`, with the member's own
records directory as the spool and a `CF_TEST_SKIP_LIST` the run inherits
resolved to an absolute path. The two topology suites — `fileSuite` in
`base/ci/src/test-topology/suite.ts` and `unitSuite` in
`tasks/test-topology/unit.ts` — reach it through `denoTestCommand()`,
which builds every `deno test` command line they run and is handed the
skip list `writeBatchSkipList()` wrote into the batch's own directory.
`tasks/integration.ts` appends nothing, because every invocation it builds
runs under `-A`. A task there that ever narrows its permissions needs them.

`tasks/workspace-tests.ts` gives each member a records directory of its own
beside its log, reads that member's results and spooled records from it, and
appends them to the run's spool where the run records. `tasks/integration.ts`
has each package's tests write into the run's spool, or into a scratch
directory of its own where the run has no spool. It reads each package's
summary from the results files that appeared while the package ran. Where it
owns the run, it appends those results to the spool as records, under the
server-execution variant only it knows, and removes the results files; where it
joined another run, such as a lane's, it leaves them for that run to read.

A run that owns its spool turns the results files still in it into records when
it ships it, and so does a sweep shipping an orphan, so a test command wrapped
by `deno task run-recorded` records its tests as a lane running them would.
Each test file's results take the kind, scope and file qualification that the
command of the suite holding the file as a unit declares for them, and that
suite's variant, the
suite being the one whose variant the results carry, or one with none for
results that carry none; the results of a file no such command declares are
left out with a warning.
The owner reads the topology of the checkout it started in for that, through
`LABS_LOCAL` in `tasks/local-recording.ts`, which loads the topology only for a
spool that holds results.

A harness with per-result callbacks
appends records through `FragmentWriter` (see the hooks in
`runtime/cli/lib/test-runner.ts` and `runtime/deno-web-test/runner.ts`).
A command that is itself the check, such as a formatter, a linter, a
repository gate or a binary's build, is recorded from its exit status, and that
is the one way a lane records a command's exit: the suite that runs it names the
identity in the invocation's `exitStatus` (`@commonfabric/ci/suite`), and the
lane records it passing or failing with the time it took. A suite
`commandSuite()` builds does this for each of its checks, as the gates in
`tasks/test-topology/gates.ts` do; the pattern gates there and the builds in
`tasks/test-topology/binaries.ts` name the identity themselves. A person running
such a command outside a lane wraps it:

```
deno task run-recorded <kind> <scope> <name> -- <command...>
```

No workflow step wraps a command. The lanes run every test and gate the
topology declares, so a step that records by hand either records a check a
suite already runs a second time against one commit, or records one no lane
will ever run or select. `deno task check-test-topology` fails every such step,
and says which of the two it is, on the pull request that adds it. It finds
them through the repository's `recordedByHand()`, which here is
`workflowRecords` in `tasks/ci-repository.ts`:
every step under `.github` that wraps a command in `deno task run-recorded`. A command with no suite to register it under is
one to leave unwrapped: ["Recording" in the
specification](../specs/test-records.md#recording) says that a check no lane can
be asked to run is not recorded.

A harness that is also a library — one this repository's own tests drive
over fixture files — takes the decision to record from its caller, not
from the environment alone. Its entry point asks for records; a test
driving the same function does not, since the files it hands over are that
test's fixtures. `recordsSpooledBy` from
`@commonfabric/test-support/records` pins both halves of that: it points
recording at a fresh spool, runs the function, and hands back every record
the function left there. It throws instead when the function left a record
line the record parser refuses, since every reader of the store drops that
line.

A harness a test drives as a child process takes it the other way round,
since the child reads its own environment: the test hands the child an
empty `CF_TEST_RECORDS_DIR`, which is recording off. `tasks/integration.ts`
does that for the `cf` children whose files it times itself, and
`runtime/deno-web-test/test/utils.ts` for the fixture projects it runs the
browser harness over. `runDenoCommandWithTemporaryLock` from
`@commonfabric/test-support/isolated-deno`, which a test starting Deno uses,
hands every child an empty `CF_TEST_RECORDS_DIR`, `CF_TEST_SKIP_LIST` and
`CF_TEST_ROOT` unless the caller names them.

Two narrower checks back the rule up. The test module, the pattern runner and
the browser harness refuse to record a test file the run's root does not hold,
which is what a fixture in a temporary directory is, whatever spool the run
inherited. And the record parser every reader shares drops a record whose
`file`, or whose pattern test name, is absolute or climbs above the root.
The parser cannot tell every fixture's record from a real one: a run given
the fixture's own directory as its root names its files inside that root.
Neither check reaches a fixture kept inside
the repository, such as those under `runtime/cli/test/fixtures`. For those,
the caller's decision not to record is the only thing that keeps them out of
the store.

A child started any other way inherits every variable the test's own
process carries, so a test that starts one names each recording variable
it cares about, including the ones the child is meant not to have. `CF_TEST_SKIP_LIST` is
the one to name deliberately. A lane runs a package's tests with a skip
list naming everything inside it that lane did not select, so a child
started from such a run is handed a skip list nobody asked it to carry,
and skips whatever in it the list happens to name. An empty value is
unset for that variable too, so naming it beside `CF_TEST_RECORDS_DIR` is
the whole of it. `base/test-support/test/registration.test.ts` starts a
recording child on purpose, and names both.

Every test must finish within sixty seconds in CI, not counting setup; a
check that cannot is a container to split, and the report's over-60s list
is the work queue for that. The list is built from passing executions, so
a failure that a wait's safety net ended at its bound does not put a test
on it.

A suite names the setup it needs in `needs`, from the capabilities of its
repository. This repository's are `CAPABILITIES` in `tasks/ci-capabilities.ts`,
which joins the common capabilities `@commonfabric/ci/capabilities` exports,
such as `deno` and `browser`, to this repository's own. A lane opens the union of what its batches need,
each capability once, and every capability is idempotent. Several ways of
providing one thing are separate capabilities, and a suite names the one it
needs. `toolshed` runs a server from source, which serves the API and no shell,
so it suits a suite that only talks to the server. A suite that drives the
browser shell against a lane's server needs `toolshed-baked`, or
`toolshed-baked-opposite` for the other server-execution posture, which run a
compiled binary the lane restores from the Actions cache or builds. A suite
whose own task brings up the whole local development stack names
`local-dev-servers` instead. A capability that needs a GitHub Action is a fixed
step of the lane job in `.github/workflows/deno.yml` that runs in every lane
whatever the lane holds, as the cache restores are, because the steps of the
lane job do not vary with what a lane runs.

Test selection charges a lane from the times its units record, so a unit's
recorded time has to be close to what it takes in whichever lane holds it. The
pattern test runner in `tasks/integration.ts` therefore runs its files one at a
time. A pattern test with several participants runs each of them in a worker of
its own, so it keeps several processors busy, and files run beside it slow it
down. Over the week to 2026-11-10,
`patterns/system/fabrichat/add-member-offers.test.tsx` took 30 seconds in the
lanes where it ran alone, and 280 seconds at the median beside four other files
on a four-processor runner.
