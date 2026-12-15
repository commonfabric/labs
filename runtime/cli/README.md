# @commonfabric/cli

## Managing your profiles

`cf profile list --identity <keyfile> --api-url <url>` prints the profiles of
the identity in the order `#profile` answers in, one line each: a `*` on the
profile `#profile` answers with, the profile's space, its name, and `(picture)`
when it has a picture attested to its owner, or
`(picture not attested to its owner)` for any other. With `--json` it prints
each row as an object that carries no bytes:

- `name`: the profile's display name, or `""`;
- `picture`: `{ "size": <bytes>, "byOwner": <boolean> }`, or `null` when it has
  none;
- `avatar`: the legacy avatar, which a profile shows where it has no picture, as
  `{ "text": <text>, "byOwner": <boolean> }`, or, for a `data:` URL,
  `{ "size": <bytes it holds>, "byOwner": <boolean> }`, or `null` when it has
  none;
- `space`, `id` and `address`: the profile's space, its piece's id, and its
  canonical address;
- `current`: whether `#profile` answers with it.

A profile's space lets anyone write, and each write labels the value with the
principal who wrote it, so `byOwner` is `true` only where the value's own label
attests the profile's owner and no one else; a value stored without a label is
not attested to its owner. A retired profile is not listed, and neither is one
whose document is gone; a listed profile that cannot be read fails the listing.
Listing reads the home root and runs nothing.

Only the identity's own profiles are listed, by the rule `#profile` applies too
("Profile" in [`HOME_SPACE.md`](../../docs/common/conventions/HOME_SPACE.md)). A
profile is the identity's own when its `name`, followed through every link it
holds, stays within the profile's own documents, and its label names the
identity, and no one else, as the principal it represents: the claim a rename
through the profile's own `setName` mints for whoever made it, or the one its
name field's owner policy installed when the profile was set up. A profile Home
lists that is not the identity's own, and a document carrying no label at all,
is not listed, no row is marked `current` when `#profile` answers with such a
profile, and every command below that names a profile by its space refuses it. A
label that cannot be read fails the listing, or the command, rather than being
taken for someone else's.

A name stored before names were labeled carries no label on its value, though
its profile is the identity's own through its name field's owner policy.
`cf profile attest-name <space>` labels such a name for the profile Home lists
in `<space>`, retired or not, in two steps, as
`cf profile repair-name-protection` does. Without `--apply` it prints the stored
name and an inspection receipt (with `--json`, `status: "inspected"`, `name` and
`inspection`) and changes nothing. After reviewing the name,
`--apply --expect <inspection>` accepts that name, unchanged, under the
profile's own owner policy for its name, as the identity running the command,
and the name's value is then labeled as that identity's; the output names the
name it attested. A name changed since the inspection is refused. It refuses a
profile that is not the identity's own and a profile whose name policy names
another owner, and says so, changing nothing, for a name already attested to the
identity.

`cf profile get-picture <space> <file>` writes the bytes of the picture of the
profile that lives in `<space>` to `<file>`, or to standard output when `<file>`
is `-`. It refuses a picture not attested to the owner. A picture stored before
writes to it were labeled carries no label at all, so it reads `byOwner: false`
and `get-picture` refuses it. Its owner attests it by setting it again:
`cf profile set-picture <space> --keep-current` sets the picture already stored
again, as the identity running the command, and the write labels it with that
identity.

`cf profile rename <space> <name>` renames the profile that lives in `<space>`,
and `cf profile set-picture <space> <image-file>` sets its picture to the bytes
of `<image-file>`: a PNG, JPEG, GIF, WebP, AVIF or BMP image of at most 256 KiB,
stored as it is. Nothing crops or scales it, as the shell's picture picker does
to a 128-pixel square, so pass an image of the size it should be shown at.
`cf profile set-picture <space> --clear` removes the picture, and the legacy
avatar text with it, since a profile shows that text where it has no picture.
`cf profile set-picture <space> --keep-current` sets the picture already stored
again, which attests it to the identity running the command; it refuses a
profile with no picture. `rename` and `set-picture` write through the profile's
own handlers (`setName`, `setPicture`, `setAvatar`), so the profile runs for the
length of the command, and both refuse a retired profile.

`cf profile retire <space>` retires the profile that lives in `<space>`, as the
Remove control in Home's profile picker does: Home lists it in
`retiredProfiles`, and it is not one of the identity's profiles until it is
restored. `#profile` does not answer with it, `cf profile list` leaves it out,
and the picker lists it among the removed profiles. The profile's space and its
data stay on the host, so a link to it held elsewhere still shows it. Home
refuses to retire the profile `#profile` returns: the default when one is set,
and otherwise the most recently used profile, or the first listed. The last live
profile is always that profile. Set another profile as the default first.
`cf profile restore <space>` restores a retired profile, as the picker's Restore
does, and it is then one of the identity's profiles again. Both send a plain
event to Home's handler of the same name, the only writers `retiredProfiles`
admits; any pattern that reaches Home's streams can send the same events, as it
can rename a profile. "Profile" in
[`HOME_SPACE.md`](../../docs/common/conventions/HOME_SPACE.md) describes the
list.

## Repairing profile name protection

`cf profile repair-name-protection --cell <profile-address> --identity <keyfile>
--api-url <url>`
inspects a source-attached profile and prints JSON containing its saved name,
durable owner DID, cell addresses, protection status, and an `inspection`
receipt. The full profile address includes its space DID and piece ID; the
login's home space is not the repair target. Inspection does not run the profile
or change its data.

Review the name and addresses, then repeat the command with
`--apply --expect <inspection>`. This explicitly accepts the current name and
adds its missing CFC protection in place. The name bytes and cell IDs stay the
same. A changed name, source, link, or policy requires a new inspection. An
already protected profile needs no repair.

The signing identity must match the owner recorded by the profile's persisted
name and avatar policies. The operation supports the profile's named name cell
and its recognized legacy link to a terminal string. It refuses unreadable,
conflicting, stronger, or unfamiliar policies and layouts. It does not infer
historical authorship from the current name, and it does not modify the
profile's source. Rehearse a repair of real data on a writable space clone using
the [space clone procedure](../../docs/development/space-clone-rehearsal.md).

## Making existing profiles their space's root

`cf profile repair-root --from-snapshot <dir> --identity <keyfile> --api-url
<url>`
is an operator's command. It makes each existing profile whose space has no
profile as its root into that root, across a whole store, so that a host holding
only a profile space's DID reaches the profile. What a repaired profile is, and
what it is not, is under "Profile" in
[`HOME_SPACE.md`](../../docs/common/conventions/HOME_SPACE.md). A person's own
runtime makes the same repair to the profiles their Home lists when it brings
Home up, as that document says, so the command is for the profiles of people who
do not open Home again. A person can also run it over their own profiles without
a snapshot, as "A person's own profiles" below describes.

Which profiles exist comes from `<dir>`, a snapshot of the store's space
databases, read offline and never written: every link in each Home's profile
list. A profile-shaped piece in a space no Home in the snapshot lists is
reported as `unlisted` and skipped. Name it with `--cell <profile-address>`,
repeatable, to repair it; `--cell` limits the run to the profiles it names. Take
the snapshot the way
[the space clone procedure](../../docs/development/space-clone-rehearsal.md)
takes one, with `VACUUM INTO`, one file per space.

Each profile is then inspected live, through an ordinary connection as the
signing identity, which needs no privilege: a profile space grants every
principal `WRITE`. A profile whose space owns itself, as the create pattern
makes every profile's, is recognized as one only through the delegation its
space issued to the person it represents, which that person's Home records and
the signing identity's Home does not. An operator's run therefore reports it as
`not-a-profile`, and leaves it to the person's own run below, or to their
runtime's next bring-up of Home. The command prints JSON with one row per
profile, a tally by status, and an `inspection` receipt for the whole run:

| Status          | Meaning                                                                                                                                                                                                               | Applying it                  |
| --------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------- |
| `root`          | the space's root already is the profile                                                                                                                                                                               | nothing                      |
| `unrooted`      | the space has no root                                                                                                                                                                                                 | links the profile            |
| `junk-root`     | the root is one a space-root ensure created (see below): at the ensure's address, running the default app by its stored source, following the system default app or nothing, with nothing registered in it            | replaces it with the profile |
| `occupied`      | any other root                                                                                                                                                                                                        | nothing                      |
| `not-a-profile` | the piece's label names no single principal it represents, or that principal neither owns the space nor holds a delegation the space issued over itself that the signing identity's Home records; `reason` says which | nothing                      |
| `unlisted`      | no Home in the snapshot lists it                                                                                                                                                                                      | nothing                      |
| `unreadable`    | a space file of the snapshot did not open, or reading it failed; any profiles it holds are missing from the other rows, and `reason` says what failed                                                                 | nothing                      |
| `failed`        | the inspection or the repair threw; `reason` says why                                                                                                                                                                 | nothing                      |

Two ensures create the roots reported as `junk-root`. A client's open of a
profile space creates one only when its signing identity holds `OWNER` there;
the `WRITE` every principal holds, which is all this command needs, creates
none. With server execution on, the server creates one in a space that has no
root and whose genesis reserved none as soon as any session opens it.

That second ensure is why the command refuses a server that runs server
execution. The inspection's own connection is a session, so against such a
server an inspection would write a junk root into each unrooted profile space it
looked at, and would not leave the store as it found it. Before it opens any
profile's space, the command reads the server's handshake for that space, which
says whether server execution is on without opening a session, and refuses,
having opened nothing, when the server reports it on or does not say, exiting
`4` (see "The report and the exit status" below). A server that predates the
report does not say. Every run checks, the apply included.

To repair a store, then, serve it with server execution off, with
`EXPERIMENTAL_SERVER_EXECUTION=false` in the server's environment, and point
`--api-url` at that server, for the rehearsal below and for the real store
alike. The command's own check confirms the setting took: a server still running
server execution is refused before anything is opened. Keep it off from the
first inspection through the apply.

Review the rows, then repeat the command with `--apply --expect <inspection>`.
It inspects every profile again first. When that run's receipt is not the one
given, it applies nothing and refuses, exiting `3` with `inspection-changed`,
and a fresh inspection is what to run next. Otherwise it links profile by
profile, each only while its own receipt still holds and while its space's root
is still the one it inspected, with a junk root still running the default app
and holding nothing registered. A profile that changed in between, or whose
inspection failed, is reported as `failed` and left alone. A second run finds a
repaired profile as `root` and writes nothing.

Rehearse it before running it against a store with real data. The live part of a
repair reads and writes the profile's own space and nothing else, so a rehearsal
clones one real profile space whose access list names its creator as owner, as
[the space clone procedure](../../docs/development/space-clone-rehearsal.md)
does, and repairs that profile alone against the clone's server, naming it with
`--cell` and taking the profile list from the snapshot. A profile whose space
owns itself is no subject for this rehearsal: the operator's run reports it as
`not-a-profile`, as above, and writes nothing.

```bash
deno task cf space clone <profile-space> --from <snapshot>/<profile-space>.sqlite \
  --to ~/clones/profile-root
# Serve the clone as the procedure says, with EXPERIMENTAL_SERVER_EXECUTION=false
# in its environment, then:
deno task cf profile repair-root --from-snapshot <snapshot> \
  --cell <listed-address> -i <admin.key> -a http://localhost:8010
deno task cf profile repair-root --from-snapshot <snapshot> \
  --cell <listed-address> -i <admin.key> -a http://localhost:8010 \
  --apply --expect <inspection>
deno task cf space verify ~/clones/profile-root --expect-migration
```

Then compare the clone's pristine and working fingerprints entity by entity, as
"Checking authored content" in that procedure shows. An inspection writes
nothing. A repair writes the space cell, whose `defaultPattern` now links the
profile, adding it where the space had none. Where that write gives the space
cell its first label, it also writes one empty content-addressed document beside
it; any other changed entity means stop.

### A person's own profiles

Without `--from-snapshot`, the command repairs the profiles the identity's own
Home lists, read live as that identity, which owns them or, for a profile whose
space owns itself, holds the delegation its space issued:

```bash
deno task cf profile repair-root -i <keyfile> -a <url>
```

It inspects and applies exactly as above, with the same rows, receipt and
`--apply --expect <inspection>`, and refuses a server that runs server execution
or does not say, checking the Home's space before it opens the Home. It reports
no `unlisted` or `unreadable` rows, since no snapshot is read, and `--cell`
needs `--from-snapshot`.

#### The report and the exit status

Every run that gets as far as reporting prints one JSON object on stdout and
exits `0`:

```json
{
  "repairVersion": 1,
  "applied": false,
  "inspection": "<receipt over every row>",
  "rows": [
    {
      "named": { "space": "<profile space DID>", "id": "<listed slot id>" },
      "home": "<Home space DID>",
      "status": "unrooted",
      "action": "link",
      "profile": { "space": "…", "id": "…", "scope": "…", "path": [] },
      "owner": "<DID the profile represents>",
      "inspection": "<receipt over this row>"
    }
  ],
  "summary": { "unrooted": 1 }
}
```

`repairVersion` says which repair this is. `applied` is whether the run applied
a plan. `summary` counts rows by status. A row also carries `root`, the root the
space cell links, when it links one, and `reason` for `not-a-profile`. A row
whose status is `unlisted`, `unreadable` or `failed` carries `named`, `home`
when a Home lists it, `status`, `action` and `reason`, and no receipt of its
own; `named` then holds only `space` for an `unreadable` row.

A run that refuses writes nothing, prints one JSON object on stdout naming why,
and exits with the status for that reason:

```json
{
  "repairVersion": 1,
  "refused": {
    "reason": "server-execution",
    "message": "<what to do about it>",
    "space": "<the space whose server refused>"
  }
}
```

| `reason`                   | Exit | Meaning                                                                                                                         |
| -------------------------- | ---- | ------------------------------------------------------------------------------------------------------------------------------- |
| `inspection-changed`       | `3`  | an apply's `--expect` receipt no longer matches a fresh inspection, as when another run applied the same plan first; no `space` |
| `server-execution`         | `4`  | the server holding `space` runs server execution                                                                                |
| `server-execution-unknown` | `4`  | the server holding `space` does not say whether it does                                                                         |

Any other failure, such as an unreadable keyfile, an unreachable server, or a
Home space whose root is not a Home, prints an error on stderr, nothing on
stdout, and exits `1`.

What an apply does with each status decides who acts on it:

- `root`: nothing to do.
- `unrooted` and `junk-root`: `--apply` fixes them, with no person needed.
- `failed`: a run after this one tries again.
- `occupied` and `not-a-profile`: no run changes them; a person decides whether
  anything should.

A dry run writes nothing, and neither does an `--apply` that finds every profile
already `root` or the others left alone.

#### From an install's update step

An install's update step can run the repair once per identity and server:

1. Run it, and read the JSON.
2. If a row is `unrooted` or `junk-root`, run it again with `--apply` and
   `--expect <inspection>`, passing the first run's receipt. An exit of `3`
   means the profiles changed in between, as when another instance of the step
   applied first; it wrote nothing, and the step starts over at 1.
3. Record a clean finish, under the identity's DID and the server's URL, with
   the `repairVersion` the last run reported, only when that run exited `0` and
   its rows are all `root`, `occupied` or `not-a-profile`. An exit of `4`
   records nothing: the store is served with server execution on, or by a server
   that does not say, and the repair waits until the store's operator serves it
   with server execution off. Nor does a run leaving a row `unrooted`,
   `junk-root` or `failed`; the next update runs it again.
4. Run it again whenever the command reports a `repairVersion` higher than the
   one recorded.

Running it more often than that is harmless: a repaired profile is reported as
`root`, and a run writes only what it links.

## Following a piece source

`cf piece follow --cell <piece> <origin>` adopts the origin’s current pattern
and records the origin for future updates. It refuses incompatible schemas by
default, except for a step the release gate already proved: the origin is a
`system:` one, the piece runs its default export and the candidate is that
export too, the piece's source was compiled from that origin's file (its
retained entry is the origin's route), the piece knows when that source was
released, and the deployment states a later release beside the candidate's
identity. Such a step is taken as an automatic update from the origin takes it,
without comparing schemas (`docs/specs/piece-source-lifecycle.md`), and the
revision records the new release time. The stored argument, retained links, and
stored CFC envelopes are checked either way. After reviewing the reported
changes, pass `--dangerously-allow-incompatible-schema` to perform a fresh
review and accept the candidate reviewed in that invocation. If the origin
released between runs, this candidate and its incompatibilities can differ from
the earlier report. The command prints the incompatibility it accepted, pins
that candidate during confirmation, and revalidates source state and retained
inputs. A changed review during confirmation is returned to the caller without
automatically accepting it.

Outside that exception, a piece whose current pattern cannot be loaded is
reported the same way: the candidate cannot be compared with what the piece ran,
and that is the incompatibility. A piece inside it is reviewed without that
comparison, as an automatic update from the origin is. Under
`--dangerously-allow-incompatible-schema` the piece adopts the origin's pattern
and records the origin in one transition, and keeps the identity it displaced
where its space retains no source for it. The stored argument is still checked
against the candidate, which no flag waives, and a piece with recorded source
history whose current source cannot be restored is still refused.

A caller that decided to follow on the strength of what it inspected pins the
follow to the source state it read, so a piece whose source changed in between
is left as it is. The pins cover the pattern and the source log, not the piece's
data: an edit to its stored data alone does not refuse the follow.
`--expect <identity>#<symbol>` names the pattern the piece must still run, and
`--expect-revision <revision>` the revision its source log must still end at, or
`none` for a log that must still be empty; both are what
`cf piece inspect --pattern-identity --json` reports, as `patternIdentity` and
`symbol`, and as a `revisionId` that is absent for an empty log. Every source
transition appends a revision, so the revision pin refuses one that left the
pattern as it was, such as a detach. A piece off either pin is refused before
anything is written, and the command ends with exit status 3, so a script can
tell that refusal from a failure.

For a detached profile with the legacy inbox descriptor, the manual migration is
`cf piece follow --cell <profile> system:system/profile-home/profile-home.tsx
--dangerously-allow-incompatible-schema`
with the profile owner’s identity and API URL. Inspect the incompatibility
before accepting it; the new inbox contract uses a piece link.

Against a deployment that serves piece lifecycle verbs, the serving runtime
resolves the origin, reviews the candidate and commits the follow, and the
command reports the same outcomes, pins included
([Where a piece is created](#where-a-piece-is-created)).

## Pattern test read costs

`cf test <file.test.tsx> --verbose --stats-threshold 0` reports read costs for
each step of a single-runtime test, including assertions, explicit renders, and
settles. Initialization is reported separately. Each report groups actions by
authored file, line, and column, then sorts those sources by total proxy
accesses. Actions without an authored source are grouped by builtin name, or by
action ID when no name is available.

The counters measure reactive data property and element reads (including array
method materialization and cached reads), stored-link traversal attempts on
cache misses, distinct storage documents per action run, and compacted
scheduling read dependencies at action completion. The last two columns sum
per-run counts; they are not a union of documents or subscriptions across the
step. Link hops can exceed proxy accesses because schema traversal and runtime
code also follow links. Missing-target reads count; a fast-path target read
followed by a fallback counts twice, since both attempts perform work. These
counters exclude plain JavaScript arithmetic, event-handler transactions, commit
preparation, and the idempotency verification replay.

The total includes every measured scheduler run, including builtin and
coordinator actions and actions removed before the step ends.
`--stats-action-limit` limits displayed rows only. `max/run` identifies the
largest individual run without hiding the accumulated cost of repeated runs. An
assertion can demand work that the preceding action left lazy, so compare
corresponding steps and keep test-harness reads in view.

For timing experiments, `--no-idempotency-check` disables verification replay in
both single-runtime and multi-user tests. Verification stays enabled by default;
a measurement with it disabled does not establish idempotency. Read-cost tables
currently cover the single-runtime runner.

Single-user test modules can export `readBudgets` with separate `initialization`
and default `steps` limits. Each accepts `total` (settled transaction-attempt
proxy accesses) and `perRun` (maximum reactive-body proxy accesses). An
executable step's `readBudget` replaces the default limits. Zero is valid,
equality passes, and a violation fails the test with attributed diagnostics even
when functional assertions pass. Limits require module-level opt-in; multi-user
declarations are rejected. See the
[budget contract](../../docs/features/read-accounting.md#pattern-test-budgets)
for measured transactions, exclusions, and settlement behavior.

## Pattern test CFC posture and labeled fixtures

`cf test` accepts `--cfc-flow-labels <off|derive|observe|persist>` and
`--cfc-enforcement-mode <disabled|observe|enforce-explicit|enforce-strict>`.
`derive` is an alias for the runtime's `observe` flow mode: compute the join
without persisting derived labels. `--cfc-shell-posture` selects
`enforce-explicit` and `persist`, which is laxer than the shell's current
`enforce-strict` posture. It conflicts with either individual dial, in either
argument order. The shorthand changes these two dials only; it does not simulate
the browser or enable every CFC gate. An omitted dial retains the pattern-test
preset, which inherits the runtime defaults (enforcement `enforce-strict`, flow
labels `persist`). Every runtime prints its resolved posture, including each
multi-user participant. Programmatic callers use
`TestRunnerOptions.cfcFlowLabels` with the runtime names `off`, `observe`, or
`persist`.

The `cfc` logger warns once per kind of denial in each test file, naming the
kind but not the reasons. `--cfc-denials` prints every denial as it happens,
repeats included: a heading naming the kind, each reason the gate gave, the
structured detail paired with a reason where the gate recorded one (what it
refused, and the reads that carried the offending clauses), and the remaining
inputs behind the decision. That covers a denial of the pattern's own setup,
which otherwise leaves a run with no steps and no reason, as well as one the
runtime retries. A multi-user participant's lines carry its name. A run that
fails on a `cfc` warning without the flag says to run again with it.

A pattern test can create its own labeled store without a connector. Declare a
column's `ifc` alongside its SQLite type and seed rows in an action:

```tsx
// Shown at module scope.
import {
  action,
  assert,
  pattern,
  sqliteDatabase,
  table,
  TESTS,
} from "commonfabric";

export default pattern(() => {
  const db = sqliteDatabase({
    tables: {
      orders: table({
        id: "integer primary key",
        glaze: {
          type: "string",
          sqlType: "text",
          ifc: { confidentiality: ["bakery-private"] },
        },
      }),
    },
  });
  const rows = db.query<{ id: number; glaze: string }>(
    "SELECT id, glaze FROM orders ORDER BY id LIMIT 11",
  );
  return {
    [TESTS]: [
      {
        action: action(() => {
          db.exec("INSERT INTO orders VALUES (?, ?)", [1, "maple"]);
        }),
      },
      { assertion: assert(() => rows.result?.[0]?.glaze === "maple") },
    ],
  };
});
```

With enforcement at `enforce-explicit`, SQLite query results carry the declared
column labels with flow labels `off` or `persist`. The flow dial controls their
downstream derivation and persistence. Query result assertions settle
asynchronous SQLite work; put one before a render step when measuring the mapped
view separately from querying and row materialization.

The verbose timing table always includes `prepareCfc`, `deriveFlowJoin`,
`collectConsumedLabel`, and `preparedDigestFor`, even below the top-ten cutoff.
A zero count means that interval did not call the operation. These are
cumulative elapsed spans, nested inside preparation where applicable; do not add
them as independent CPU time. The digest span covers canonicalization and
hashing, which run when a digest is read or a commit-time recheck finds the
transaction's activity moved since it prepared; a commit whose activity stands
hashes nothing, so a zero digest count beside a nonzero `prepareCfc` count is
the ordinary reading. Read counts retain their reactive-body boundary;
preparation spans cover work outside that boundary. Explicit render steps print
both timing and read tables. `--timing-measures-out` also captures the spans and
the `runTestPattern/step/render_N/materialize` phase boundaries.

The
[mapped-render regression benchmark](../../docs/development/BENCHMARKS.md#labeled-pattern-test-mapped-render)
uses this fixture mechanism at both postures.

## View pager

`cf view [file]` is an interactive pager for transformed TypeScript, source
files, and unified diffs. Named Markdown, JSON, JSONC, JSON Lines, YAML, Python,
Swift, Kotlin, Rust, TOML, HCL, Starlark, Bazel rc, Lean, C, C++, CUDA, CSS,
HTML, shell, makefile, Dockerfile, Java properties, INI, dotenv, Graphviz DOT,
ProGuard, XML, Org mode, CSV, TSV, assembly, and SQL files use their own
highlighting. A lowercase `.c` selects C; `.cc`, `.cpp`, `.cxx`, `.c++`, `.hh`,
`.hpp`, `.hxx`, `.h++`, `.tcc`, and an uppercase `.C` select C++; and `.cu` and
`.cuh` select CUDA. C++ and CUDA share one grammar, which colors CUDA's
qualifiers, such as `__global__`, as keywords. C and C++ both write `.h`
headers, so a `.h` file is colored in a mode that claims neither dialect, using
the C++ grammar, which reads the declarations C headers usually make; a C header
that uses one of C++'s keywords, such as `new`, as a name is colored as C when
piped with `--language
c`. HCL covers OpenTofu and Terraform configuration named
`.tf` or `.tofu`, variable definitions files named `.tfvars`, backend
configuration files named `.tfbackend`, and other `.hcl` files, such as
dependency lock files. A string's interpolations and template directives are
colored as code inside the string. Starlark covers Bazel's build files, named
`BUILD`, `BUILD.bazel`, or with a `.BUILD` suffix, its module, repository, and
workspace files, `.bzl` extension files, and other `.star` files. Its structure
tree lists functions, each name that a statement outside functions assigns a
value to on its own, and the target that each rule call outside functions
declares when its `name` argument is a string literal. The Bazel rc language
covers `.bazelrc` and other files named with that suffix, and lists the files an
rc file imports and the configurations it defines, such as `race` in
`build:race`. `.bazelversion` is plain text. CSS covers style sheets named
`.css`, with a structure tree of rule sets, at-rules, and custom property
declarations. HTML covers pages named `.html` or `.htm`, with a structure tree
of elements. A `script` element's text is colored as JavaScript, or as JSON for
an import map or a JSON data block, as its `type` and `language` attributes say,
and an event handler attribute's value as JavaScript. A `style` element's text
and a `style` attribute's value are colored as CSS. Shell covers Bash and POSIX
shell scripts named `.sh`, `.bash`, or `.command`, and Bash's startup files,
such as `.bashrc` and `.profile`. A heredoc's body is colored as a string, with
the expansions its delimiter allows. The makefile language reads GNU make's
syntax in files named `Makefile`, `makefile`, `GNUmakefile`, or `.mk`. Make
passes recipe lines to the shell, so they are colored as shell. The same is true
of the command in a `!=` assignment and the argument of the `shell` function.
Make's own variable references and function calls are colored inside that shell
text. A Swift package manifest is Swift source under its `.swift` extension, and
a module's `.swiftinterface` is Swift as well. Gradle build and settings scripts
are Kotlin scripts under the `.kts` extension. Gradle version catalogs and Cargo
manifests are TOML, as are Cargo lock files. The ProGuard language covers the
keep rules that ProGuard and R8 read: `proguard-rules.pro` and
`consumer-rules.pro` select it by name, and another `.pro` file uses it when one
of its lines starts with one of ProGuard's option names, because Qt project
files and Prolog use that suffix as well. XML covers Android manifests,
resources, and layouts, SVG images, and Apple property lists, entitlements, and
privacy manifests. Web manifests, TLDraw documents, Deno lock files, editor
workspace files, and Swift package resolutions use the JSON highlighting their
suffixes do not announce. A `.cfg` file uses JSON highlighting when the source
in view opens a JSON object; that suffix is shared with unrelated syntaxes, so
its name alone leaves it as plain text. Transformed compiler output piped
without a filename keeps TypeScript highlighting when its module header
identifies it. Python interpreter shebangs select Python for otherwise
unrecognized names, `swift` and `xcrun swift` shebangs select Swift, and
`kotlin` shebangs select Kotlin. `sh`, `bash`, `dash`, and `ash` shebangs select
shell, which covers Git hooks and other extensionless programs. `make` and
`gmake` shebangs select the makefile language. Node, Deno, and Bun shebangs
select the TypeScript and JavaScript language family. For an otherwise
unrecognized name, source that starts with an XML declaration (`<?xml`), after
any byte order mark, selects XML, which covers Interface Builder documents,
project files, and the other XML formats that no extension announces. A diff
reads a shebang or an XML declaration for a file whose path selects no language,
from a hunk that starts at the file's first line, from the workspace file, or
from the old Git blob. Other filename-free source and named files with
unrecognized syntax are shown as plain text. For piped source, `--filename`
selects syntax as though the input had that name. `--language` selects a
language by its stable identifier or alias. Both options keep the pipe read-only
and suppress unified-diff auto-detection. An explicit language takes priority
when both options are present. Use `--diff` instead when the pipe is a unified
diff.

Lean covers Lean 4 source named `.lean`. Lean lets a file add its own notation,
so the highlighting reads the lexical syntax every Lean file shares: comments,
strings and the code interpolated into them, other literals, identifiers,
keywords, and attributes. The structure tree lists namespaces, sections, and
`mutual` blocks, and the definitions, theorems, instances, structures, classes,
and inductive types inside them. A project's `lean-toolchain` file, which names
the Lean release the project builds with, colors the repository that publishes
the release and the release's name.

Assembly covers `.s` and `.S` files in the Go assembler's dialect and in the GNU
assembler's, including GNU assembler source that the C preprocessor reads first.
Linker scripts named `.lds.S` are not assembly.

INI covers `.ini` files, which include Ansible inventories with that suffix,
Ansible's `ansible.cfg` and `.ansible.cfg`, and the configuration files of
Python tools such as `setup.cfg`, `.coveragerc`, `.flake8`, `pylintrc`, and
`.codespellrc`. Another `.cfg` file is INI when its first line other than blank
lines and comments heads a section whose name does not start the way a JSON
array's first value does. A line in an Ansible inventory that names a host and
then sets `name=value` variables colors the host and each variable. The
structure tree lists sections with the keys and hosts in each.

Dotenv covers the environment files that programs, Docker Compose, and shell
scripts read variables from. `.env` selects it, as does a name that continues
`.env` with a further suffix, such as `.env.local` or `.env.example`, unless
that suffix is another language's extension, as `.env.json` is. An example copy
of an environment file, such as `config.env.example` or `deploy-env.sample`,
selects it as well, through an `.example`, `.sample`, `.template`, or `.dist`
suffix. Another name ending in `.env` is dotenv when its first line other than
blank lines and `#` comments sets a variable, because Ansible Vault files and
Skip's Xcode-style app configuration use that suffix too. A value that opens
with a quote runs to the matching quote, across lines, and is read as an
unquoted value when no quote matches it. A `#` that follows white space starts a
comment after a value. References to other variables, such as `$NAME` and
`${NAME:-default}`, are colored in unquoted and double-quoted values, and `$$`
is a dollar sign, as Docker Compose reads it. The structure tree lists the
variables the file sets.

Tables color each unquoted field that reads as a decimal number as a number,
every other field that holds more than white space as a string, and each
separator as punctuation. `.csv` files are comma-separated values as RFC 4180
defines them, so a quoted field can hold commas, doubled quotes, and line
breaks. `.tsv` files are tab-separated values, which have no quoting, and a line
in one that starts with `#` is a comment. The `.dat` suffix names data of every
kind, so a `.dat` file is shown as a table only when its first line other than
blank lines and comments, or the next such line, is a row of two or more
numbers. Spaces and tabs separate the fields of such a table, as gnuplot and
PGFPlots read it, and a line whose first character other than spaces and tabs is
`#`, or `%` as PGFPlots also accepts, is a comment. Tables have no structure
tree.

The Dockerfile language reads the syntax of BuildKit's Dockerfile frontend in
files named `Dockerfile`, `dockerfile`, `Containerfile`, or `containerfile`, in
names that add a dot and a suffix to `Dockerfile` or `Containerfile`, in any
case, such as `Dockerfile.x86_64`, and in `.dockerfile` and `.containerfile`
files. A suffix that is an extension another language claims whatever the source
holds, as shell claims `.sh`, selects that language. The ignore file BuildKit
pairs with a Dockerfile, such as `Dockerfile.build.dockerignore`, is not a
Dockerfile. The shell form of `RUN`, `CMD`, `ENTRYPOINT`, and a health check's
command is colored as shell, unless a `SHELL` instruction earlier in the build
stage, or in the stage it is built from, names a shell other than `sh`, `bash`,
`dash`, or `ash`. The exec form is colored as a JSON array of strings. The body
of a `RUN` whose command is a single heredoc is a script, colored as shell when
its shebang names one of those shells or, without a shebang, when the shell form
is. The bodies of `COPY` and `ADD` heredocs are colored as strings. A
continuation line skips blank lines and comments, as BuildKit does, and an
`escape` parser directive can make the backtick the escape character. The
structure tree lists build stages and the variables that `ARG` and `ENV` set in
each.

Org mode covers `.org` files. Headlines, keywords, blocks, comments, drawers,
tables, lists, links, code, and timestamps are colored, and the structure tree
lists headlines, each inside the one above it. A source block is colored as the
language its first parameter names, such as `bash`, when `cf view` supports that
language and it is not Org, and as a string otherwise.

`.gitattributes` files in any directory use the Git attributes language's syntax
highlighting. It colors each line's pattern and the wildcards in it, and each
attribute, whether set, unset with `-`, left unspecified with `!`, or given a
value with `=`. The structure tree lists the patterns and the macros that
patterns written `[attr]name` define. A line that Git ignores, such as one
holding a name Git does not accept, is left uncolored.

The directive configuration language covers the syntax that nginx, Apache httpd,
nftables, Netdata health alerts, and sysusers.d share: each statement starts
with a directive and ends at the end of its line, unless the line ends with `\`
or a list is still open. A `{` that ends a line opens a block and a `}` that
starts a line closes it, and only a whole line that starts with `#` is a
comment, unless the line before ends with `\`. In a file in which at least half
of the statement lines end with `;`, as nginx's and some nftables rulesets' do,
a `;` ends a statement, any `{` or `}` opens or closes a block, a `#` after
white space, `;`, `{`, or `}` starts a comment, a statement continues onto a
line that is indented further, unless that line sets a key or opens a section,
as an nginx argument list that runs over several lines does, and a quoted string
runs to its closing quote over as many lines as it takes. It colors directives,
quoted strings, `$name`, `${name}`, and `%{name}` variable references, numbers
with units such as `10s`, and the booleans `on`, `off`, `yes`, `no`, `true`, and
`false`. Netdata's `key: value` lines and Apache's section tags such as
`<Directory /srv>` are colored as directives and sections. A `{` that follows
`=` opens a list rather than a block, such as an nftables set, as does a block's
`{` that a comma follows on its line before any `;`, `{`, or `#`, or that a `}`
closes later on its line around content without a `;`, `{`, or `#`, counting
nothing inside quotes. The structure tree lists blocks, sections, and Netdata
`alarm` and `template` entries. `nginx.conf`, `httpd.conf`, `apache2.conf`, and
other `.conf` names that begin with one of those words select it, as do
`.htaccess`, `.nft`, `nftables.conf`, and `nft` shebangs. Another `.conf` file
uses it when it does not open with a shebang and its first line other than blank
lines and `#` or `;` comments starts a Netdata entry, opens an Apache section,
starts with a sysusers.d `u`, `g`, or `m` line, or starts with a word that
neither ends with `:` nor holds or precedes `=` and then holds a `;` or a `{`
that does not follow `$` or `%`. A `.conf` file that opens, after blank lines
and `#` comments, with a `---` document marker or an unindented key with no
value followed by an indented line or a sequence entry, as a Netdata collector's
configuration is, is YAML; one whose first line other than blank lines and
comments heads a section other than one of a systemd unit's is INI; and one that
opens with `{` is JSON.

Per-platform copies of a Swift package resolution, such as
`Package.resolved.android`, Xcode string catalogs (`.xcstrings`), CPU profiles
(`.cpuprofile`), and Firebase's `.firebaserc` are JSON as well. So are `.config`
and `.lock` files whose source opens a JSON object, as for `.cfg`.

Prose such as `AUTHORS` and `CNAME`, captured output (`.stdout`, `.out`), logs
and error output (`.log`, `.stderr`) that do not open with a JSON object,
checksum lists such as `SHA256SUMS` and `.sha256` files, version files such as
`VERSION`, `GO_VERSION`, `.python-version`, and `.nvmrc`, PID and port records
(`.pid`, `.port`), SSH `known_hosts` files (`known_hosts`, `ssh_known_hosts`,
and `github-known-hosts`), and keys and certificates (`.pem`, `.crt`, `.key`)
are plain text by name, so a shebang or an XML declaration at the start of their
content does not select another language.

Ignore files are colored by the rules of the tool that reads each one, for its
comments, negation, wildcards, and white space. `.gitignore` uses Git's
patterns, and so do `.denoignore` and Claude Code's `.worktreeinclude`, which
are written in Git's syntax. Each part of a Git pattern is colored: a leading
`!` that negates it, the wildcards `*` and `?`, a bracket expression, the `/`
between directories, and a backslash that makes the next character literal.
`.dockerignore`, a Docker ignore file named after its Dockerfile, such as
`Dockerfile.build.dockerignore`, and Podman's `.containerignore` use Docker's
patterns, which differ from Git's in that white space before a pattern, after
its `!`, and at its end, escaped or not, is not part of it, and in that bracket
expressions follow Go's rules, where only `^` negates one. `.bazelignore` lists
directories for Bazel to leave out, one literal path to a line, so `*` and `!`
have no meaning there. In all of them, a line that starts with `#` is a comment.

Go source named `.go` has syntax highlighting as well, and a structure tree of
the package clause, types, functions, methods, package-level constants and
variables, and the fields and methods each type declares. Go module and
workspace files, `go.mod` and `go.work`, have a language of their own, whose
structure tree lists each directive and the lines of its block. So do Go
checksum files, `go.sum` and `go.work.sum`, whose structure tree lists each
module over the lines that name it.

Graphviz DOT covers graph descriptions named `.dot` or `.gv`. The DOT that
`cf inspect graph --dot` and `cf piece map --format dot` print can be piped into
`cf view --language dot`. Each ID is colored by what it names: a graph, an
attribute, an attribute's value, a port, or a node. The structure tree lists
graphs and subgraphs, with the nodes that node statements declare in each. A
node that only an edge names is not listed.

Git configuration files use their own syntax highlighting as well. The language
covers `.gitmodules`, user and system configuration named `.gitconfig` or
`gitconfig`, a worktree's `config.worktree`, other files whose names end in
`.gitconfig`, and Git LFS's `.lfsconfig`. The structure tree lists sections with
the variables in each.

SQL covers `.sql` files in PostgreSQL's lexical syntax, which SQLite's follows,
or in MySQL's, for a file that holds syntax only MySQL reads, such as a
statement that starts with a `#` comment, an executed comment such as
`/*!40101 … */`, or a `DELIMITER` command, or one whose strings PostgreSQL's
syntax leaves open at its end and MySQL's closes, as it does for `'it\'s'`. In
MySQL's syntax, `#` starts a comment anywhere, `"…"` is a string, a backslash in
a string escapes the next character, executed comments are colored as
statements, and a `DELIMITER` command sets the text that ends a statement. A
PostgreSQL dollar quote that follows `AS`, `DO`, or a `LANGUAGE` clause holds a
function's or a block's body, which is colored as SQL when the statement names
no language or names `sql` or `plpgsql`, and the variables its `declare` section
names are colored as declarations. Any other dollar quote is a string, and so
are the lines of data that pg_dump writes after a `COPY … FROM stdin` statement,
and a line that starts with `\` is a psql command. The structure tree lists each
`create` statement, labeled with the kind of thing it creates and the name it
declares, and each `alter table` statement, with the columns each defines, apart
from one inside a MySQL executed comment that adds no columns.

The linker script language covers the scripts that tell GNU `ld` how to lay out
its output, named `.ld` or `.lds`, and those named `.lds.S` or `.ld.S`, which
pass through the C preprocessor before `ld` reads them, as do scripts with a
line that opens with `#include`, `#include_next`, or `#import` followed by `<`
or `"`, or with `#define`, `#undef`, `#ifdef`, or `#ifndef`, or with `#else` or
`#endif` and nothing after it but a comment. In such a script, the `#` and name
that open a preprocessor directive are colored as a directive, every branch of a
conditional directive is colored with only the first listed in the structure
tree, and `//` starts a comment. Elsewhere, `#` starts a comment, as it does for
`ld`. The structure tree lists the `SECTIONS`, `MEMORY`, `PHDRS`, and `VERSION`
blocks, the output sections, memory regions, program headers, and version nodes
each one declares, and the symbols the script assigns.

The pager also highlights systemd unit files named `.service`, `.socket`,
`.timer`, `.target`, `.mount`, `.automount`, `.swap`, `.path`, or `.slice`, and
a `.conf` drop-in whose first line other than blank lines and comments heads a
section that units hold, such as `[Service]`. It reads them as systemd does. A
line that ends in an odd number of backslashes continues on the next line that
is not a comment, and the first `=` on the joined line separates a key from its
value. Booleans, numbers, time spans, and `%` specifiers are colored as such.
The value of a setting that runs commands, such as `ExecStart`, is colored as a
command line, with its prefix characters, its program, and the environment
variable expansions systemd performs marked. The structure tree lists sections
with the keys in each.

OpenSSH authorized keys files, named `authorized_keys` or `authorized_keys2` or
with a name ending in either after `_`, `-`, or `.`, and `.pub` public key files
use their own syntax highlighting, which colors each key's options, type, data,
and comment. The structure tree lists each key by its comment, or by its type
when it has none.

A Jinja template, named with a `.j2`, `.jinja`, or `.jinja2` suffix, is colored
as the file it produces, whose language the rest of the name selects, with
Jinja's expressions, tags, and comments colored inside it. `deploy.sh.j2` is
shell. When the rest of the name selects no language, a shebang can select one,
and otherwise, as for `nginx-logrotate.j2`, the file is plain text. The
structure tree is that of the file the template produces. With `--language`,
`jinja` selects Jinja over plain text, and `jinja-` followed by another text
language's identifier or alias, as in `jinja-shell`, selects Jinja over that
language.

A Terraform template, the file OpenTofu's `templatefile` function reads, named
with a `.tftpl` suffix, is colored in the same way, so `startup-script.sh.tftpl`
is colored as shell, with its interpolations and directives colored as HCL code.
In the escapes `$${` and `%%{`, the first character is colored as the
template's, and the `${` or `%{` that the escape produces is colored as the
file's. With `--language`, `terraform-template` selects it over plain text, and
`terraform-template-` followed by another text language's identifier or alias,
as in `terraform-template-shell`, selects it over that language.

The binary language handles known binary filenames, input containing a NUL byte,
and input that is not valid UTF-8. It starts in a read-only rendered view with
16 bytes per hex-dump row. Printable ASCII bytes appear at the right of each
row. Other bytes use the same control-picture glyphs as the pager's pictures
mode. Use `--language binary` or its `bytes` alias to select it explicitly for
piped input. Interactive views retain at most 256 KiB and report the omitted
byte count when the complete size is known. Use `--plain` to stream the complete
dump without building it in memory.

Each language selects how bytes are decoded. Text languages currently require
valid UTF-8. The binary language keeps each raw byte unchanged. An explicit
language also selects its decoder, so an invalid UTF-8 sequence reported under
an explicit text language is an error rather than silently becoming binary. A
UTF-8 byte order mark is removed before parsing and restored when an edited file
is saved. Binary workspace files and Git blobs remain outside text diff editing
and TypeScript semantic lookup.

Automatic content detection is limited to binary input, structurally identified
raw unified diffs, and standard Git commit output. A raw diff starts at the
first nonblank line. Recognized shebangs, XML declarations, and transformed
compiler headers remain explicit selectors. A shared extension such as `.cfg` or
`.dat` consults the source for the evidence each language's metadata pairs with
it. JSON-, YAML-, Markdown-, Python-, and other language-shaped source is
otherwise not guessed from its syntax.

A diff shows its whole-diff change totals at the top right corner of its first
line: the added line count and the removed line count, colored like additions
and removals.

A diff colors its lines from the complete files on both sides of each change,
and parsing large files can take seconds. The interactive pager parses up to
131,072 characters of those files before it shows the diff, and shows the lines
of the rest as plain text. It parses them in the background while it takes keys,
and colors the files that have finished each time source as long as a sixteenth
of the diff, and at least 131,072 characters, has finished parsing since it last
colored them, and again once every parse has ended. A file stays plain until
both of its sides have finished parsing. Meanwhile, the status bar shows a
spinner and a gauge of how much of their source has been parsed, before the
current file's name, with the word "Highlighting" when there is room. Key hints
make way for the gauge, except the first two, Help and Quit. When files cannot
be parsed, the status line says so, with the reason the first one failed, and
they stay plain. A file saved before its parse finishes is parsed again as
saved, and a file opened from the viewer stops the parses. Output that is not to
a terminal is colored in full before it is written.

Dialogs share Up / Down, Page Up / Page Down, and Home / End for navigation.
Ctrl-F / Ctrl-B also page down / up. Pages follow the dialog's visible height,
with one row of overlap. While browsing, `j` / `k` and `J` / `K` move down / up,
Space and `b` / `B` page down / up, and `g` / `G` jump to the top / bottom.
Ctrl-N / Ctrl-P move down / up, and Ctrl-D / Ctrl-U move half a page.
Confirmation prompts use navigation keys to move the focus among their controls,
except while an input line has it; Space activates the focused button. Pressing
the primary mouse button on a button pushes it, and releasing it over the same
button activates that button. Releasing it anywhere else, or pressing a key
first, lets go of the button without activating it. Printable keys enter text
while a filter is active.

Some dialogs also hold check boxes, radio buttons, and input lines, drawn as
Turbo Vision draws them, and sliders. On a screen too short for all of a
dialog's fields, its buttons stay in view and its fields scroll to show the
focused one. Tab and Shift-Tab, like the navigation keys, move the focus through
those first and then through the buttons. Space toggles the focused check box,
and so does a click on it. Moving the focus to an input line selects its text,
so that typing replaces it. While an input line is focused, every key but Tab,
Shift-Tab, Enter, Escape, and Alt with a shortcut letter goes to it: typed text
goes in, Backspace and Delete (or Ctrl-D) delete a character, Alt-Backspace
deletes the word before the cursor, and Left, Right, Home, and End (or Ctrl-B,
Ctrl-F, Ctrl-A, and Ctrl-E) move its cursor. A click on an input line puts its
cursor where the click lands, and a click on its label selects its text. An
arrow at either end of the line says that its text runs on past that end. While
a slider is focused, the arrow keys move its thumb to the stop before or after
the one it is at, and Home and End move it to its ends. A click on a slider's
track moves it to the stop nearest the click. A check box's highlighted letter
toggles it, an input line's or a slider's moves the focus to it, a radio
button's selects it and moves the focus to its set, and a button's activates it.
Alt with the letter does the same wherever the focus is, including on an input
line or among radio buttons. Alt with a letter that is no control's shortcut
types into a focused input line the character the terminal says it typed, if
any, and otherwise does nothing. Enter activates the default button wherever the
focus is, unless it is on another button.

While a dialog is up, the viewer asks the terminal to report every key in full,
as the kitty keyboard protocol defines. In that mode, iTerm2 reports Option with
a letter as Alt with that letter even when its Option key is set to "Normal",
which otherwise types characters such as `ß`. A terminal without the protocol
reports Alt only when its Option key is set to send Escape first, which iTerm2
calls "Esc+" and Terminal calls "Use Option as Meta key".

Press `i` in a diff to open its file and commit list. The list starts in browse
mode. Press `/` to filter it by file name, commit hash, or commit subject. In
browse mode, Space pages through the entries, and `g` and `G` select the first
and last entry. Pressing the primary mouse button on an entry selects it, in
this list and in the list of files that Ctrl-X Ctrl-F opens. The `f`, `F`, `E`,
`T`, `M`, and `C` file-visibility keys remain active. On a commit row, `f` hides
all of that commit's files. Pressing it again shows them. Each commit row
reports its total added and removed lines under the selected count policy. The
list's summary reports added and removed lines for the complete diff and for the
files that are currently shown.

Use `<` and `>` to move to the preceding or following commit header, and `,` and
`.` to move to the preceding or following file header, in the main view or the
index list. From within a commit in the main view, `<` returns to that commit's
header, and from within a file, `,` returns to that file's header. The file keys
stop at hidden files too, and pass between the files of one commit and those of
the next. In the main view, these keys follow the order of the commits and files
in the input, including separate commits piped from `git show` or `git log -p`.
In the index list, they follow the order of the list, moving to the preceding or
following commit or file row.

Moving to a commit or a file with these keys, or from the index list, can bring
the last one to the top of the screen. Scrolling stops once the end of the diff
is at the bottom of the top quarter of the screen, and goes no further past that
point when one of these moves has already passed it.

Press `D` in that list to cycle its line-count policy. Normal counts include
every added and removed line. The second policy removes pairs within one file
whose text differs only in whitespace. The third also removes lines containing
only whitespace or comments. It compares the remaining lines without comments or
whitespace across the complete diff, so code moved between files does not count
as an addition and a removal.

Press `S` in that list to order the files within each commit, or all the files
of a diff with no commit, by net line change. Press it again to restore the
order of the diff. The list keeps its order when it is closed and opened again.
The files that add the most lines beyond those they remove come first, and the
files that remove the most beyond those they add come last, so a file with 100
added and 10 removed lines precedes one with 1,000 of each, which precedes one
with 10 added and 100 removed. Between files with the same net change, the one
with more changed lines in total comes first. The order uses the counts of the
selected count policy, and the policy line in the summary says when the list is
sorted.

Press `C` in a diff or in its list to hide the files whose changes touch only
comments, and press it again to show them. A Python or Starlark docstring is a
comment, and syntax highlighting colors it as it colors other languages' doc
comments. `C` compares the complete file before and after the change, using the
comments that syntax highlighting finds. It therefore selects only files in a
language whose highlighting marks comments, in a diff whose `index` line names
both versions of the file (as `git diff` does), and only when the versions the
viewer rebuilds from the repository or the working tree are the ones named.
Editing a comment's text, or adding or removing a line that holds only comments
and whitespace, leaves the code as it was. Where such a line can be content, an
error, or an attribute, as in XML text, JSON, or a Rust doc comment, adding,
removing, or editing it changes the file too. In YAML, adding or removing a
comment line changes the file only where the comment ends a scalar before lines
that would otherwise belong to it, or gives the last line of a block scalar a
line break that it lacked. A line that starts with `#` inside a YAML block
scalar, such as a shell comment in a workflow's `run: |` script, is part of the
scalar's text. A `#cloud-config` or `## template:` header at the start of a YAML
file, and the rest of a comment's line from a Helm or Jinja tag such as
`{{ x }}`, are colored as keywords and are not comments, because cloud-init and
template processors can act on them. A line that follows code ending with a
backslash continues that code, and a first line that starts with `#!` names the
program that runs the file, so both are read exactly as written. Adding or
removing a docstring that is all that the body of a class or function holds
changes the code. Adding or removing a comment on a line that holds anything
else changes the code, and so does a change to blank lines or other whitespace
outside comments. Each side is read on its own, so a comment marker that turns
unchanged lines into a comment changes the code. `C` never selects a renamed or
new file, a file whose mode changes, or a file whose byte order mark is added or
removed.

Markdown files can switch between the source and a rendered terminal view with
`V`. The rendered view formats headings, emphasis, links, quotes, lists, task
markers, tables, rules, and code. The same view is available for Markdown files
inside a unified diff; diff markers, addition and deletion tints, line
positions, and hunk expansion remain in place.

Press `P` to push the branch checked out in the repository the viewer runs in,
as it stands, to the branch of the same name on `origin`. The push is forced,
but fails rather than discard commits on `origin` that the branch has never
included, even when they have been fetched. A dialog says which branch it pushes
where, then shows git's output as it arrives, with an Abort button that stops
the push. Up, Down, Page Up, Page Down, Home, End, and the mouse wheel scroll
the output, and Left and Right move the focus between the buttons. When the push
ends, the dialog adds how it ended, and two buttons replace Abort. Close leaves
that summary in the status line. Quit (`Q`) closes the viewer, first offering to
save any unsaved edits. Git asks nothing on the terminal while the viewer holds
it; a question such as a key's passphrase goes to the program `SSH_ASKPASS`
names, and fails when it names none. `P` refuses to push `origin`'s default
branch, and refuses when `origin` names no default branch or cannot be asked
which it is. It asks `origin`'s server which branch that is, with
`git ls-remote --symref`, when a push starts, before any question below, and
shows what git prints only when that fails. The push that the question confirms,
and any retry of it, uses that answer rather than asking again. Asking is a
connection to `origin` of its own, which can mean one more passphrase prompt or
security key touch. The viewer asks the server because the
`refs/remotes/origin/HEAD` that git sets when it clones stays as it is when the
default branch changes. It also refuses a checkout not on a branch, and refuses
when git started the viewer as its pager for a different repository.

The push and land dialogs draw what the viewer says in bright text, and the
names it mentions, such as a branch, a repository, a commit, or a pull request's
number, in a second bright color, with a blank line between paragraphs. Each
line that says what the viewer is doing, such as "Pushing feature to origin...",
ends in three dots, and the latest step still running also has a spinner after
them. A line that waits for someone, as the request to touch a security key and
the wait for a pull request to open or merge do, has neither. Once a step ends,
it shows a check mark, or a cross when it failed or was aborted; when a step
fails inside another, such as the touch of a security key while a pull request
is created, only the step that failed shows the cross. Git's output, the reason
GitHub gives for refusing a request, and the message touch-gate gives when it
creates a pull request without naming it are quoted: indented two columns, in
the dialog's ordinary color. When color is on, each web address and pull request
number in the dialog is a link for terminals that open links.

When `origin` already has the branch, as git last fetched or pushed it, the
dialog asks before pushing. It says which commit `origin`'s branch is at, and
what pushing would do to it: add commits, replace it, removing the commits that
the checkout does not have, or leave it as it is. In a shallow checkout, whose
history git cannot count to the end, it says so in place of the counts. It also
gives the number and address of the pull request open from the branch, which it
looks for as `L` does, below, or says that there is none, or why it could not
look. It looks for the pull request while it asks `origin`'s server for its
default branch, and asks whether to push once both are done. Once the server has
answered, Abort stops the search, and the dialog asks without it; before then,
Abort stops the push. Push (`u`) then pushes, its output following the question,
and Cancel takes the dialog down. No button is the default, so Enter does
nothing until a button has the focus, and pressing `P` again does not push.

When git fails to push or is aborted, as it can when the network is unreliable,
or does not learn which branch is `origin`'s default, a Retry push button (`P`)
starts the push again, unless git says the push was rejected, or GitHub says the
account has no permission to push, which pushing again cannot change. The retry
asks before pushing, as `P` does, unless the question had confirmed the push
that failed. Each later push's output follows the earlier one's in the same
dialog.

Once the push succeeds, the settings say what happens next, and the radio
buttons under "Pull requests" choose one of the four ways below. The first and
the third act on the page for creating a pull request that the server's reply
may offer, which GitHub does when the branch has new commits and no open pull
request. The second and the fourth create the pull request after any push that
succeeds, including one that had nothing new to push, unless the branch already
has an open pull request, which they look for as `L` does, below. The pull
request goes to the GitHub repository of the remote named `upstream`, `github`,
or `origin`, whichever is the first to name one, and merges into that
repository's default branch from the branch on `origin`. When that remote is
`origin`, its default branch is the one the push already asked `origin`'s server
for. Otherwise, when the viewer has to ask GitHub for the open pull request, it
asks GitHub for the repository's default branch at the same time, which makes no
git connection to the remote. Create PR, after a creation fails, keeps to that
default branch once it has learned it. The created pull request's title and
description are the subject and the rest of the message of the branch's oldest
commit that the default branch, as last fetched, does not have, leaving out
merges and commits whose changes that branch already has.

- "Just push, and link to them": the summary gives the page's address, which the
  status line makes a link for terminals that open links.
- "Use the GitHub API": the viewer creates the pull request with GitHub's REST
  API, using `GH_TOKEN`, `GITHUB_TOKEN`, or else the token `gh auth token`
  prints.
- "Show them in the browser", the default: the viewer opens the page in the
  browser.
- "Use touch-gate and a security key": the viewer asks a touch-gate server to
  create the pull request with the token the settings name. The dialog asks for
  the named security key to be touched, as "Touch the “carthusian” security key
  to create a PR.", and the server acts only once it is. While it asks, a
  drawing of a security key with a yellow touch pad comes in from past the right
  edge of the screen and plugs into the dialog's right side, speeding up as it
  goes and taking 350 milliseconds, and then the green light along the key's top
  and bottom edges blinks. On a terminal too narrow for the plugged-in key
  beside the centered dialog, the dialog moves left, and narrows if it must, to
  make room. A dialog too short to hold the key draws none. As soon as the
  security key is touched, the light stops blinking and stays lit in blue, that
  step is done, and the dialog shows a step that sends the server the approval.
  If the step fails instead, the key is shown plugged in with its light out.
  When a security key fails, the summary says what libfido2's error means, as
  "the security key stopped answering", followed by the tool and the error's
  name, or else gives what the tool printed. The server's address, its
  certificate, the secret its clients share, and the registered security keys
  come from `~/.config/touch-gate`, as the touch-gate project's client keeps
  them, and the viewer talks to the security key through libfido2's
  `fido2-token` and `fido2-assert` tools.

When creating the pull request with the GitHub API or touch-gate fails, or is
aborted, the dialog says what went wrong, and a Create PR button (`P`) tries
again, with the settings as they are then, its output following the failed
attempt's. Trying again looks for an open pull request first, in case the failed
attempt created one.

When GitHub refuses a creation or a merge, whether the viewer asked it directly
or through touch-gate, the summary gives GitHub's status and the message its
reply gives, as "GitHub answered 405: Merge already in progress". The button
that tries again is left out when the status says the request itself cannot
succeed: 404 (not found), 405 (not allowed), 409 (in conflict), or 422 (not
valid).

Press `L` to land the checked-out branch's open pull request; `l` pans right,
and `h` and `H` pan left. A dialog like the push's opens at once, saying what it
looks for, and its Abort button stops the search. The viewer looks for the pull
request in `~/.cache/github-prs.tsv`, a list of open pull requests that another
program keeps, one a line as its repository, branch, and number separated by
tabs. The list does not say whose fork a branch is in, so unless it names
exactly one pull request for the branch, the viewer asks GitHub. When the branch
has no open pull request, or the viewer cannot land it, the dialog says so. With
the first radio button, the dialog gives the pull request's address. With the
third, the viewer opens the pull request in the browser, or, when no browser can
be opened, gives its address as the first does. With the second or the fourth,
the viewer asks GitHub's GraphQL API how GitHub's page would merge the pull
request: by the method the token's account last used, or else by the
repository's default. GitHub's merge API itself merges with a merge commit
unless told otherwise, which a repository that allows only squashing or rebasing
refuses. With the second radio button, the dialog then asks whether to merge
that way, with Merge and Cancel buttons in place of Abort. No button is its
default: Enter does nothing until Tab or an arrow key has moved the focus to a
button, while a button's letter acts at once. With the fourth, the touch of the
security key approves the merge, so the viewer asks nothing first. The viewer
merges the pull request with GitHub's API or touch-gate in the same dialog, its
output following what the dialog found. The merge happens only while the pull
request's head is the commit the viewer has checked out. Asking for the merge
method needs a GitHub token, from the same places the API uses. When the merge
fails or is aborted, a Merge PR button (`P`) merges the same pull request, at
the same commit and by the same method, again, with the settings as they are
then, without looking for it again and without asking first. When a creation or
a merge is aborted after its request was sent, it may have happened anyway, and
the summary says so.

Press `O` to open the settings dialog. Below the radio buttons, an input line
holds the name of the token the touch-gate server uses. Its check box, "Quit
when the pull request opens or merges", has the viewer quit as soon as it
creates or merges the pull request, printing its address as described below, and
otherwise has it watch the GitHub webhook relay while the push or land dialog is
up. The relay passes on each delivery of the organization's GitHub webhook as it
arrives, and keeps none for a subscriber that was not connected;
`github-webhook-relay/README.md` in the infra repository describes it. The
dialog's last input line holds the `host:port` of the relay's subscriber
listener. When the push succeeds and the server offers a page for creating a
pull request, or `L` finds the pull request with the first or third radio
button, the viewer connects to the relay, and gives the address or opens the
page once it has connected or failed to. While it connects, Abort, or an
interrupt, gives up on the connection. When a delivery reports that a pull
request was opened from the pushed branch, at the pushed commit, in the GitHub
repository that `origin` names, or that the pull request `L` found merged, the
dialog gives the pull request's address, unless how the task ended already gave
it, and says it is quitting, and once the delay that the "Delay before quitting"
slider below sets has passed the viewer closes the dialog and quits as Quit
does, unless the dialog was closed meanwhile. Pressing Quit in that moment quits
at once, for the pull request all the same. With no delay, the viewer quits at
once, without giving the address in the dialog. Quitting once the viewer creates
or merges the pull request works the same way. Once the screen is restored, it
prints the pull request's address on the terminal. The address is printed only
when the viewer quit for it, so a quit after cancelling the save prompt it
raised prints nothing. When the viewer would watch the relay, in the cases above
where it connects to it, the dialog shows, under how the task ended, a step that
connects to the relay and then one that waits for the pull request, or says why
it is not watching: no relay is set, `origin` is not on GitHub, or the
connection failed or ended. Closing the dialog stops the watch.

Under the check box, the "Delay before quitting" slider sets how long the dialog
says it is quitting before the viewer quits, from none to 10 seconds on a
logarithmic scale, and two seconds unless it is set. Its stops are ten to each
power of ten from 16 milliseconds up, rounded to two significant digits. The
first, 16 milliseconds, counts as no delay: the dialog shows it as `none`, and
the viewer quits at once. It shows the others as `20 ms`, `25 ms`, `32 ms`, and
so on up to `7.9 s` and `10 s`.

The viewer keeps these settings in git's configuration, as the strings
`cf-view.pullRequestTool` (`link`, `api`, `browser`, or `touch-gate`) and
`cf-view.touchGateToken`, the boolean `cf-view.quitOnPullRequest`, the number of
milliseconds `cf-view.quitDelay`, and the string `cf-view.webhookRelay`, so the
`git config` command can set them too. A delay outside the slider's range is
read as the nearer end of it, so that 16 or less is none, and one that git
cannot read as a whole number as two seconds. A delay that is not one of the
slider's stops is kept until the slider moves. OK saves each setting that
differs from what the dialog opened showing. It saves it in the configuration
file that git read the setting's value from, which may be a file another one
includes, so that git then reads the new value. A value read from the machine's
own configuration file, or set nowhere, is saved in the user's global
configuration file instead.

In the main view, `b` shows or hides the blame column in place of paging up;
Page Up and Ctrl-B still page up there. The column takes the right 20 columns of
the screen when the terminal is at least 40 columns wide. Each line's entry is
how long ago the commit that last changed it was written, then the author's
name, cut to fit. The age is a whole number of seconds under a minute, minutes
under an hour, hours under a day, days under a year, and years after that, each
rounded to the nearest, so that 59.6 seconds reads `1m`: `45s`, `3h`, `168d`,
`2y`. When the repository's default remote (the one `git fetch` uses when given
none), or else `origin`, or else another remote, is on GitHub, each entry is a
link to its commit's page there, for terminals that open links. Links are drawn
only when color is on. A run of adjacent lines from one commit shows its entry
once, on the first of them on screen. A file's lines are blamed as the viewer's
text, so edited lines read `uncommitted` before they are saved. In a diff, a
file that follows a commit header is blamed as it stands in that commit. Any
other hunk is blamed as its file stands in the working tree, and only while that
file still holds the hunk's added and context lines where the hunk places them.
A commit header, and the lines after it that are not part of the diff, such as
the commit's author, date, and message, show the commit's own entry when the
viewer can find the commit's repository: when the commit was authored, and its
author. Such a line edited since the view was loaded or last saved shows
nothing. A removed line that follows a commit header is blamed as its file
stands in the commit's parent. For a merge, that is its first parent, or the
parent that a header from `git log -m` names. A removed line that follows no
commit header is blamed as its file stands in the checked-out commit. Either
way, a removed line shows an entry only when the diff's `index` line names that
version of the file. So in a diff that compares with some other version, such as
`git diff HEAD~2`, a removed line shows nothing unless its file is the same
there as in the checked-out commit. The column fills in as git finishes reading
each file and commit in view. Turning the column on when no line on the screen
can be blamed says so in the status line. When git cannot blame a file, the
status line says why, and the viewer does not try that file again.

Press `\` in the interactive pager to cycle through unwrapped lines, hard
wrapping, and word wrapping. Hard wrapping fills every screen row before it
continues. Word wrapping breaks at whitespace and indents each continuation row
by the width of the line's leading punctuation and whitespace. A row is drawn
unindented when it could hold the rest of the line only without the indentation,
or when it is too narrow for the indentation and any text. Either way, a row
does not start in the middle of a character that takes two columns, such as a
Han character or an emoji. A character the edge of the screen would cut in two
when lines are not wrapped is left blank.

Press `c` to cycle how non-printable characters are shown. The pager starts in
the ANSI color mode, which applies color escape sequences to the text that
follows them instead of showing them. It also advances each tab to the next
column that is a multiple of 4, counting the columns drawn from the start of the
line. It draws a character overstruck through backspaces once, the way a printer
would: struck over itself it is bold, and struck over an underscore it is
underlined. Other characters struck together draw the last one struck, as a
terminal would. This is how `man` marks emphasis, so a manual page that `man`
formats for `cf view` keeps its bold and underlined text. Other control
characters appear as their control-picture glyphs, such as `␇` for a bell. The
hidden mode drops every complete escape sequence that starts with `ESC [`, and
shows each run of other control characters, including the escape characters of
other sequences, as one `…`. The pictures mode draws each control character as
its control-picture glyph, such as `␉` for a tab, one column per character.
Editing always uses the pictures mode.

Redirected text output keeps the source text verbatim by default and adds ANSI
color only when the selected color mode permits it. Binary output uses its
hex-dump view by default. Pass `--rendered` to start in, or print, another
language's rendered representation when one is available. Editing from a
rendered view returns to source first.

```bash
cf check pattern.tsx --show-transformed --no-run | cf view
cf view .github/workflows/deno.yml
cf view scripts/analyze.py
git diff upstream/main | cf view
cf view --rendered README.md
generate-source | cf view --filename generated.py
generate-markdown | cf view --language markdown --rendered
generate-bytes | cf view --language binary
```

## Interactive shell

`cf sh` opens shuttle: a prompt carrying a **place**, lines read against it, and
one connection held open for the whole run. `cfsh` is a forward to the same
command — the space elided, one name at two spellings — so `cfsh -s my-space`
and `cf sh -s my-space` are one thing. Shuttle is what the thing is called; `sh`
is what you type, the way Fabric is called Fabric and typed `cf`.

It takes the three flags every command with a space and an identity takes —
`--api-url`, `--identity`, `--space`, with `CF_API_URL`, `CF_IDENTITY` and
`CF_SPACE` behind them — so a session that already exports those needs no flags.
The design is
[`docs/plans/shuttle/README.md`](../../docs/plans/shuttle/README.md).

A place is the context that fills in the levels a reference leaves out: a space,
optionally a piece, optionally a path inside it — and a **scope**, the
per-identity overlay every read goes through. Both halves stick as you navigate,
and both show in the prompt.

```text
shuttle / @space> cd slugs
shuttle /slugs/ @space> cd board
shuttle board @space> get title
"verb contracts"
```

The prompt names shuttle rather than the command, the product being what a
prompt says it is. It is the short surface: it leaves the space out, since one
shuttle serves one space for its whole run, and shortens nothing else. A piece
shows by the name the space's index confirmed for it, and by its handle where no
name was confirmed. `pwd` is the complete address — every level, the piece by
handle, the scope written even when it is the base — which is what to copy.

A `pieces` listing uses the registered target's full reference when its space,
scope, or path differs from the current place. A target in another space keeps
that address in the listing; `cd` refuses it because a shuttle connection serves
one space. It does not substitute the current space for the target's space.

`cd` reads before it moves: a slug resolves to the piece it names, a handle is
looked up in the space's identifier index, and a path that is not there is
refused with the keys that are. A scope on its own is read the same way — the
same id under two scopes is two documents, so `cd .@session` is a move onto a
place like any other. `@` is data off that head, so `cd @session` reaches a key
of that name, and a refusal that finds none offers `.@session`. The place holds
the piece rather than the slug, so a slug repointed mid-session moves the name
and never the place. `slugs` and `pieces` are reserved as the first segment of a
rooted reference as well as at the root, so `cd /slugs/board` is the same as
`cd /` then `cd slugs/board`. That is the one place the shell reads a reference
differently from the rest of `cf`, which takes those two as ordinary slugs;
[#6992](https://github.com/commonfabric/labs/issues/6992) retires the difference
by refusing them as slug values.

A relative operand is the cell reference grammar's
([`docs/specs/cell-reference-grammar.md`](../../docs/specs/cell-reference-grammar.md)),
read by that grammar's own reader: a head — `.` for where you stand, or a run of
`..` — and then a path in which every segment is a key. `a/../b` is three keys,
`~1` escapes a `/` inside one, and a trailing `/` inside a piece names the empty
key. The head's climbs walk back the way you came, so `cd ..` from a piece
reached through `slugs/` returns to `slugs/`. `#argument` on a head or on a
piece segment selects the piece's arguments cell, which `get` reads and `cd` and
`ls` refuse, a place always standing in a result. A listing prints a key that
would read as anything else behind the `.` head — `./..`, `./-x` — and `pwd`
writes the place as `//<space>/<piece>@<scope>/…`.

| Verb                          | What it does                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                    |
| ----------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `cd <ref>`                    | Moves the place, once the fabric says it is there. Takes relative references — `.` for where you stand, a run of `..` climbing back the way you came, `.@scope` for the scope, and a literal path after them — and `-`, `/`, rooted and complete references, slugs, `%n` rows, and `#name` entry points.                                                                                                                                                                                                                                                        |
| `ls [<ref>]`                  | Lists what stands at a place, defaulting to where you stand: a space root's facets, the slugs the index records, the space's pieces, or the keys under a cell. The operand is `get`'s, less the `#argument` member, and listing a target renumbers the rows, so `%n` selects what it just showed; `cd %n` moves only within the current space. Rows are numbered, a row that is one of the piece's callables says so, a piece shows the name it carries beside the handle that reaches it, and one screenful is written. `--limit <rows>` overrides the height. |
| `pwd`                         | The complete address of the place, both dimensions.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                             |
| `get [<ref>]`                 | Reads the value at a cell, defaulting to where you stand. `#argument` on a head or a piece segment reads the piece's arguments cell, as in `get .#argument/title` or `get /slugs/board#argument/title`. Takes `cf cell get`'s read options — `--filter`, `--select`, `--schema`, `--json` — and writes one screenful of JSON, or the whole value under `--json`.                                                                                                                                                                                                |
| `set <ref> <value>`           | Writes a value at a cell, which copies rather than links. The value is JSON, and a bare word is the string it spells. `-` is refused, standard input being the keyboard.                                                                                                                                                                                                                                                                                                                                                                                        |
| `edit [<ref>]`                | Opens a cell's value in `$EDITOR` and writes back what you save. A value JSON cannot carry is refused before the editor opens, and text that will not parse is refused with the file it is still in.                                                                                                                                                                                                                                                                                                                                                            |
| `link <ref> <ref>`            | Writes a reference at the second cell naming the first, `ln -s`'s order. The one spelling that makes a cell read another cell.                                                                                                                                                                                                                                                                                                                                                                                                                                  |
| `call <ref> <name> [input…]`  | Invokes a piece's verb. The verb name opens the callable's own section, so its schema-derived flags follow bare and `--` closes it. A callable handle off `verbs` carries the name already, as in `call %4`.                                                                                                                                                                                                                                                                                                                                                    |
| `verbs [<ref>]`               | Lists a piece's callables, numbering each so `call %n` invokes it. `--all` shows the rows the marks hide.                                                                                                                                                                                                                                                                                                                                                                                                                                                       |
| `describe [<ref>]`            | The page `cf piece describe` writes: what the piece is, what it holds, and what it takes. `--all` as above.                                                                                                                                                                                                                                                                                                                                                                                                                                                     |
| `wish <#name>`                | Resolves a named entry point, exactly as `cf wish` does.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                        |
| `watch [<ref>]`               | Arms a watch on a cell and opens the value view onto it. `q` closes the view and leaves the watch armed; an armed watch writes one line above the prompt per settled change. A cell already watched is refused. The view scrolls with `j`/`k` and the arrows and `g`/`G`, finds text with `/` and `n`/`N`, opens the watched cell in `$EDITOR` with `e`, and runs any shuttle line with `:` — the line runs where a line typed at the prompt runs, and what it produced joins the transcript when the view gives the screen back.                               |
| `watches`                     | Lists the watches this run has armed, numbering each so `unwatch %n` disarms one.                                                                                                                                                                                                                                                                                                                                                                                                                                                                               |
| `unwatch <handle>`            | Disarms the watch a `watches` row numbered. The row carries the cell its watch is armed on, so it names the watch it showed.                                                                                                                                                                                                                                                                                                                                                                                                                                    |
| `more`                        | Writes the next page of a listing or a value that did not fit, a listing continuing under the numbers it already gave its rows.                                                                                                                                                                                                                                                                                                                                                                                                                                 |
| `xpwd`                        | The external working location, whole — the one working position outside the fabric.                                                                                                                                                                                                                                                                                                                                                                                                                                                                             |
| `xcd <path>`                  | Moves the external working location, and writes where it landed. The operand is read on that plane already, so `xcd ../foo` and `xcd /tmp` need no scheme. A whole schemed path works too (`xcd file:~/data`), and must be absolute. The location stands on `file:` and nowhere else: a plane is moved through, and `https:` answers a read rather than what stands under a path.                                                                                                                                                                               |
| `where [<dimension> <value>]` | With no operand, the whole ambient record: the connection, the place `pwd` prints, the external location `xpwd` prints, and what this run is watching. With a dimension and a value, it sets the light ones — `where scope @session` moves the scope as `cd .@session` does, and `where external file:/tmp` moves the external location as `xcd` does. The api endpoint, the identity and the space are fixed at launch, and restarting is what switches them.                                                                                                  |
| `help [<verb>]`               | Lists the verbs, or writes one verb's page. `<verb> --help` writes the same page.                                                                                                                                                                                                                                                                                                                                                                                                                                                                               |

`watch` is the live half. It arms a **watch** — a subscription on one cell that
outlives the view that opened it — and opens the value view onto that cell: the
value as JSON, scrollable with `j`/`k` and the arrows, `g` and `G` for its ends,
and `q` or `ctrl-c` to come back to the prompt. `/` finds text in the rendering
and `n`/`N` move between the matches; `e` opens the watched cell in `$EDITOR`,
which is the trip `edit` makes; and `:` runs any shuttle line without leaving
the view — where a line typed at the prompt runs, against the place the shell
stands at, and under the same `ctrl-c`, which stops the line rather than closing
the frame while one is in flight. What a line produced joins the transcript when
the view gives the screen back, the frame carrying its first line until
something replaces it. The frame's bottom edge offers what it answers to in
whichever of those states it is in. What the design's key table has beyond them
is drilling — `enter` and `backspace` — which wants a row to drill from and
arrives with the list view. The two halves are separable on purpose: `q` closes
the view and the watch stays armed, and every settled change to a watched cell
then writes one line above the prompt naming the cell that changed, as in
`watch board/replies @space: changed`. It says that the cell moved rather than
what it moved to: `get` reads the value out, and the view shows it moving.
Scrollback is never rewritten: liveness lives in those lines, and the view draws
on a screen of its own.

A change is what is reported rather than a value: the first reading of a cell is
the baseline and writes nothing, and a recomputation that landed on what was
there writes nothing either. A repaint and a line come once per quiet runtime
rather than once per value on the way there, and nothing waits on a clock to
decide that. `watches` numbers what is armed and `where` names it; `unwatch %n`
disarms one.

Foreign piece rows retain their complete targets when selected; `cd` refuses to
move into a foreign space. A listing numbers its rows, and `%n` names a row
until the next listing replaces the numbering — `more` continues the current one
rather than starting another. `cd %3` and `get %1/title` act on what a listing
showed, and `call %4` invokes a callable row without the receiver or the name
being written again: a row carries its kind, and the place the listing was read
at is the receiver. A row nothing stands at, a callable among them, is a row
`cd` refuses and `call` invokes.

Reaching into a piece starts it, so what a read serves is what a running pattern
holds rather than what was last committed. Every verb that touches a piece
reaches in — `cd` onto one, `get` and `ls` inside one, and each of the writes
and calls — while a place that is no piece starts nothing, there being no
pattern behind a facet. A piece is started once for the run, counted by the
piece the walk resolved to rather than by the path that reached it: two lines
writing two fields of one piece start it once, and two lines reaching two
members of one collection start two.

Shuttle holds a second working position, outside the fabric: `xcd` moves it and
`xpwd` prints it. Its argument is on that plane already, so a plain path moves
it without naming a scheme — `xcd ../foo`, `xcd /tmp` — and a schemed path must
be absolute, so `xcd file:/tmp/out` names a place and `xcd file:out` is refused.
A run starts at the directory the shell was started from.

The location stands on `file:` and nowhere else, because a plane is stood in by
moving through it and only `file:` answers what is under a path: `https:` has no
listing and no traversal, so `xcd https://…` is refused for what the plane
cannot answer rather than for anything shuttle has left undone. The two
positions move independently: `cd` leaves the external location where it was,
and `xcd` leaves the place where it was.

A line is split POSIX-style — whitespace separates, quotes group — so a value
holding a space is one operand when it is quoted, and anything shuttle prints as
an operand is quoted where it has to be. Every refusal carries its reason. A
read that failed is different: it is reported and the prompt reads the next
line, since a shell whose server went away is still a shell.

`ls` and `get` each write one page and hold the rest, because a listing of a
populated space and the result of a piece are both larger than a screen. The
page is the terminal's height less the prompt's own row, less one more for the
status line saying how many lines were held back; `more` writes the next one.
The bound is in screen rows rather than in lines, so a line wider than the
terminal costs the rows it wraps onto — a value that is one long string is
bounded as readily as one that is two hundred lines. A piece's `$UI` node is
stood in for rather than written out, unless the line names the fields it wants
— it is a vnode tree with data URIs in it, and `--select '$UI'` is what reads
it.

The keys are read while a line is running, so a slow server holds up neither the
keyboard nor the screen. What you type during the wait is drawn as you type it,
into the line that will run next; `enter` under a running line is held and runs
that line the moment the prompt is free, against the place the line before it
settled on. `ctrl-c` cancels the line in flight and drops what was typed ahead
of it. Cancelling reaches the line and not the server: a read already sent
finishes into nothing, and the checks along the way are what stop it taking
effect, so a `cd` you cancelled leaves you where you were.

Everything a run writes lands above the line being edited, with the prompt drawn
again beneath it — a line's own outcome, the warnings a connection writes for
itself, and a pattern's `console.log` once a piece runs in the session. That one
door holds every character a terminal acts on to the glyph naming it, a line
break excepted, so nothing a user program logged can move the cursor off the row
it was given.

After the split, a token opening with `-` is an option up to a bare `--`, and
every other token is an operand. `-` on its own stays an operand, being the
previous place and the stdin sentinel, and a bare `--` ends the options, so a
key called `-x` is reached by `cd -- -x` or by `./-x`, which is what a listing
prints for it. The parse is `cf`'s own — the one a `cf` command reads its flags
through — so a flag is spelled and refused here as it is on a `cf` command line,
and `--help` is the option every verb takes.

`call` reads that rule the other way, because its operands carry a callable's
own flags. The parse stops at its first operand, so
`call topics/3 search
--query milk` hands `--query` to the callable rather than
refusing it, and the bare `--` closes the callable's section instead of quoting
an operand. Its own options are still its own: they are the ones written before
the receiver, so `call --help` writes this verb's page.

A callable's page is not reached by writing an option where its name goes. A
name in that shape is one nobody can type: the option grammar reads such a token
as an option wherever one may be written, and the single place it does not —
inside the callable's own section, past the name — is a place a name cannot be.
So `call topics/3 --help` is refused rather than sent to the fabric as a
callable called `--help`, and the refusal says why; where the name was `--help`
or `-h` it also points at `verbs`, which lists what the piece can be asked to
do.

The line editor is `lib/view`'s `EditBuffer` over its own key decoder, bound to
Emacs keys: `ctrl-a`/`ctrl-e` and `home`/`end` for the ends of the line,
`ctrl-b`/`ctrl-f` and the arrows for a character, `alt-b`/`alt-f` for a word,
`backspace` and `delete`/`ctrl-d` to delete, `ctrl-w`/`alt-backspace` and
`alt-d` to kill a word, `ctrl-k` and `ctrl-u` to kill to the end of the line and
to kill the line, `ctrl-y`/`alt-y` to yank and cycle, `up`/`ctrl-p` and
`down`/`ctrl-n` to walk the lines you have typed, `ctrl-c` to abandon the line
or cancel the work in flight, and `ctrl-d` on an empty line to end the session.

`up` and `down` walk this run's own lines — nothing is written to disk and
nothing survives the process. What they walk is those lines and the line you
were typing, so `down` back past the newest returns it, and a half-typed change
to a recalled line is still there when you come back to it. A line with nothing
on it is not recorded, nor is one you just ran again, and neither end wraps
round. Running a line or pressing `ctrl-c` returns you to the line being typed.

`tab` completes the token the line ends in: a verb where you have typed none,
and after a verb whatever that verb takes at the position you are typing at — a
verb name for `help`, and the rows that stand where you stand for the verbs that
reach one. A verb taking two operands answers per position rather than once:
both ends of a `link` are places, `set`'s path is a place and the JSON value
after it is nothing anything could list, and `call`'s receiver is a place while
the callable's name after it belongs to that receiver rather than to where you
stand. What it writes is what `ls` prints for the same row, so a name needing
quotes arrives quoted and a name a reading would take arrives behind the `.`
head; where several rows agree only as far as a partial that would need quoting,
nothing is written and you type on. Completing under a place is a read, so it
runs beside the keys the way a line does: `enter` typed under it is held and
runs the line it completed, `ctrl-c` cancels it, and a read that failed writes
nothing rather than saying so. What it completes is the token at the end of the
line, so a cursor elsewhere leaves the line alone — and the token is the one the
split reads, so a space you quoted or escaped stays inside its token rather than
starting a new one.

Nothing turns a candidate down for its shape. What bounds a completion is which
rows stand where you stand, so `cd slugs/bo` at a space root writes nothing —
not because a rule forbids the `/`, but because no row standing at the root is
called that. A row whose own operand carries a `/` completes exactly as any
other does.

The code is `lib/shuttle/`: `run.ts` composes a session, `place.ts` holds the
place and what `cd` refuses, `connection.ts` the one `PiecesController` a
process holds, `line.ts` the split and the printing that inverts it,
`options.ts` the option grammar over the tokens after a verb, `listing.ts` what
`ls` reads and what each row turns out to be, `handles.ts` what a `%n` operand
names in it, `verbs.ts` the dispatch — which writes nothing — `vocabulary.ts`
the shuttle, the deps and the acts every verb is written in, `editor.ts` the
round trip `edit` makes through `$EDITOR`, `help.ts` the form a verb's account
of itself prints in, `page.ts` how much of a rendering one page holds,
`value.ts` how a value the fabric holds is written, `session.ts` what the last
listing numbered, what `more` writes next and which pieces the run has started,
`prompt.ts` the loop that reads keys and runs a line beside them, `history.ts`
the lines that loop has read and the traversal over them, `editing.ts` the table
of what a key does to a line being typed, which that loop and a view's command
line both read, `completion.ts` what `tab` finishes, `watch.ts` what a watch is
and the line each settled change writes above the prompt, `lens.ts` the value
view and every key it answers to, `announce.ts` what a connection and a pattern
write onto that loop's out-of-band line, `record.ts` the form `where` and `pwd`
share, and `paint.ts` and `terminal.ts` the escape sequences and the raw mode
under it.

Each of those is driven by a unit test with nothing behind it — no server, no
piece, and no terminal — so what the shell does when all of them are real is a
claim no case there makes.
[`integration/shuttle-over-a-terminal.sh`](integration/shuttle-over-a-terminal.sh)
is where that claim lives: it deploys a fixture into a fresh space, opens
`cf sh` on a pseudo-terminal, and reads back the drawing a line at a time — what
the shell said, and the prompt it then drew.

The writing verbs are read twice there, and the transcript is the weaker of the
two readings. A `set` that receipted a write it never made, and a `call` that
settled without running the handler, both draw exactly what a working one draws
— so the session's writes are read again from outside once it has ended, over a
connection it never held. What the shell said is the claim; what the fabric
holds afterwards is the evidence.

That second reading is taken at the end, so what it establishes is the state at
the end rather than that every write landed: a cell written more than once
carries only its last value, and a value another line would have produced anyway
reads the same as one this line produced. So the walkthrough says which write
each reading speaks for. One `set` goes to `settings/note`, a path nothing else
in the session touches, and that one is established end to end at its own
address; the writes the sweep cannot speak for rest on the shell's own read on
the line after each, which catches a receipt with no write behind it but cannot
see whether the write committed.

## Cell references

`cf cell` holds the commands that act on a cell: `get` and `set` for its value,
`get-label`, `set-label` and `release-by-intent` for the CFC label on it. Each
takes a reference.

A reference names a cell, and one grammar covers every part of the name:

```
//<space>/<piece>[#<member>][@<qualifier>…][/<path>]
/<piece>[#<member>][@<qualifier>…][/<path>]
```

`<space>` is a space name or a DID; `<piece>` is a slug or a handle
(`of:fid1:...`). `did:key:...` and `fid1:...` both say what they are, so neither
can be mistaken for a name and one token holds whichever spelling the caller
has. `//my-space/tracker/items/0` and `//did:key:z6Mk.../of:fid1:abc.../items/0`
are the same shape.

This is the one reference syntax of the fabric — the same structure names the
same cell in patterns, in the shell, and here. What differs between those
readers is what each can resolve, not what the grammar admits: a pattern
resolves a link from the string alone, so it needs the self-identifying
spellings; `cf` opens a session before it reads anything, so it resolves a name
and a slug as well.

A positional reference is relative to the selected cell. `.` names the current
position, `../title` climbs once, and `.././..` climbs once then names the key
`..`. Only the head climbs: `a/../b` names three keys. A trailing slash names
the empty key, including `./` at the current position. `.#argument/title`
selects the arguments document from its root; `.@session/title` changes scope
while keeping the position. A bare `title` is the same as `./title`.

Qualifiers repeat as `@name=value`, with each name appearing once. Scope has the
abbreviations `@space`, `@user`, `@session`, and `@inherit`; the last requires a
context. `@pin=<43 base64url characters>` is reserved for module identity and
ignored by runtime cell resolution; shuttle refuses pinned operands. The
`/@did:…/` space alias stays readable; the `/@name/` alias is refused with a
message directing callers to `//name/`. A space embedded in it names the target
space: it supplies the space when `--space` is absent, and when both are given
they must agree — a mismatch is refused rather than resolved, at parse time when
the two are written the same way and once the session opens when only a
derivation can compare them. An address printed by one command therefore
composes into the next with no flag beside it, whatever space the reader has
configured.

A slug may name a collection rather than a piece.
`cf piece set-slug top /of:fid1:…/names` points `top` at the map a board keeps
its members in, keyed by member name, and `/top/2` then names member `2`. Where
the slug points is what decides how the path after it reads. A slug that points
at a piece names that piece, and the path is a cell path inside it, as it is
after a handle: `/tracker/items/0` is `items/0` inside the piece `tracker`
names, whatever `items` holds. A slug that points anywhere else names a
collection: the first segment selects a member, the cell that member holds is
the piece, and the segments after it are a cell path inside that member. So
`cf cell get /top/2 title` reads member `2`'s title,
`cf piece describe --cell /top/2` describes it, and
`cf piece call --cell /top/2 <verb>` calls it. Exactly one segment reaches a
member, so a field of a member never answers to the collection's namespace:
`/top/2/title` is the `title` field of member `2`, never a member named `title`
of whatever `2` holds. This is how an address reads wherever a `--cell` or
positional one names the target, at both `cf piece link` endpoints, and for the
source of `set-slug`.

A collection's name with no member after it is refused, naming the piece that
holds the collection; a member the collection does not hold is refused as
`no member 999 in top`. The map itself is addressed by the `piece/path` handle
`cf piece slugs` prints for the name, never by the name, which addresses
members: `cf cell get /of:fid1:…/names` reads the map and prints the member
names it holds. `cf piece inspect` takes a piece id rather than a cell inside
one, so it has no spelling for the map at all; given the name instead, as
`cf piece inspect --cell /top`, it meets the collection's refusal the way every
other command does. A write takes a path inside the member the address reaches,
and the value on stdin: `echo '"Oven schedule"' | cf cell set /top/2 title`. A
`cf cell set` whose address stops at `/top/2` is refused, because the address
alone reaches the member's whole cell and replacing that is what a path spells
out. The one spelling that does replace a whole cell is an explicit empty
positional, `cf cell set <address> ""`, which has always named the root.

Beside the reference, the CLI's bare form — `pieceId[@scope]`,
`pieceId[@scope]/path` at link endpoints, and slugs — is a convenience alias for
interactive use. New reference-syntax capabilities land in the reference first;
the alias does not grow a capability the reference lacks.

`cf piece render --cell /tracker` renders the UI of the piece the slug names.
`cf piece render --cell /top/2` renders the selected collection member's UI,
using the scope stored in its link. Rendering takes a whole piece: a reference
such as `/tracker/title` that continues inside the piece is refused. `--watch`
reports later UI changes from the resolved piece, and `--no-start` renders its
stored state without starting it.

### Calling the piece a path links to

`cf piece call` takes a piece, so a path on its target is read as a pointer: the
link stored at that path is followed, and the call goes to the piece the link
names.

```
cf piece call //profile-space/of:fid1:…/inbox/piece receive '{"id":"offer-1"}'
cf piece call --cell //profile-space/of:fid1:…/inbox/piece receive '{…}'
```

The link is resolved by the runtime, as a read through the same path resolves
it, so the caller never reads a `$link` or rebuilds an address. The linked piece
may sit in another space on the same host: the call opens a connection to that
space under the same `--identity`, and that space's ACL and the CFC policy
decide whether it is allowed, as for a call addressed there directly. `--space`
and a space embedded in the reference name the space the _path_ sits in, and
must agree with each other as everywhere else; the linked piece's space comes
from the stored link and is never written.

A path that leads to no piece is refused with exit code 1, before anything is
dispatched:

- `The path "…" on piece … names no piece: …` — no link is stored there (a plain
  value, or nothing), or the linked document is not a piece. `names no piece` is
  the stable phrase to match on to tell "no pointer here" from every other
  failure.
- `The path "…" on piece … links to a cell inside a piece (…), not to a piece.`
  — a link is stored there, and it names a cell rather than a piece.

Only `cf piece call` follows a path this way. The other commands that take a
piece and nothing inside it — `cf piece verbs`, `describe`, `inspect`, `step`
and the rest — refuse a path on a handle.

### Writing the target

On `cf cell get`, `cf cell set`, and `cf piece call`, the reference goes in the
first positional, which is the spelling to reach for: a reference begins with
`/` and a relative path never does, so the two positions cannot collide.

```
cf cell get /tracker items/0/title
cf cell get //my-space/tracker/items/0 title
cf piece call /tracker addItem '{"title":"Milk"}'
```

`--cell` takes the same word where a flag suits better, and is where the bare
and slug spellings go — there no path competes for the position. `--piece` is a
deprecated name for `--cell`: one option under two names, so the two can never
disagree, and it goes on working. It carries no expiration date — write new
commands against `--cell`, but nothing is scheduled to stop taking `--piece`.
Naming the target twice — the flag beside a positional reference — is refused
rather than resolved.

`--url` is a convenience for pasting a URL out of a browser. It is not a
spelling of its own: the host becomes the `--api-url` and the rest becomes a
reference, and both are read on exactly as if they had been written, so
`--url https://cf.dev/my-space/tracker/items` means
`--api-url https://cf.dev //my-space/tracker/items`.

Those three each sit under the noun they act on: `get` and `set` name a cell, so
they are `cf cell` subcommands, while `call` invokes a verb on a piece and is a
`cf piece` one.

A target may select `#argument` on its piece segment, before any qualifiers or
path, which selects the piece's arguments cell the way `--input` does — on a
reference, on a bare id, and on a slug alike, since all three designate the same
piece. Only commands that take `--input` accept it. `#result` selects the result
document. Within a path, `#` is data: `/piece/a#argument` selects the result's
literal key `a#argument`, while `/piece#argument/a` selects argument key `a`. A
`--url` carries no fragment into the reference it decomposes to, whatever the
URL names, so a `#argument` written on one is dropped rather than refused. A URL
that names the piece admits no `--cell` or positional address beside it, and
`--input` is what reaches the arguments cell there; a URL that names only the
space leaves the target to arrive as it always does — a positional address, or
`--cell` — carrying the suffix like any other.

`cf piece apply` replaces a piece's whole input rather than one path within it.
It validates the document against the pattern's `argumentSchema` and re-executes
the pattern with it, so a field the schema requires and the document omits is
refused before anything is written. `cf cell set` names one path instead. On a
result-cell write it validates that selected path, which makes `set` the right
operation for changing one result value.

An input-cell write is currently sharper:
`cf cell set --piece <id> --input
<path>` resolves that path through the piece's
input contract and revalidates the complete input document. It can therefore be
refused over an unrelated allocated field whose value is readable and violates
the schema. A field whose stored or supplied value is a link this replica cannot
read — a per-user instance another principal owns, a document not replicated
here — is not judged by that check: its value is owned elsewhere and is checked
when a reactive read materializes it. A write that itself resolves through a
link is also checked against its destination's contract, which still refuses a
required field it cannot reach. Addressing the raw argument cell by id avoids
that whole-document check, but it is an unsafe recovery tool: it can erase
link-bearing data that a later `cf cell set` will refuse to restore because the
serialized link has no durable source contract.

## Linking piece inputs

`cf piece link <source>/<path> <target>/<path>` stores a live connection in the
target piece's argument. Rebinding a terminal path replaces that connection; it
does not write through the previous producer. Binding a Stream stores its handle
without sending an event.

After the binding commits, linking starts the target piece and materializes its
result. `--no-start` stores the binding without starting the target. A rejected
binding leaves a stopped target stopped.

The Piece API checks the binding before committing it. A producer with durable
schema metadata must supply values the consumer can read. A writable consumer
must also restrict its writes to values the producer accepts. Capability and
scope constraints apply, and a rejected binding leaves the previous argument
unchanged. `--allow-non-existing` only overrides the CLI's path-existence check;
it does not waive contract validation.

Ordinary cells and externally injected handles, including SQLite sources, can
lack durable producer schema metadata. These remain supported as dynamic
bindings, with destination scope checks but without a static producer payload or
capability proof. A known Piece document whose producer contract cannot be
recovered is refused. A piece without an argument schema imposes no consumer
schema constraints, and plain-cell targets retain their ordinary binding
behavior. Successful linking does not establish compatibility with a future
producer schema; producer enforcement still applies when values are accessed or
written.

## Updating piece source

Run `cf piece setsrc --check` before every source update to a piece whose state
matters. It compiles the complete candidate package, compares it with the exact
piece named on the command line, and exits nonzero on refusal. The check issues
no storage writes: candidate compilation and current-source recovery reuse
verified caches without persisting artifacts or repairs. It creates no module
update delegation. The target, entry, root, export, test, data-file, and
repository flags on the check must match the apply.

Reads still use the normal storage synchronization path. On a deployment with
server execution, those reads can demand server-side materialization; other
clients and background work can also change the space while a check runs.
Preflight does not provide a frozen storage snapshot.

Apply persists compilation artifacts before setup. It commits new module update
authority atomically with the source pointer and revision; a refused setup
publishes no proposed authority. Successful source updates require an owned,
durable setup transaction. Against a deployment that runs the serving loop, that
transaction is the serving runtime's: the command sends the resolved program and
the piece's id as a pattern-lifecycle verb, and the update commits there,
directly to the store (see
[Where a piece is created](#where-a-piece-is-created)). The check stays in this
process on every deployment.

A source update detaches the piece from the origin it follows. With
`--origin <origin>`, a `system:` ref or a fabric URL, the update records that
origin with its revision instead: the piece runs the source the command names,
and takes what the origin serves the next time it is opened. An origin the piece
cannot follow, the piece itself or one of no form a follow takes, is refused
before anything is written, and `--check` refuses it the same way. An embedder
that deploys its own copy of a first-party pattern uses this to keep the piece
on the pattern's later releases.

A caller that wrote its change against the source it read pins the update to
that source, so a piece another writer changed in between is left as it is.
`--expect <identity>#<symbol>` names the pattern the piece must still run, as
`cf piece inspect --pattern-identity --json` and `cf piece getsrc --json` report
it (`patternIdentity` and `symbol`). When the update reads the piece, the pin is
compared with the pattern it runs: a write between the caller's read and that
point that left the pattern as it was, such as a detach, passes it. From that
read until the update commits, any write to the piece's source refuses the
update, even one that left the piece on the pinned pattern, since the
transaction that commits compares all of the source state it read. Both hold in
this process and on every serving deployment. A refused update leaves the
piece's source as it was, prints one line on stderr, and ends the command with
exit status 3, as a refused `follow` does, so a script can tell it from a
failure. One exception: a serving deployment that runs a runtime from before
`setsrc --expect` existed still refuses an update whose source another write
changed inside its window, but answers `setup-failed`, which the command reports
as a failure, ending with exit status 1 rather than 3. The program a refused
update carried may still be stored in the space: a serving deployment stores it
before it checks the pin, and an update refused inside its window has compiled
and stored it. That changes nothing the piece runs. `--check` takes the pin too,
and refuses a piece off it with exit status 3.

`--expect-revision <revision>` pins the update to the revision the piece's
source log ends at, as `cf piece getsrc --json` and
`cf piece inspect --pattern-identity --json` report it (`revisionId`), or to an
empty log with `none` (a piece whose `getsrc --json` prints no `revisionId`).
Every write to a piece's source appends a revision with an id of its own, so
this pin catches what the pattern pin cannot: a piece another writer moved off
the pattern and back since the caller read it, or wrote again on the same
pattern before the update read it. It is compared when the update reads the
piece, and the commit then refuses any write to the source after that read, as
for `--expect`; a refusal is the same line on stderr with exit status 3, naming
where the log ends when the read finds it moved. It says nothing about who wrote
a revision, and nothing about a write that changes a piece's pattern without
appending a revision, which is why a caller that pins the revision also pins the
pattern. It may be given with `--expect` or alone, and `--check` takes it too.

`--revision-id <id>` records the update as the revision with that id in place of
a fresh random one: 1 to 128 letters, digits, `.`, `_`, `:` or `-`, starting
with a letter or a digit, and not `none`. Any other id is a usage error, and
nothing is sent. A piece whose source log already holds the id is refused with
exit status 3 and `revision-exists`, leaving the piece's source as it was. The
update checks the id when it reads the piece, before either pin, and again when
another write inside its window refuses it, so a held id is what a refused
update reports whatever its pins say. A caller that chose the id before writing
knows, after losing the answer, whether the write landed: the id is in the log
(`cf piece restore --json`) if and only if it did, unless another writer chose
the same id, and it is the log's end (`getsrc --json`'s `revisionId`) if nothing
wrote after it. Retrying the same write, with the pins it first carried or
without them, is refused as `revision-exists`. The id is the caller's word, not
a proof of who wrote: another writer may choose any id the log does not hold
yet, so a caller that finds its id held and needs to know the revision is its
own compares the revision's pattern in the log with the one it sent. `--check`
refuses an id the log holds, also before either pin.

On a serving deployment both flags travel with the `setsrc` verb, and the
serving runtime checks them as this process does. A deployment whose memory
server does not advertise `patternLifecycleRevisions` would drop both, so the
command sends nothing to it, refuses as `revision-unsupported`, and ends with
exit status 5, which no other `cf` refusal uses: every retry against that
deployment is refused the same way. The flag is checked on the connection the
update goes out on, so a deployment that answered one connection with it and the
sending one without it is refused too, and so is a server that advertises it but
serves no lifecycle verb (`patternLifecycle` false). `--check` runs the
validation the update runs before it sends, in the same order: the target (a
piece in another space is refused), then on a serving deployment the revision
flag, the scope flag for a piece addressed at a scope, and whether the server
serves lifecycle verbs at all. It refuses with the update's code and exit
status, before reading the piece.

`--json` prints the receipt on stdout as JSON in place of the success line:
`piece` (the piece's id), `patternIdentity`, `symbol`, `revisionId`, `seq`,
`origin` when the update records one, and `refresh`, which is
`{ "status": "completed" }`, or `{ "status": "failed", "warning": … }` when the
piece did not start after the commit. A receipt on stdout means the source was
committed, whatever the exit status: a failed refresh exits 1 over a durable
commit, so a caller that retries on a non-zero exit reads the receipt first. An
update that prints no receipt prints, under `--json`, one object on stdout in
its place, `{ "code": …, "message": … }`, beside the line on stderr. `code` is
stable, and a script branches on it and the exit status rather than on the
message:

| `code`                 | Exit status         | What happened                                                                                                                                                                                                     |
| ---------------------- | ------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `source-moved`         | 3                   | A pin (`--expect`, `--expect-revision`) did not hold, or another write changed the source inside the update's window. The piece's source is unchanged; the candidate program may already be stored in the space.  |
| `revision-exists`      | 3                   | The source log already holds the `--revision-id`. This command did not append it; the piece's source is as the log says, and the candidate program may already be stored in the space.                            |
| `revision-unsupported` | 5                   | The serving deployment, or the connection the update would go out on, takes neither revision flag. Nothing was sent.                                                                                              |
| `incompatible`         | 1                   | The candidate does not fit the piece's retained state (its schemas or its stored argument), as `--check` would report. The piece's source is unchanged; the candidate program may already be stored in the space. |
| `invalid-arguments`    | a usage error's own | The command's arguments were refused before anything was sent: on the command line, or, for a slug's path, once the slug was read.                                                                                |
| `outcome-unknown`      | 1                   | Any other failure. The command does not say whether the source changed: read the log (`cf piece restore --json`) for the `--revision-id`.                                                                         |

`cf piece getsrc --json` prints the source state the saved files were read at
under the same names, without `revisionId` for a piece that keeps no source log
and without `origin` for a detached one. The state is read once and the files
are those of the pattern it names, so the identity it prints is the pin for a
later `setsrc --expect` over those files. Reading that state reads the source
log, so a log that does not validate fails `getsrc --json`; plain `getsrc` reads
the files by the pattern pointer alone and still saves them.

Preflight uses setup's stored-argument validation: optional fields holding
`undefined` count as absent, and unreadable linked values defer to reactive
reads. A compatible verdict therefore does not prove that every linked value has
loaded. It also runs the CFC schema-envelope merge the setup transaction
performs at commit, in dry run, over both documents that take it: the envelope
stored on the piece's argument document against the candidate's argument schema,
and the envelope stored on the piece's own document against its result schema,
the latter only where setup would rewrite the result projection, since a
candidate that leaves the projection as it is takes no result merge at commit. A
stored claim the candidate cannot reconcile with — an owner-protected field
whose `writeAuthorizedBy` claim names a different binding, say — is reported by
the check in the merge's own words rather than discovered as a commit rejection
at apply. A committed direct handle retained under an unchanged input contract
keeps its producer's policy; the check does not require the consumer to
redeclare that policy. New links and changed handle contracts require the full
producer-contract proof. A successful render after apply is required.

```bash
cf piece setsrc --cell fid1:piece --root patterns \
  --check patterns/example/main.tsx
cf piece setsrc --cell fid1:piece --root patterns \
  patterns/example/main.tsx
cf piece render --cell fid1:piece >/dev/null
```

The source commit and refresh of the running piece are separate operations. The
refresh starts the piece in the command's own process, which commits the started
graph's setup writes on a transaction of its own, and reads its result. Storage
refusing that commit retires the graph, leaving the piece not running in the
command's process, so it fails the refresh, and the failure names the refused
commit and storage's reason. If the commit lands but refresh fails, `setsrc`
prints the commit receipt on stdout, prints the failure and recovery checks on
stderr, and exits nonzero. That status means “source changed, running deploy
unverified,” not rollback: use `piece render`, `piece inspect`, and
`piece getsrc` to determine the live state. A receipt alone is never proof that
the updated piece starts.

In either case the receipt names the committed pattern ref, the source revision,
and the seq at which the space's commit log accepted the update. That seq is
what `cf inspect value-at --seq` and `diff --from` take, so the piece can be
read at exactly the commit that applied the update, or diffed against what has
landed since.

## Rendering a piece

`cf piece render --cell <reference>` starts the piece in the command's own
process, renders its UI against an in-process document, and prints the HTML.
`--no-start` renders the piece's stored state instead of starting it, and
`--json` prints the HTML inside a JSON record. Under server execution the
command starts nothing either way, and renders the view it pulled from the
server. The references it accepts are described under
[Cell references](#cell-references).

Without `--watch` the command prints once and exits. It prints when three things
hold at once: the piece has nothing left to compute, nothing it asked storage
for is still loading, and no commit the render issued is still pending. The HTML
is therefore the tree the piece settles to, including any list the piece builds
only after its stored state has loaded.

What ends a commit's pending state depends on where the commit went. One sent
directly to the store is pending until the store confirms or refuses it. With
[`serverExecution`](../../docs/development/EXPERIMENTAL_OPTIONS.md#serverexecution)
on, what a computation writes is sealed into the client's speculation overlay
instead, and that commit is pending only until the seal accepts it; the command
does not wait for what becomes of it afterwards.

With `serverExecution` off, starting a piece writes its derived state from this
process, so the first render of a piece no client has run can issue hundreds of
commits. The command waits for them because a commit still in flight when the
process exits may never be applied, and the next load of the piece then computes
and commits the same values again.

The command does not wait for builtin I/O still in flight, such as a fetch or a
language-model call. A piece that renders a pending state for one is printed in
that state.

With `--watch` the command stays connected and prints the HTML again each time
the UI changes. Each print is the tree at a point where the piece has nothing
left to compute and is waiting for nothing from storage. A commit may still be
pending at that point, so a change that a commit's result causes is a later
print.

## Compacting a space store

`cf space compact <store.sqlite> --documents <prefix> [--out <path>]` compacts a
space store's revision history and writes the result as a fresh file. It is
[the compaction plan](../../docs/plans/compact-space.md)'s tool, and with
`cf space reap` one of the two `cf space` commands that rewrite a store's rows
rather than copying or restoring a file. The write path runs offline against a
copy of a backup, never against a file a server has open: the operator stops the
owning instance, takes the backup, compacts a copy of it, verifies the result
against the backup, and installs it, in the order that plan's §4 gives.
`--dry-run` prints the report below and writes nothing; `--verify` checks a
result against its backup; both open their files read-only and may be run on a
snapshot taken while the space is still served.

It takes the store's file path rather than a space name, for the reason the
[staging copy procedure](../../docs/development/staging-space-copy.md) gives:
the directory's neighbors are the authority on where a space's file is.
`--documents` names the instances by id prefix (`of:`, `computed:`, `receipt:`
or `cid:`), and may repeat; the ACL document is never selected. `--scope`
restricts the selection to `space`, `user` or `session` instances; repeated or
nested prefixes count as one selection. The cut is the head of every selected
instance unless `--before-seq`, `--before <YYYY-MM-DD HH:MM:SS>` (UTC, in the
store's own format and no other) or `--keep-last <n>` bounds it, and a row
survives if any bound keeps it. `--keep-payloads <duration>` (default `24h`) is
the window, measured from the newest client commit, within which commits keep
their payload; outside it a commit's payload is replaced by a marker carrying a
hash of what it held, unless its seq is 1, an `op_*` row references it, or it is
a compaction commit, whether or not a surviving revision still points at the
commit. A hollowed commit is still a row in the log, told apart from an elided
write by its marker; what is gone is its contents, which the backup keeps. A
commit whose payload survives stays inspectable in full.

A run plans first, read-only, and prints the plan; refuses a store the plan says
it must not write — one whose schema is behind the engine's, so that opening it
would migrate it (a table, index or column the engine declares and the store
lacks, a column declared differently, a legacy table the engine drops), one with
an active branch other than the default one and the leftover history forks a run
deletes, one with no commit 1, one with foreign-key violations, one holding more
than one ACL document or an ACL document whose value is not an ACL, one with a
non-empty `-wal` or `-journal` beside it, one another connection holds, or a
store or result path under a directory a local server serves; then opens the
store through the engine with an exclusive lock and, in order: deletes every
leftover history fork — an active branch named `history:…`, left by a page that
went away with an earlier step of the space open — and inserts the compaction
commit at the next seq, a `system` commit under the `compaction:<run id>`
session with the plan as its payload; compacts each selected instance in its own
transaction — the oldest row the cut keeps becomes the base, rewritten as a
`set` holding the engine's reconstruction at exactly that row if it was a patch,
and attributed to the compaction commit whatever its op, with the rows and
snapshots behind it deleted; hollows the payloads outside the window in
seq-ranged batches; writes the audit revision on the space's ACL document, a
whole-document `set` of the document as it stands with a `compaction` member
beside `value`, when the store has a live one (a space with no ACL document gets
none, and a tombstoned one is left as it is, since a `set` would recreate it);
checks the foreign keys and the file's integrity; and writes the result with
`VACUUM
INTO` to `--out`, `<store>.compacted.sqlite` beside the source by
default, never overwriting. A run interrupted anywhere leaves a store every
reader can use, and running it again resumes it under a second compaction
commit. The run's own summary follows the plan on stdout; progress goes to
stderr; `--json` emits the summary as one document.

`cf space compact <result.sqlite> --verify --against <backup.sqlite>` checks a
result against the store it was compacted from, read-only on both, and exits
nonzero when a check fails: the file's integrity and foreign keys; the
compaction commits' presence and shape, the branch head at the newest, and no
commit after it; every head but the ACL document's at its original address and
joined to a row, with op changes only from `patch` to `set`; every row not
attributed to a compaction commit byte-identical to the backup's, every
attributed row but the ACL audit revision a boundary at a backup row's address,
each materialized boundary holding what the backup reconstructs at exactly that
row, every deleted row below a boundary and above no surviving row, and
snapshots deleted only at or below a boundary; every document reconstructed on
both files through the inspector's replay — a second implementation of the
engine's rule — and compared, with the ACL document's `value` unchanged and a
valid ACL and `compaction` the only member that differs, or its tombstone
untouched; every table outside the history — `op_*`, `scheduler_basis`, the
`currency_*` tables, `execution_outbox`, `blob_store`, the tables patterns
created — identical in schema and contents; the content fingerprint; exactly the
payloads the runs' windows reach hollowed, every marker's hash and length
matching the backup's bytes, every commit row and every other commit column
surviving; the single run's counts against its plan; and commit 1's payload
byte-identical. `--verify-sample <n>` reconstructs every n-th document and
checks every n-th marker, and skips the fingerprint: a quick pass during
rehearsal, and a weaker claim.

The dry-run report counts the instances matched and truncated, the boundaries
that become a `set`, the revision and snapshot rows and bytes that would go, the
commit payloads the run would hollow split by whether the commit still owns a
head, the ten instances contributing the most rows, the seq the compaction
commit would take, and the preconditions a run checks, foreign-key integrity
among them. The payload accounting reads every commit's payload and is the slow
part of the plan. `--json` emits the same report as JSON.

## Reaping a deleted space's store

`cf space reap <store.sqlite> [--out <path>]` reclaims a deleted space's storage
([reaping a deleted space](../../docs/specs/random-space-identities.md#reaping-a-deleted-space)).
It takes only a store whose access-control document holds a deletion tombstone,
and refuses any other, a store with a commit after the deletion, a store with a
log beside it that is not empty, a store another connection holds, one the
server would migrate on opening it, and a result path that exists or sits in a
served directory. Whether a connection holds the store is asked of SQLite, by
taking the file's exclusive lock: any connection to a WAL-mode store prevents
that, as does one to a rollback-mode store inside a transaction, but an idle
connection to a rollback-mode store holds no lock to see, so that the store is a
copy nothing has open is still the procedure's to ensure. It reads the store, a
copy of the space's backup, without writing it, and writes the result fresh,
`<store>.reaped.sqlite` beside it by default. The result keeps the deletion
commit's row, the invocation and authorization rows it references, the deletion
tombstone's revision and head rows, and the default branch's row; every other
row of every table goes. So the space goes on refusing every principal as
deleted, under the same `aclRevision`, and its server sequence stays the
deletion commit's.

Before it reports, the command checks the result against the store it was reaped
from, read-only on both: integrity and foreign keys; the store's access-control
document a deletion tombstone at the server sequence; and, for every table, the
kept rows byte-identical and no other row, and no table the store lacks. A
result that fails a check is removed and the command exits nonzero. `--dry-run`
reports what would be kept and removed, and writes nothing. The space's cell
databases are files beside the live store, not in it, so the report names them,
`cell-<hash>-*.sqlite`, and `--dry-run --live <live.sqlite>` lists the files
under that prefix beside the space's live store, which the install moves. The
prefix is a 32-bit hash of the DID, so when another store sits there whose
prefix is the same, the files under it cannot be told apart by name: the list is
empty, and the report names that store. The install that puts the result in
place of the live store moves the listed files out of the live directory, beside
the copy of the live store it keeps. `cf inspect summary` reads a reaped store
as the deleted space it is.

## Creating a space

`cf space create [--label <label>]` creates a space and prints its DID. The DID
comes from a freshly generated key, not from the label or anything else a caller
could recompute, and the space is born granting the identity the command
connects as, and nobody else, OWNER. The command records the new space in that
identity's Home space list, under `--label` when one is given, and in its Home
site table as served by the `--api-url` deployment. Creating twice creates two
spaces, whatever their labels.

Opening a space never creates one, with the exception of the identity's Home
space, which comes into being the first time its user opens it. `--space` takes
a DID or a legacy space name, and a legacy name resolves, without the network,
to the DID it has always reached. A name or DID that reaches no space opens
nothing: `cf piece new` there reports that no space answers to it, and names
`cf space create` as the way to make one.

A Home's source is changed in place, with
`cf piece setsrc --cell <home-root> ./my-home.tsx`, where the root is the link
`cf wish '#default' --select @` answers with in the Home space; no command
installs or replaces a Home root.
[Custom Home pattern](../../docs/common/conventions/HOME_SPACE.md#custom-home-pattern)
walks through it.

## Deleting a space

`cf space delete --space <space> --confirm <space-DID>` deletes a space as its
sole member, for everyone and for good
([deleting a space](../../docs/specs/random-space-identities.md#deleting-a-space)).
It refuses while the access list names any principal besides the identity the
command connects as, `"*"` included, and names those principals, so that each
one's removal is a `cf acl remove` of its own. It runs only when `--confirm` is
the space's own DID, which a mistyped `--space` never resolves to. A space that
owns itself, whose access list's one entry is its own DID, is deleted through a
delegation chain the command holds (`--delegations`); that entry is not one of
the other principals it refuses for. It refuses the identity's Home space, which
`cf id retire` deletes. The memory server decides the deletion again, refusing a
list that changed since, and revokes every session on the space.

## Retiring an identity

`cf id retire --confirm <identity-DID>` deletes, for good, the identity's data
on the server that nobody else can read, then its Home space
([retiring an identity](../../docs/specs/random-space-identities.md#retiring-an-identity)).
A space is deleted only when its access list names nobody but its owner: the
identity, or, for a space that owns itself, the space, reached through a
delegation its key issued to the identity. A space anyone else can read, whether
through an entry or `"*"` (a shared space, a profile), is kept, so nobody else
loses anything when the identity leaves. The command starts from the DIDs in
Home's space list and the spaces of Home's profiles, and in each space it will
delete it reads every document, following each one whose `did` field names a
space, as an `inSpace` allocation record does. It reads every space first, and
deletes nothing when an unshared space cannot be deleted: one that owns itself
and declares no kind, or one it holds a delegation over that the server refuses.
It prints a line per space: `deleted <DID>`, `already-deleted <DID>`,
`absent
<DID>` for a DID the server holds no space for, or `kept <DID>: <why>`,
such as `kept <DID>: others can read it: anyone`. The Home space's line comes
last, and a closing line restates what was kept. A failed deletion stops the
command at the space it names, and running it again carries on; once the Home is
deleted, it prints `already-deleted <identity-DID>` and does nothing more. It
runs only when `--confirm` is the DID of the identity in the keyfile.

## Where a piece is created

`cf piece new <main> --input-file <path>` reads a JSON object and uses it as the
piece's initial argument. Setup commits these values before starting or
registering the piece, so a viewer opens the populated document. A missing file,
invalid JSON, or a non-object value refuses before creation. Omitting the flag
uses the pattern's defaults. The file is read once; later edits to it are not
synchronized.

`--request-key <key>` retains a creation receipt on both client-executed and
server-executed deployments. Retrying the same key returns the same piece and
resumes incomplete registration without replacing its current content. Keep the
same input and source when retrying; use a new key for a new document. The
receipt identifies the original creation: supplying different input with an
existing key does not update the note or create another one.

Against a deployment that runs the serving loop — one whose published posture
selects `EXPERIMENTAL_SERVER_EXECUTION`, which the connection adopts —
`cf piece new` does not compile or commit in this process. It resolves the
program from disk, pins its fabric imports, and sends it as a
`pattern.lifecycle` request on the space's memory session, as the identity the
command connects as. That session reaches the toolshed process serving the
space. Against a memory server that does not take the request, the command fails
with `lifecycle-unsupported` before anything is sent. A request takes at most 8
MiB in UTF-8, and at most 4 MiB on a connection through the memory router; a
larger one is refused before it is sent. The space's serving runtime compiles
the program, creates the piece, and answers with the receipt the command prints.
Where the deployment enforces ACLs, the identity must hold WRITE or OWNER on the
space; a deployment with enforcement off admits any authenticated caller, as its
memory server does. Setup, slug, and creation receipt commit together, so a
taken name refuses before anything is created. Registration then invokes the
default pattern's `addPiece` handler and waits for its durable consequence and
registry readback. A failure names the created piece and a retry key; repeat
`cf piece new` with `--request-key <key>` to resume that creation. The space
root is the serving loop's to ensure rather than this command's. What stays in
this process after the receipt is what opening a piece does anyway: the start,
which `--no-start` skips; `--no-start` also asks the serving loop not to derive
the piece until something demands it. The receipt returns once the piece is
durable and registered, including with `--no-start`; the serving loop derives it
on demand, so a reader that needs the derived value pulls it. Against any other
deployment, and under `cf test`, the command performs every step itself.
`cf piece setsrc` requests the same way against a serving deployment: it
resolves and pins the program, sends it with the piece's id, and prints the
receipt of the setup transaction the serving runtime committed — directly to the
store, since a source update publishes module update authority that requires a
transaction committing to storage itself. What stays in this process is the
refresh a client-side update runs after its commit: the command starts the piece
it holds and reports that outcome beside the receipt, exiting non-zero when the
refresh fails over a durable commit. A piece addressed at a scope (`<id>@user`,
`<id>@session`) is sent with its scope, and the serving runtime changes your
instance of it. `cf piece setsrc --check` performs every step in this process on
every deployment. `cf piece follow` sends the piece's id and the origin, with
its pins and override, as the `follow` verb; the serving runtime resolves the
origin, reviews what it serves, and commits the transition that records it. The
command then asks the server for the piece's result, and reports a failure of
that over the durable follow and sends a scoped piece's scope, as `setsrc` does.
A deployment whose memory server does not advertise that its lifecycle verbs
take an origin (`patternLifecycleOrigins`) is told, before anything is sent,
that it does not serve `follow` yet, and `setsrc --origin` is refused there the
same way, as `origin-unsupported`; one that does not advertise that they take a
scope (`patternLifecycleScopes`) is sent no scoped `setsrc` or `follow`, which
is refused as `scope-unsupported`. Under server execution neither command
changes a piece's source in this process. The contract, including the refusals
and their codes, is
[`server-pattern-lifecycle.md`](../../docs/features/server-pattern-lifecycle.md).

A command that compiles in this process, as `cf piece new` does against a
deployment that does not run the serving loop, compiles through a directory of
compiled modules at `common-fabric/compiled-modules` under `$XDG_CACHE_HOME` or
`~/.cache`. The directory takes the form a host's toolsheds share among
themselves (`openSharedCompileCache()`), though it is not theirs. A module that
any earlier `cf` process compiled from the same source with the same compiler is
read from there rather than type-checked, transformed and emitted again, and two
processes that compile the same modules at once compile them once.
`lib/compile-byte-cache.ts` opens the directory once per process, when the first
compile asks it for anything, so a command that compiles nothing does not touch
it. From the first failure of the directory, whether opening it, reading it or
locking in it, the command keeps what it compiles in memory for the rest of the
process, and the connection whose compile met the failure says why, through its
caller's report where it has one and on stderr otherwise.

## Piece discovery

`cf piece describe --cell <piece>` documents a piece's readable fields and
callable operations. `cf piece verbs --cell <piece>` lists operations to call;
it does not describe the piece's readable data. To read field values, use
`cf cell get --cell <piece> <field>`, with a projection for a large collection.
Both discovery commands read the piece's pinned pattern. That pattern reference
identifies its contract independently of the server's runtime commit.

`cf piece ls` lists the pieces in the selected space's piece registry. It reads
the default pattern and starts each registered piece to obtain its name and
pattern metadata. It does not enumerate every stored piece root.

`cf piece inspect --pattern-identity` prints one piece's source pin — pattern
identity, export symbol, current source revision when the piece keeps a log, the
origin it follows when it follows one, and whether the identity's source is
retained in the space — without running the piece and without pulling its input,
result, or link graph.

`cf piece survey` reads a holder's own collection — the enumeration `piece ls`
cannot provide — one cheap identity read per member, the holder last, and emits
a plan for the bulk operations in `docs/plans/piece-bulk-operations.md`. On a
collection survey the registry is its cross-check: a registered piece on an
in-scope identity that the collection lacks makes the survey exit nonzero,
naming the piece. A `--list` survey reads exactly the pieces named and makes no
containment claim; each entry takes either reference form, and a canonical
entry's embedded space composes the way it does on `--cell` — supplying the
space when `--space` is absent, agreeing with it otherwise. Read-only.

The holder is a piece and `--path` names the collection inside it, so neither
the holder's address nor a `--list` entry carries a path of its own, and one
that does is refused rather than dropped. A collection's member is therefore
addressed as a holder by its own handle rather than as `/top/2`.

To watch the surface work rather than read about it,
`integration/bulk-ops-demo.sh` narrates the whole of it — survey, repair,
retarget, and the reversal — end to end against a running server.

`cf piece repair` runs a caller-supplied fixer — a TypeScript module whose
default export is a pure transform from a piece's stored input document to the
document it should hold — over the same selection surface the survey takes. Dry
by default, reporting the exact per-piece diff and writing nothing; under
`--apply` it writes each row in its own transaction, and a plan from a dry run
drives the apply row for row under its document-hash preconditions (`--plan`).
The design is `docs/plans/piece-bulk-operations.md`, stage 2.

`cf piece retarget` applies a survey plan's retarget rows: the plan is the whole
input — it names the pieces, the reference each must still be on, and the source
each moves to — so the command carries no selection of its own. Serial in plan
order, each row's precondition proved in the session that writes it, stopping at
the first failure with every unattempted piece named. Dry by default. Sessions
are grouped (`--group-size`), so a group boundary is a resume point: a piece
already on its row's target reads as landed and is not rewritten, which makes
re-invoking the same command the resume. Applying implies no verdict — the
verification is `cf piece survey --diff`, a separate invocation by design.

Each write detaches its piece from the origin it follows: what it runs
afterwards is the source the plan names. That is recorded rather than gated —
the survey reads the origin into the row's `expect.origin` and every report row
for that piece carries it, on the dry run as much as under `--apply`, so what an
apply would detach is in hand while it is still a decision. A row the run wrote
carries a second value, the origin its write actually detached, which is the one
to re-attach from: only the pattern reference is a precondition, so a piece
whose origin alone moved since the survey is still written and detached off what
it holds at the write. The report names both when they differ, and says so.
Re-attaching afterwards is by hand.

`--apply` refuses to start over a row whose prior source is not retained
(`expect.retained: false`), because such a piece cannot be returned once it has
moved — accepting that after the move is asking past the point of no return.
Each one must be named on `--accept-unretained <piece>`: repeatable, per piece,
with no blanket form, and an acceptance covering no unretained row of the plan
is itself refused. The other way past is to supply the legacy source, so a
reversal has something to restore. A dry run is not gated — it moves nothing,
and reporting where such a piece stands is how an operator finds out there is
something to decide. `cf piece rollback` holds acceptances to the same rule at
the other moment, in the same spelling.

`cf piece rollback` reverses a retarget from that same plan, needing no second
artifact: each row's precondition becomes the reference the retarget produced,
and its operation restores the retained revision carrying the reference the row
recorded. It runs on the retarget's engine, so preconditions, stops, naming, and
resume are the same. A piece whose prior source is not retained has no restore
to run: such a row refuses the derivation by name, and the only way past is
`--accept-unretained <piece>`, which leaves that one piece out and says so —
repeatable, per piece, with no blanket form. The other way past is to supply the
legacy source and retarget onto it.

`cf piece restore` returns one piece to a revision of its own append-only source
log, in front of the runtime's restore of a retained revision. Without
`--revision` the run lists what the piece could be returned to — the id, when it
was accepted, the reference it carries, whether its source is still retained,
and whether the piece runs it now; with one but without `--apply` it is the
preflight for that revision alone. A piece already standing where the restore
would leave it — running the named revision's reference and following no origin
— is reported as such and not rewritten. A piece that runs that reference while
still following an origin is not there: restoring severs the origin, so the run
writes and names the origin it would cut.

`cf piece slugs` lists the space's slug index: every name assigned through
`--slug` or `set-slug`, each resolved to where it points — the piece it names,
or for a slug into a cell inside a piece, that piece and the path, printed
`fid1:…/names` in the table and as a `path` array in the JSON. The index records
assignments made since it existed, so a slug written by an older client still
resolves but is not listed — a slug document's id is derived from its name, and
nothing can enumerate names it was never told.

Completion for a `piece/path` slot — both `cf piece link` endpoints and the
source of `set-slug` — offers the space's slugs and piece ids before the
separator and that piece's cell keys after it. After a slug naming a collection
it offers nothing: reading the member names means reading the map, and that is a
second load for a keystroke to start.

`cf piece set-slug <slug> <source>` takes any address as its source. A handle
with a path, `/of:fid1:…/names`, names a cell inside that piece, which is how a
collection gets its name. A slug with a path after it resolves as a target does,
so `set-slug two /top/2` names member `2`. A bare slug names whatever that slug
points at, piece or not, which is how a collection's name is aliased; a scope
written on a bare slug is refused, because the slug's own redirect names the
scope of the cell it points at. `--resolve-before-linking` resolves the source
cell's link before writing, so the new slug points at what the source's cell
points at rather than at the cell.

A name that already points somewhere is refused, and the refusal names what it
points at, so the address someone opens is never taken by accident and the
caller can see what taking it would cost. `--force` takes it anyway, and clears
the name from the piece it takes it from, so no piece is left claiming a name it
no longer holds. The check is a claim rather than a look: the name is read
inside the transaction the assignment commits in, so two runs claiming one free
name end with one holder rather than with whichever committed last.

`cf piece new --slug` assigns through the same claim and refuses the same way,
naming the piece it just created so an operator can name it another way. Its
`--force` takes the name and is accepted only alongside `--slug`, which is the
only thing it applies to.

`cf piece ls` and `cf piece search` return a `reference` alongside the legacy
`id`. This canonical cell reference preserves the registered target's space,
scope, document, and path, and can be used as a CLI cell address. The human
table includes it in the `REFERENCE` column. Use `reference` to distinguish
targets with the same document ID in different spaces or scopes. Listing retains
the reference even when the target cannot be read.

`cf piece search` also starts from the registry. It searches readable input and
result data, but returns registered pieces only. `cf piece map` likewise shows
connections among registered pieces rather than walking the complete stored
graph.

A piece outside the registry can be found only through a searchable collection
that deliberately publishes it, by following links from a known piece, or by
using an exact piece address, including its scope, that is already known. A
piece with none of those paths is an orphan and cannot be discovered through the
piece commands. See
[Finding Pieces](../../docs/common/concepts/piece-discovery.md) for the complete
boundary.

## Piece data search

`cf piece search <query>` reads every registered piece in the selected space and
returns the pieces whose input or result data contains the query. Matching uses
full Unicode case folding and canonical normalization over nested object keys
and scalar values. Canonically equivalent text matches, and a match cannot stop
partway through one character's multi-letter fold. Readable nested cell values
are included when they belong to the piece being searched. A cell owned by
another piece is searched only with that owner, not with every piece that links
to it. Ownership compares the complete space, scope, and document identity;
equal document IDs in different spaces or scopes remain different owners. Data
owned by a piece absent from the piece registry is not attributed to its
referrers. A cell with no piece ownership metadata remains searchable through
each piece that links to it. Opaque, write-only, comparable, stream, and SQLite
cell handles are not read. Piece IDs, names, and pattern metadata are returned
for context, but they do not count as searchable data.

```bash
cf piece search --space team-space "invoice 1042"
cf piece search --space team-space --json invoice
```

The command accepts the same identity, API URL, space, and combined URL options
as `cf piece ls`. Human-readable output uses the same columns as `piece ls`.
`--json` returns an array for scripts, including an empty array when no piece
matches. If part of a piece cannot be read, the command reports a warning on
standard error and continues searching that piece and the rest of the space.

## Piece CFC labels

`cf cell get-label` returns the effective CFC label view for a result path. Pass
`--input` to select the input cell — a `--cell` value selecting `#argument` on
its piece segment selects it too. The paths in the returned view are relative to
the selected path, and the view includes declared, derived, and link-carried
labels. An unlabeled value returns JSON `null`.

The path is followed through any links it crosses, so the view describes the doc
that actually holds the value rather than the doc the path started in. That is
what a labeled read commonly needs: a `db.query` result splits each row into its
own entity doc and stores the row's labels there, so `q/result/0/txnDate`
crosses a link at `result/0` and its label is two docs away. Selecting the row
instead of the column returns one entry per labeled column.

```bash
cf cell get-label --cell ID messages/0/body
cf cell get-label --cell ID credentials --input
```

`cf cell set-label` reads a declared label update from standard input and
returns the updated effective view. The input is an object with a
`confidentiality` array, an `integrity` array, or both. An optional `observes`
field selects `value`, `shape`, `enumerate`, or `followRef` consumption.

```bash
echo '{"confidentiality":["team"]}' \
  | cf cell set-label --cell ID notes
echo '{"integrity":[],"observes":"value"}' \
  | cf cell set-label --cell ID draft --input
```

The command updates the label through the same checked write path used by
ordinary runtime operations. Without
`--dangerously-allow-lowering-confidentiality` it does not edit raw CFC
metadata. The stored-schema rules reject a confidentiality update that would
make data less restricted and an integrity update that would silently make data
more trusted. An absent path is also rejected rather than creating policy
metadata without a value. An `observes` update is rejected when it would combine
with an existing observation class instead of preserving the requested class.
Omitting `observes` from a later update preserves an existing unambiguous class.

The path is followed through the links it crosses, as `get-label` reads it, so
the update lands on the doc that holds the value rather than the doc the path
started in. The classes it is checked against are the effective ones, which
merge both documents: the resolved doc's stored classes, and any the selected
slot's own schema declares. Asking for `shape` where either declares `value` is
refused rather than replacing it.

`--dangerously-allow-lowering-confidentiality` turns the update into the
opposite operation: it lowers confidentiality at the path, rewriting the stored
CFC metadata. Every confidentiality clause stored at the path that the input's
`confidentiality` list does not name is removed — from the declared label and
the stored schema's declaration, from the labels derived from what was written
there (the `shape` and `value` entries `get-label` shows), and from a link's own
label. The input holds `confidentiality` alone, and each clause it names must
already be stored at the path; adding a clause, or changing integrity or
`observes`, is an update without the flag. Labels at other paths are left as
they are, including an ancestor's label that covers this path.

```bash
echo '{"confidentiality":[]}' \
  | cf cell set-label --cell ID queue --dangerously-allow-lowering-confidentiality
```

A link stored at the path carries a label of its own, and its target's labels
are stored at the target. A lowering at a link that is not a write redirect
lowers the link's own label and leaves its target's alone. A write redirect is
followed, as a write follows it, and the lowering lands where it leads. Pass
`--link-slot` to lower the redirect's own label instead, leaving its target's
alone. It is needed when the clause to remove is on the redirect itself, such as
a stamp a write after a labeled read left on the link: without the flag, the
lowering refuses, naming the clause as the label of a write redirect the path
follows. `get-label` at the path shows the redirect's own label beside its
target's, so the refusal is the signal to tell the two apart.

```bash
echo '{"confidentiality":[]}' \
  | cf cell set-label --cell ID profile --dangerously-allow-lowering-confidentiality --link-slot
```

A `*` segment in the path stands for any segment, as it does in the label
`get-label` shows. Such a path lowers the wildcard label stored there, which
covers every element or field at that depth, and the label stored at each
element or field it matches; the path needs no value of its own, only the one
holding the `*`. A path naming one element or field leaves the wildcard label
alone, so lower a wildcard label through a path with `*` in its place.

```bash
echo '{"confidentiality":[]}' \
  | cf cell set-label --cell ID 'entries/*' --dangerously-allow-lowering-confidentiality
```

The identity may lower confidentiality only in its own space, the space whose
DID is the identity's, and only for clauses whose every alternative stands for
the identity alone: its DID, a `User`, `Context` or `Resource` atom naming it,
or its own space as `Space` or `PersonalSpace`. A `User` subject or a
`PersonalSpace` owner may be the digest commitment a cross-space write stores in
place of the DID. A clause with any other alternative refuses the whole
lowering, and every clause stays in place. So does a clause the path still shows
afterwards that the input does not name, from a position the lowering does not
rewrite: an ancestor's label, a wildcard label covering a segment the path names
concretely, the label of a write redirect the path follows, a branch of the
stored schema, or the piece's own schema, which a change to the pattern lowers.
Each lowering commits with a create-only receipt in that space, readable by the
identity alone, recording the clauses removed, the paths they were removed at,
and digests of the stored metadata before and after. Reads served before the
lowering keep the label they were served under.

`cf cell release-by-intent` is the owner's release of clauses that are not
theirs alone, such as the stamps an earlier setup left on a result's membership
naming other principals whose data the result does not hold. A lowering with
`set-label` refuses those; this command releases them on a request the space's
owner signs. That is the owner release by intent (§8.12.7 route 2d) proposed in
[specs#90](https://github.com/commonfabric/specs/pull/90), which this runtime
implements ahead of its ruling. Without `--clause` it only lists the
confidentiality clauses the label map stores at the path, each with its
canonical clause digest and the labels holding it (component and observation
class), and the space's owner, and changes nothing. A clause's plaintext and
committed spellings are two clauses, each with its own digest. The space's owner
is the owner its access list names; where the space stores no access list, it is
the identity whose DID is the space's, as for a home space; and a stored list
naming no valid concrete owner gives the space no owner, so no release by intent
is possible there:

```bash
cf cell release-by-intent --cell ID
```

Each `--clause` names a clause to release by its digest, or by a prefix of it
that begins no other stored clause's digest; an ambiguous prefix is refused,
naming the digests it begins. A named clause comes off every label stored at the
path, whoever it stands for: the declared label and the stored schema's
declaration, the labels derived from what was written there (the existence entry
and the membership entries included), and a link's own label. Labels at other
paths, an ancestor's included, the value, and integrity labels are not changed.
A clause the stored schema declares is declared again by the next write through
that schema.

```bash
cf cell release-by-intent --cell ID --clause 3gYWzS --clause oYjOtO
```

The path names one stored position. The links it crosses are followed to the
document it lands in, and a link stored at the path is not, so a link slot's own
label is what it releases. A `*` segment names the wildcard position stored
there, such as the per-element templates a list's membership is stamped on, and
none of the elements or fields it covers. A clause stamped across a container is
usually stored at several positions, the container's own path and its `*`
position among them, so the listing names, beside the clauses at the path, the
document's other positions holding any of them; each is a release of its own,
and a release reaches none of them.

```bash
cf cell release-by-intent --cell ID '*' --clause 3gYWzS --clause oYjOtO
```

Before anything is signed, the command shows the document, the path, the signer,
each clause that comes off and each that stays, and the other positions still
holding a clause it releases, and asks for the word `release` to be typed. Only
then does it sign the request with the identity and commit the release together
with its record, a create-only document in the space holding the signed request,
the owner, the document and path, the released clauses' digests, and digests of
the stored labels before and after; the record is readable by the owner. With
`--clause`, the command runs only with standard input and standard error at a
terminal, so what it shows reaches the owner who confirms it, and refuses before
it builds or signs anything otherwise; it refuses as well when the identity is
not the space's owner. No option skips the confirmation: the signature stands
for the owner's own decision, made in person, which is the one thing the store
cannot check.

The store checks the rest at the commit: that the signature verifies, that the
signer is the space's owner, that the request names the space, document and path
the commit changes, that every clause it names is stored there, that the stored
labels are still the ones the request was made against, and that the request has
not been used before. Any failure refuses the release whole. A request is used
once: running the command again builds a new request against the labels as they
are then. Reads served before the release keep the label they were served under.

## Invocation sessions

An invocation id is the caller's own word for one call, and another caller can
choose the same one. What separates them is the session it was chosen within:
the pair decides which outcome a replay reads, and it is what keeps an outcome's
address unguessable. `cf invocation-session` is where a session comes from.

```bash
export CF_INVOCATION_SESSION=$(cf invocation-session new)
```

`new` prints one id on stdout and nothing else, so a command substitution
captures exactly it. Mint one per agent run and carry it in the environment
rather than in `--invocation-session <id>`, which every `cf piece call` also
accepts: an environment variable stays out of the process listing an argument
shows up in. A call naming an invocation id with no session in scope is refused:
an id is replayable only within the session it was chosen in, and a session
minted on the spot would make the replay name a different invocation. A call
naming neither gets both, minted for that one call.

## Agent inspection

`cf agent ls [--state <state>] [--json]` lists the identity's requests from
`wish '#agent_queue'`, including records on other toolsheds. `--state` accepts
`queued`, `claimed`, `running`, `completed`, `failed`, `refused`, or
`cancelled`.

`cf agent show <run> [--json]` shows one record's state, timestamps, usage, and
result address. `<run>` is an exact record id, request hash, or canonical
address from the list; ambiguous matches are refused. Provider-reported
`costUsd` and `estimatedCostUsd` stay separate, and an absent estimate's
`estimateWithheldReason` is shown when recorded. Inspection reads metadata and
renders result links as addresses without reading their payloads.

`cf agent cancel <run> [--json]` writes a durable `cancelRequestedAt` timestamp
for the runner to observe. A repeated cancellation keeps the first timestamp,
and a terminal record is unchanged. Cancellation does not synchronously change
the run's state; the runner acknowledges it by ending the run `cancelled`.

`cf agent remove <run> [--json]` takes a finished run off the home queue, so
`ls` and `show` stop finding it. The record stays where it is, and the piece
that requested it keeps following it. It removes the one entry at the address
the record's id gives it, which is where the `agent` builtin lists every run. A
run that has not ended is refused (cancel it first), and so is a run the queue
lists more than once or anywhere else; nothing is removed then. Removing an
entry lowers no label: the entry's document keeps what it holds, and the queue
stops naming it, so reading the queue no longer reaches that entry's labels.

All four commands take `--identity` / `CF_IDENTITY` and `--api-url` /
`CF_API_URL`. The API URL names the home toolshed; each queue entry determines
the host used to read, cancel, or remove that record. Completion offers the
state vocabulary and live run ids from the home queue.

## Agent runner

`cf agent` groups the commands over agent requests, and prints its help when
given no subcommand. `cf agent runner` is the per-user process that runs agent
requests through independent local and Fabric lanes. The local lane serves a
host-owned Unix socket; `--local-only` needs neither an identity nor a toolshed
connection. On the Fabric lane, a pattern's `agent()` call becomes an `AgentRun`
record in the requesting space, listed in the requester's home-space agent queue
(`wish '#agent_queue'`,
[`HOME_SPACE.md`](../../docs/common/conventions/HOME_SPACE.md#agent-queue)). The
runner holds the requester's identity, sits on the machine where their Loom
instance lives, and pulls: nothing on a toolshed connects to it.

```bash
# Shown for illustration only.
cf agent runner --identity ./my.key --api-url https://toolshed.example \
  --local-api-url http://localhost:8000 \
  --loom-retrieval-config /etc/loom/retrieval.json
```

| Option                      | Meaning                                                                                                                                                                                   |
| --------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `--identity`, `CF_IDENTITY` | The keyfile of the user whose requests this runner runs.                                                                                                                                  |
| `--api-url`, `CF_API_URL`   | The toolshed serving that user's home space.                                                                                                                                              |
| `--local-api-url`           | The toolshed the runner sits beside, recorded as the runner's `host`. Defaults to `--api-url`.                                                                                            |
| `--loom-retrieval-config`   | The host-owned JSON file backing the read-only Loom tools. Without it the runner offers no `loom_*` tool.                                                                                 |
| `--commands-url`            | The host's command endpoint behind `list_commands` and `run_command` for Fabric runs. Without it the runner offers neither.                                                               |
| `--commands-actor`          | The actor a Fabric run's commands run as, passed to the host as given. Goes with `--commands-url`.                                                                                        |
| `--tools`                   | Comma-separated tool names the runner offers. Defaults to what its configuration backs.                                                                                                   |
| `--max-concurrent`          | How many runs the process holds at once. Defaults to 1.                                                                                                                                   |
| `--lease-seconds`           | How far a claim's lease reaches past the run's last durable write. Defaults to 300.                                                                                                       |
| `--work-root`               | Where run workspaces and artifacts go. Defaults to `$CF_HARNESS_HOME/agent-runs`, falling back to `$HOME/.cf-harness/agent-runs`.                                                         |
| `--model`                   | The model name passed to `cf-harness`.                                                                                                                                                    |
| `--local-jobs-socket`       | Serve local jobs on this Unix socket (see [Local jobs](#local-jobs)). Off unless named.                                                                                                   |
| `--local-job-profiles`      | The host-owned JSON file naming the profiles local jobs run under. Required with `--local-jobs-socket`.                                                                                   |
| `--local-jobs-store`        | The local job store. Defaults to `jobs.sqlite` beside the socket.                                                                                                                         |
| `--max-concurrent-local`    | How many local jobs run at once, beside and apart from `--max-concurrent`. Defaults to 2.                                                                                                 |
| `--local-only`              | Serve local jobs and start no Fabric lane; `--identity` and `--api-url` are then not needed.                                                                                              |
| `--host-sends-wants`        | The command host sends each change to its wants, and `POST /wants/delivered` after each start, which queued jobs that read the person's consent wait for (see [Local jobs](#local-jobs)). |

The model provider is the one `cf-harness` resolves, from
`CF_HARNESS_MODEL_PROVIDER` and then the persisted preference in its harness
home directory, except for a local job whose profile names one
([Local jobs](#local-jobs)). The Fabric lane uses the `context` prompt role, so
the default `enforce-strict` mode admits only `submit_result`; set
`CF_HARNESS_CFC_ENFORCEMENT_MODE=enforce-explicit` to use read tools.

A run's sandbox, and a local job's, is the one `cf-harness` selects from the
environment: `CF_HARNESS_SANDBOX_RUNTIME` names `runsc`, and with none named a
Mac with Apple silicon and Linux run on their native runtime; every other
platform names it, with its settings. The native runtime needs its store set up
(the cfc-vm store on a Mac, `~/.local/share/runsc-cfc` on Linux), though a named
`runsc` binary, rootfs or policy replaces that piece of it. With no policy
named, a Mac takes the home's default policy,
`~/.local/share/runsc-cfc/cfc-policy.json`, where it is there, and the cfc-vm
store's own otherwise; on Linux that file is the store's own policy, which the
selection looks for once. On Linux a network that forwards host ports or names
`bridge` needs `pasta` (passt) and `setpriv` (util-linux) on `PATH`, and
`unshare` for a root runner, and a refusal names the one missing; any other
network needs none of the three. A runner that is not root runs the store's
`runsc` rootless, and pasta in a user namespace even with a `runsc` named by
`CF_HARNESS_RUNSC_BINARY`, which runs as it is, so it needs a host that allows
unprivileged user namespaces; where `user.max_user_namespaces` is 0,
`kernel.unprivileged_userns_clone` is 0 or
`kernel.apparmor_restrict_unprivileged_userns` is 1, the refusal names the
`sudo sysctl -w` that allows them, or running as root. A Mac that is not Apple
silicon has no native runtime. The runner derives that selection as it starts,
before either lane serves, and exits with the harness's refusal where the
harness would refuse its jobs.

What the Fabric lane does, in order:

1. Connects to the home toolshed as the identity, creates the home pattern if
   the home space has none, and writes the queue's `agentRunner` entry
   `{ host, tools, registrationId, registeredAt }`. It refreshes the entry, with
   `lastClaimAt`, on every claim and clears it on stop only while its
   `registrationId` still matches.
2. Subscribes to the queue's `entries` and to every record they name, reading
   each record from the toolshed its entry's `host` names. It acts on a change
   to either; it has no polling timer.
3. Claims the oldest `queued` record whose `tools` it offers, while it holds
   fewer than `--max-concurrent` runs. A claim is one commit: `state: claimed`,
   `claim: { runner, leaseUntil }`, and `attempts` incremented. Two runners
   racing for one record conflict, and the loser finds the record claimed.
4. Runs the request with `cf-harness`: the request's inputs as input cells, its
   `maxConfidentiality` as the fabric session's read ceiling, its task under the
   prompt-slot role `context`. Each transcript event the harness persists renews
   `claim.leaseUntil`.
5. Hands the model's structured result to the harness's result writer, and
   writes the record's terminal fields: `result`, `outcome`, `usage`,
   `usageCoverage`, `modelTurns`, `toolCalls`, `runRef`.

| A run that…                                           | ends                         |
| ----------------------------------------------------- | ---------------------------- |
| produced a result the writer wrote                    | `completed`                  |
| hit the model-turn limit                              | `failed`, `LIMIT_REACHED`    |
| finished without a result satisfying its schema       | `failed`, `INVALID_RESULT`   |
| failed in the model, a tool, or storage               | `failed`, `PROVIDER_FAILURE` |
| was stopped by a read the read ceiling withholds      | `failed`, `CFC_REFUSED`      |
| had its result write refused by the space's policy    | `refused`, `REFUSED`         |
| was cancelled (`cancelRequestedAt` set on the record) | `cancelled`, `CANCELLED`     |

A `claimed` or `running` record whose `leaseUntil` has passed is treated as
having stopped writing. The runner wakes at known lease deadlines, or another
runner sees it on start or a queue change; it queues it again when its
`attempts` is 1 and ends it `failed` as `RUNNER_LOST` when its `attempts` is 2.
If `cancelRequestedAt` is set, recovery ends the expired record as `cancelled`
instead. A live lease stays with its runner.

Agent commands use a full connection for the home deployment. For queued
records, the runner opens and reuses one storage-only runtime for each distinct
record host without changing the process's deployment settings. The runner and
inspection commands share this connection path. The runner is the one command
that the next section's rule does not bound to a single deployment.

### Local jobs

With `--local-jobs-socket` and `--local-job-profiles`, the runner also runs
local jobs: work a local caller hands it directly, which never enters the
fabric. It serves them first and on its own, so they run whether or not the
Fabric lane starts; a Fabric lane that fails to start is reported and leaves the
local jobs served. A local lane that fails to start is reported with its reason,
and the Fabric lane still starts. With `--local-only` there is no Fabric lane,
and a local startup failure stops the runner.

The service exclusively locks both its socket and store for its lifetime. An
active listener is refused; a socket whose listener is gone is reclaimed.
Persistent `<socket>.lock` and `<store>.lock` files retain their inodes, while
the kernel releases ownership on shutdown or crash. Startup cleanup aborts
active runs and waits for them to settle, closes the store and listener, and
removes its token. Active job rows remain `running`; the next start recovers
them as `interrupted` with `RUNNER_RESTARTED`. Before settling their waiting
messages, startup checks each recorded harness run root for a continuable
checkpoint. A checkpoint lets waiting messages open a follow-up; without one,
they drop as `interrupted`. Requests receive 503 until initialization completes.

The door is HTTP on the Unix socket, mode 0600, with a bearer token in
`<socket>.token`, also 0600, minted at each start and renamed into place whole,
which a command host watching the directory takes as the sign that the runner
started: reaching the socket is the authority. A caller enqueues
`{caller, profile, idempotencyKey, task,
instructions?, context?, resultSchema?, tools?, maxModelTurns?, maxInputBytes?,
maxOutputTokens?, imageAttachments?, depth?, tags?, domains?, reasoningEffort?,
browserHost?, inputs?, foreignSpaces?, interactive?, hostMounts?}`
with `POST /jobs`, bounded at 1 MiB of UTF-8 JSON before parsing, reads a job
with `GET /jobs/<id>` or the newest with `GET /jobs?limit=n` (narrowed to one
caller's or one profile's jobs with `caller=` and `profile=`), stops one with
`POST /jobs/<id>/cancel`, and watches one with
`GET /jobs/<id>/events?after=<seq>`, a stream of server-sent events that ends
after the job's terminal state. None of these answers holds a payment card
number: in each string and field name it writes to its database, the runner
replaces each number with words that show only its last four digits, and it
answers with what it wrote. The exception is the fields that hold ids, tokens,
digests, codes and labels, which it writes as they are, since one may be shaped
like a card number. The first time it opens a database, which it records there,
it so describes each number a row an older runner wrote holds, and retakes over
the words so described the digest of each intent that runner minted. It holds
the person's words as written (a job's task, instructions and grant words, and a
message's words) only in memory, for the job's run, so a job that outlives the
runner's process runs with none (CFC §13.13.19.15). The command host tells the
runner of each change to a want that has had a job with
`POST /wants/<id>/changed`, exactly `{person, live, grant}`, which ends the
want's standing grant in the jobs that hold it once it no longer covers their
words, and, once the want is no longer live, the browsing scopes whose latest
job runs it, and which ends with `POST /wants/delivered` after a start;
`docs/specs/agent-browsing-sessions.md`, "Hearing that a want changed", says
how. A request's `depth` (`quick`, `standard` or `deep`), `tags` and `domains`
say how far to take the task, what kind of work it is and where it happens, each
of the last two in place of the harness's classification. `domains: []` states
no domain; `tags` must name at least one known tag. They grant nothing.
`reasoningEffort` may lower the profile's, never raise it. `GET /health` keeps
`lanes.local` and `lanes.fabric` as booleans and adds `readiness.local` and
`readiness.fabric`, each `{state, since, reason}`. States are `starting`, `up`,
`down`, or `refused`; `since` is an ISO timestamp of the last state or reason
change. `reason` is null for an up lane. Fabric remains `starting` until its
first successful queue scan; `--local-only` leaves it `down` with that reason,
and a failed start leaves it `refused` with the error. Observed queue scan or
record-follow failures mark it `down`; a successful scan marks it `up`. An idle
queue is healthy: this does not detect a subscription that silently stops
delivering changes.

The listing also accepts `contextKey` and `contextValue` together: a simple
identifier naming a top-level context field, and the string it equals or its
array contains, as given or as the runner writes it, with each payment card
number described. So a value shaped like a card number also matches the jobs
whose context holds another that ends in the same four digits: the runner keeps
a request's `context` described, since a job's model is shown it as the person's
screen where the request gives no `quotedContext`. A browsing run that the job
starts is shown neither. The value may be empty and is limited to 4,096 UTF-16
code units; names and cursor ids are nonempty and limited to 200. Each filter
and cursor parameter may occur only once. All filters apply before the limit.
The response's `nextCursor` is the id of the last returned job when more match,
and null at the end of retained history; otherwise pass it as `before`, keeping
the same filters, to read the next page. Jobs added between pages do not shift
the continuation. An unknown cursor is refused. These are read filters on the
private socket, not grants of authority over a job.

`interactive` is an optional boolean indicating that a person is waiting.
Interactive queued jobs start ahead of every queued background job, oldest first
within each class. The local lane runs at most `--max-concurrent-local` jobs at
once. With at least two slots, background jobs may occupy at most one fewer than
that limit, holding the last slot for an interactive job; interactive jobs may
use any free slot. With one slot, nothing is reserved because one slot cannot be
reserved while still running background jobs. The flag only orders admission and
reserves capacity. It participates in enqueue idempotency and is inherited by
follow-ups with the retained request.

Health also lists `routes` as `{method, path}` entries (`:id` is a path
parameter), the loaded `profileFile`, the resolved SQLite `storePath`, and
`labsCommit` captured at startup (null when no build or checkout identity is
available). The browser stream route serves server-sent events. Route
availability does not imply that every profile permits a browser host.

`cf agent status --local-jobs-socket /path/to/jobs.sock` reads authenticated
health using the token beside the socket and prints the whole JSON record. It
never submits a job or probes a browser route. During local initialization,
authenticated health returns HTTP 503 with the readiness record, which this
command prints. Other HTTP errors, transport and parsing failures exit with an
error.

A profile, named in the host's file, is the authority a job runs with: its
tools, its host Loom files, its model-turn cap, the prompt-slot role its task
binds as, and whether a job may bring a browser host (`browserHost: true`). A
request may name fewer tools and fewer turns, narrow its model limits, and,
under a profile that admits one, declare a browser host (below); leaving it out
declines the browser. Under a profile with a fabric session it may hand the job
pieces as `inputs: {<name>: <address>}`: each becomes an input cell the model
holds as a handle from its first turn. An address naming another space by DID
(`//<did>/of:<id>`) needs that space's host in
`foreignSpaces: {<did>: <origin>}`; the job's session is routed there for that
space, under the profile's identity, and may call the verbs of the piece it was
handed. An input in another space with no host, a `foreignSpaces` entry no input
names, or a slug address naming another space is refused at enqueue as
`beyond_profile`. A request may also narrow `hostMounts` as described below, and
may set no other profile fields. A job runs through the same `cf-harness` path
as an agent run, with the fabric session its profile names, if any. Every tool
call, including delegated calls, produces progress, as does its return. A `step`
carries `{turn, tool}`, and the same step again with `returned: true` once the
calls of that turn have returned and the loop's model has the turn. A `command`
records each command the host ran for it. Children add
`child: {profile, childRunId, parentToolCallId, depth}` to either body. The
harness admits one level of delegation, so depth is `1`. Only a child's
`browser` tool steps carry `action` (such as `click` or `snapshot`), without the
operation's arguments or page content. Other child tool steps, such as
`submit_result`, omit `action`.

A profile's fabric session reads at its identity's ceiling, that identity's own
clause; the runner reads no space's ACL for a local job, so no space's clause is
granted. A profile whose `fabric` sets `admitsUnscreened: true` also admits,
beside that ceiling, a clause carrying either caveat on text someone else wrote,
the unscreened prompt-injection caveat (`prompt-injection-risk-unscreened`) or
the prompt-influence caveat (`prompt-influence`), from any source. That is how
its jobs see the owner's data that came in unscreened, such as a Loom command's
answer labeled the owner's and unscreened, and what a web page showed, which
carries both. What agent browsing reads from a signed-in session is labeled
`anyOf(User(<person>), web-account-data{<person>, <site>})`, so the person's own
account data fits the identity's ceiling through its `User` alternative and
needs no grant. A clause with no alternative that the ceiling or an admitted
caveat kind covers stays outside the run, such as one made up of other
principals or of caveats of other kinds, and every label stays on what the job
observes. The jobs' acts are gated as any job's are: writes, external deliveries
and unknown effects need a direct command under the enforce modes. A job that
browses in its host's sessions keeps no fabric session, so the grant does not
reach its agents.

A local job profile can set `taskDelivery: "file"` for jobs that consume a
structured task in the workspace. On the opening run, the runner writes the
submitted task to `.job-task` before the first turn, and puts its location in
the task's prompt slot. The file never holds a payment card number the person
wrote. In a job that may browse, it holds in the number's place the reference
the prompt would hold, which shows the last four digits and which `browser_act`
can enter. In any other job, it holds words that show the last four digits, and
the model reads the number only as described. The workspace must have that name
free. Follow-up messages arrive inline in the same conversation and workspace.

A profile may grant `hostMounts`, a list of
`{name, hostPath, sandboxPath, mode, hidden?}` objects. Each names an existing
host directory mounted into the job's sandbox, with `mode: "readonly"` or
`"writable"`. `hidden` lists names in the directory's root the sandbox does not
see, such as `.git`, each made of at most 255 ASCII letters, digits, dots,
underscores or dashes. Where one is a directory on the host, every spelling the
host's volume reads as it (`.GIT` on a volume that ignores case) is covered by
an empty read-only one. Where it is a file or a link, or the volume ignores some
characters in names, as HFS+ ignores zero-width ones and FAT a trailing dot,
every container is refused, so the job fails at its first command. A name that
does not exist is left alone, so a writable mount lets a job create it. A
narrowed request keeps a selected mount's hidden names. Mount names start with
an alphanumeric character and contain only alphanumerics, dots, underscores, or
dashes; names must be unique. Host paths resolve relative to the profile file's
directory and must name existing non-root directories. Sandbox paths must be
absolute and non-root. The runner uses cf-harness's mount validation when
reading the profile file, so an invalid grant refuses startup. Fields must fit
the harness's comma-separated grammar: no commas or surrounding whitespace.

A request may narrow that grant with `hostMounts: [{name, mode?}]`, selecting
only profile mounts and optionally lowering `writable` to `readonly`. An omitted
mode keeps the granted mode. An ungranted name or a request for `writable` on a
`readonly` mount is `400 beyond_profile`; requests cannot set mount paths.
Omitting `hostMounts` retains all profile mounts, while `[]` selects none. The
selection participates in enqueue idempotency and is retained by follow-ups.
Every run, including a follow-up, reapplies its effective mounts and advertises
them in its prompt.

Each root assistant message with nonempty content emits one `text {turn, text}`
event, whole and without truncation or coalescing, in order with its steps.
Where the run tracks a label of its model context, each `text`, `step` and
`command` event also carries `label`, the label of the context it was written
in: the root loop's, or a child's for a child's event. Delegated assistant text
is not emitted. Turns start at this job's first model call, including on
follow-ups. The store keeps these events durably, so a job's event history holds
its assistant text. Reasoning is not emitted.

After each completed model call, including descendant calls, a
`usage {usage, coverage}` event reports cumulative usage for this run. Its
`coverage` matches the report's `usageCoverage`: `including-descendants` when
the harness supplies the total for the tree, otherwise `direct`. Unreported
usage is omitted until the provider supplies a measurement; partial measurements
do not account for unreported provider work.

The lane coalesces consecutive steps with the same tool, child, browser action
and `returned`, ignoring turn numbers. Thus N identical browser operations in
successive turns publish 2N steps, a call and its return each, and the time
between a step and the next is either the call or the model's turn after it;
changing action or child publishes a new one. Commands are never coalesced, and
a command breaks the step's repetition. Volume is bounded by these visible
transitions plus command receipts, rather than transcript size. The job
snapshot's `step` names the active child's tool until the parent's
`delegate_task` result arrives. Among pending siblings the latest activity wins,
including returns and command receipts; a returning child reveals its sibling's
last step, and the parent's step resumes when no child remains. Children cannot
delegate further; nested progress needs lineage in the harness's transcript
contract before that restriction is widened.

A profile may name the `model` its jobs run, in place of the runner's `--model`,
and the `modelProvider` they run on, `openai-codex` or
`openai-compatible-gateway`, which the runner passes to `cf-harness` as
`--model-provider`. A profile naming a provider fixes the provider its jobs'
model calls go to; one naming none leaves `cf-harness` to resolve a provider as
each job starts, from `CF_HARNESS_MODEL_PROVIDER` and then the harness home's
persisted preference. Such a profile that bounds model calls fails each job that
resolves to `openai-compatible-gateway`, which cannot verify the bounds. The
runner refuses a profile file naming a provider `cf-harness` does not know. A
follow-up continues its predecessor's recorded run, and `cf-harness` refuses to
continue a run on a provider other than the one it recorded, or on another model
where it recorded one. A follow-up under a profile whose `modelProvider` differs
from its predecessor's recorded provider therefore fails `PROVIDER_FAILURE`
before any model call, with the `errorDetail`
`continue provider mismatch: run uses <recorded>, requested <profile's>`. It
records no run, so the conversation it ends can open no further follow-up; a
host that changes a profile's provider starts a new job instead. A job pinned to
`openai-codex` runs without `CF_HARNESS_GATEWAY_BASE_URL` and
`CF_HARNESS_GATEWAY_AUTH_MODE`, which the harness refuses beside that provider,
so one runner can serve gateway and Codex profiles alike.

A host profile may bound each model call with `maxInputBytes` and
`maxOutputTokens`; a caller may only narrow either ceiling. Bounded calls use
`openai-codex`, make one provider attempt without transport retries (a request
whose access token the provider refuses is issued once more with a refreshed
token), check the final UTF-8 request body before sending it, and set the
provider's output-token ceiling, including reasoning tokens. The byte check
includes instructions, history and tool schemas and rejects oversized context
without discarding it. The same model client carries these limits into research
and delegated calls. A run under the gateway provider refuses these limits as
its model client is built, before any model call; a profile pinned to
`openai-compatible-gateway` that sets either is refused when the profile file is
read, and a request naming either under such a profile is refused
`beyond_profile`. An input-byte ceiling is not a token count; callers budgeting
tokens must reserve separate provider framing headroom. Provider-added
native-search context and image token expansion require separate accounting; the
serialized byte check does not bound them. A response that reaches its
output-token ceiling ends as a provider failure, with no partial structured
result admitted.

`imageAttachments` contains at most eight `{mediaType, base64}` objects, using
PNG, JPEG, GIF or WebP bytes. Canonical base64 and the declared image signature
are validated before enqueue; the whole request still fits the same 1 MiB body
limit. The harness snapshots these bytes into the job's workspace and sends the
images through its normal image attachment path. Attachments confer no authority
to read a host path. Their exact bytes participate in the enqueue idempotency
key.

Enqueue commits its job and first event in a SQLite WAL transaction with
`synchronous = FULL` before acknowledging it. Repeating a caller's idempotency
key with the same request returns that job, even after the host's profiles
change or drop the job's profile, since only a job to be added is held to the
profiles; a different request or profile returns a conflict.

A caller sends another message with `POST /jobs/<id>/messages`, also bounded at
1 MiB of UTF-8 JSON:

```json
{
  "caller": "cfs:weaver",
  "idempotencyKey": "message-81",
  "message": "Use the April numbers.",
  "instructions": "Answer briefly."
}
```

`caller` must match the conversation's caller. `message` is a nonempty string;
`instructions` is optional and replaces the system framing of a follow-up,
inherited by later jobs unless replaced again. `imageAttachments`, `inputs` and
`foreignSpaces` use the enqueue shapes, bounds and profile validation. Images
join the follow-up's new prompt; inputs add named handles, with foreign spaces
routed as on enqueue. Existing history and held input routes carry forward;
omitted attachments are not sent again as new inputs.

`instructions`, `imageAttachments` and `inputs` (with their `foreignSpaces`) are
follow-up-only: a message carrying any of them, to a queued or running head with
no cancel requested, is refused as `409 follow_up_only`. After cancel, they wait
for their own follow-up. If a new input name collides with a held input,
assigned slug or grant, acceptance still returns normally and the follow-up
fails `PROVIDER_FAILURE` before any model call, with the builder's own reason in
`errorDetail`.

The request grants no profile, tools or limits. Any job id in a conversation
addresses its newest job, the head. Every local run receives the message hook. A
message to a queued or running head waits there to be taken at a model turn
boundary. A message to a finished head with a recorded run opens a new queued
job, with `continues` naming its predecessor, its task replaced by the message,
and the rest of the predecessor's request inherited. A recorded run has a
complete checkpoint from which another run can start. An interrupted job is
continuable when recovery finds such a checkpoint.

The response is `201 {message, job}` on acceptance or `200 {message, job}` on
replay. The message record has fixed `key`, `target`, `message`, `acceptedAt`
and, when supplied, `instructions`, `imageAttachments`, `inputs` and
`foreignSpaces`. Its current `delivery` is `pending`, `delivered`, `follow-up`,
or `dropped`; `jobId` names the job waiting on or answering it, `turn` is
present after delivery, and `reason` after a drop. `job` is that job's current
snapshot. A first acceptance returns `pending` or `follow-up`. The same
caller/key/fingerprint returns the current record without writing events, even
after the head moves on or can no longer continue. The fingerprint includes the
target id, message, and presence and value of instructions, images, inputs and
foreign-space routes. Keys share one namespace per caller with enqueue: reusing
a key across routes, or changing its fingerprint, returns
`409 idempotency_conflict`.

The job view adds `continues`, `continuedBy` (its sole follow-up once opened),
`openedBy` (the message that opened a follow-up), and `messages` (the current
records of messages that waited on this job, in acceptance order). A finished
job stays finished. Its event stream stays unchanged when a later message opens
a follow-up directly; the follow-up starts with its own queued event.

A waiting message publishes `message {key, delivery: "pending"}`. Taking it
publishes `{key, delivery: "delivered", turn}`. When a job ends, its first
remaining message opens one follow-up and publishes
`{key, delivery: "follow-up", jobId}`; the rest publish
`{key, delivery: "moved", jobId}` on the old job and `pending` on the new job.
Each such outcome precedes the old job's terminal state event. A run takes
messages in acceptance order up to the first message only a follow-up can
answer, one carrying `instructions`, `imageAttachments` or `inputs`, or the
first message accepted after that holder's cancel request. Messages behind it
wait with it. A moved message loses the old holder's cancellation restriction,
but a message carrying instructions or attachments still waits to open its own
follow-up.

Cancellation drops waiting messages accepted before the request as
`{key, delivery: "dropped", reason: "cancelled"}`. Later messages wait for the
follow-up. Without a recorded run, remaining messages drop as `not_continuable`,
or `interrupted` on restart recovery, before the terminal event. Queued
cancellation and `PROFILE_UNAVAILABLE` failures have no recorded run.

Every refusal is `{ok: false, code, error}`:

| Status | Code                   | Condition                                                                                      |
| ------ | ---------------------- | ---------------------------------------------------------------------------------------------- |
| 400    | `invalid_request`      | Invalid JSON, missing or mistyped fields, or an empty message.                                 |
| 413    | `too_large`            | The body exceeds 1 MiB.                                                                        |
| 404    | `not_found`            | The target job does not exist.                                                                 |
| 403    | `not_callers`          | The body names another caller.                                                                 |
| 409    | `not_continuable`      | The finished head, including an interrupted one, has no complete recorded checkpoint.          |
| 409    | `follow_up_only`       | `instructions`, `imageAttachments` or `inputs` sent to a queued or running head before cancel. |
| 400    | `unknown_profile`      | Opening a follow-up or admitting attachments needs a profile no longer named.                  |
| 400    | `beyond_profile`       | The follow-up request exceeds or invalidates its profile.                                      |
| 409    | `idempotency_conflict` | The caller's key already names another request or route.                                       |

The local harness lane takes messages at model-turn boundaries. A finished job
with a recorded checkpoint can open a follow-up, whose new harness run carries
the predecessor's history and handles. Each conversation uses its first job's
workspace; each job keeps its own artifacts and result file. A follow-up's
instructions and context replace its system framing. A message after a cancel
request waits for a follow-up. Jobs without a complete checkpoint cannot be
continued.

Each `command` event carries `{command, ok, outputs?}`. A refused command also
carries the outcome's `code` and `hostCode` when present, and `error` from an
admitted host answer, limited to 500 characters. An answer withheld by CFC
contributes no reason text or outputs. The job snapshot's `commands` array holds
these same bodies in execution order.

The lane binds each harness invocation to the stored job's `id`. When the
profile names a command endpoint (`commands: {url, actor}`), every request to it
carries that job id in the `X-Loom-Agent-Run-Id` header. The request and model
tool arguments cannot select the identity, and concurrent jobs have separate
bindings.

A caller that can show a browser declares `browserHost: {}` on enqueue, under a
profile that admits one, and the job browses through it: the lane adds
`delegate_task` and the `browser` subagent profile to that job alone, as the
console's `--allow-browser-host` does for a turn. A caller whose browser keeps
named sessions declares `browserHost: {"sessions": true}`. Where the job's
`context` also names the person, the runner reads the person's consent in it and
in the messages to its conversation, and the job then browses in those sessions,
or has no browser. A job that a runner which predates sessions added browses
through a child. The caller holds `GET /jobs/<id>/browser/stream` open, a stream
of server-sent `request {id, session, operation}` (with `session` absent for the
job's unnamed session), `withdraw {id}` and `close` events, and answers each
operation with `POST /jobs/<id>/browser/result {id, result}` (the operations and
results are cf-harness's `contracts/browser-host.ts`). The semantics are the
console host's: every operation is answered, one withdrawn while the host holds
it is acknowledged by its answer before the next operation for the same session
is sent, other sessions and every `session-list` and `site-of` carry on, and the
job's end says `close` and settles anything outstanding as `session-ended`.
Unlike the console's, the stream is resumable, since the caller is usually a
relay: a dropped stream leaves the host open, a new attach replaces the old and
is sent every operation still unanswered and every withdrawal still
unacknowledged first, and a repeated answer reads as a duplicate. A host that
ends the job's browser on its own says so with `POST /jobs/<id>/browser/detach`,
after which every outstanding and later operation, in every session, settles as
`session-ended`; a detach for a job with no browser host, or one already
detached, succeeds and changes nothing. `GET /jobs/<id>` shows the host as
`browser {state, attached, outstanding, withdrawn}`.

`resultSchema` is optional. With a schema, a job ends `completed` with its
validated JSON result once the harness accepts the model's `submit_result` and
no message is waiting to be taken; the harness writes the result as the model
gave it to `.job-results` in the workspace, and the runner removes that file
when the job's run ends, once it has read it, so no later job in the
conversation reads it; the run then asks the model for nothing further, so
nothing after the accepted result can fail it. When a message is waiting and a
model turn remains, the run takes it and continues, and that later work decides
how the job ends: a later `submit_result` replaces the result, and a later
failure or cancellation is the job's outcome. Without a schema, the job has no
structured-result contract, result file or `submit_result` tool, and its
`result` is the final assistant text as a plain string. Follow-ups inherit the
absence of a schema. An empty assistant answer with no tool calls fails under
the harness's existing `PROVIDER_FAILURE` handling; exhausting its turn budget
without a final answer remains `LIMIT_REACHED`. A job that ends `failed` carries
`errorCode`, and `errorDetail` where the run said why: for `INVALID_RESULT`,
that no structured result was submitted, or the field the schema refused and the
reason. Both appear in the job snapshot and in its final `state` event.

A job the runner was running when it stopped or crashed ends `interrupted`
(`RUNNER_RESTARTED`) when it next starts, and is never run again: it may already
have changed things. Its recorded checkpoint can seed a new follow-up, whether
the message waited through the restart or arrived afterward. The new run retains
completed work and marks the prior request as interrupted.

## What a run loads

A run of `cf` loads only the command it addresses. `commands/root.ts` names
every top-level command with its description and a function that loads it, so
`cf --help` loads no command and `cf piece call` loads `piece` alone. The root's
help prints those descriptions, and a test holds them equal to what each command
declares, so a change to a top-level command's description or positionals is
made in both places. A new top-level command is a new entry in that table.
`commands/main.ts` is the whole tree, loaded, for the tools that walk it.

Most of what starting `cf` costs is Deno reading the modules a run can reach
([`docs/development/imports.md`](../../docs/development/imports.md#what-starting-a-program-reads)),
so a command that only talks to a running piece reads neither the compiler nor
the memory engine. `test/start-graph.test.ts` holds those limits. A path in
`piece` or `cell` that needs the compiler loads it where it needs it, with
`await import(...)`. The launcher starts `cf` with
`--unstable-lazy-dynamic-imports`, without which Deno reads what those imports
name anyway. A compiled binary embeds them all and loads the same subset.

## One deployment per process

A `cf` process talks to one deployment. Opening a connection writes settings
that belong to the deployment into state that belongs to the process — the
endpoint an LLM call reaches, the base URL a pattern's relative `fetch` resolves
against, the ambient experimental flags a runtime applies — and none of it is
scoped to the connection that wrote it. So a connection to a second deployment
is refused, naming both, rather than rewriting what the first one set while the
first connection carries on against the new settings. `claimProcessDeployment`
in `lib/process-deployment.ts` is where that is decided, and `loadPieces` claims
on the way to opening a connection. What counts as the same deployment is the
spelling `cf` normalizes an API URL to, so a trailing slash or a query string
does not make a second one. Two deployments therefore need two processes, and
restarting is how one process changes deployment — a claim stands whether or not
the connection it was made for opened, so a well-formed host that answers
nothing holds it too.

One invocation of `cf` reaches one deployment, so the limit costs a command
nothing. What it constrains is a caller holding a connection across many
commands, and two more pieces of state constrain that caller the same way with
no check behind them, because a second connection to one deployment is
indistinguishable from the several a single verb already opens: the hint posture
`--quiet` sets, which stands as the last caller left it, and the write receipt's
memo, which names a space once for the life of the process.

## Output Conventions

- stdout carries command output only; hints and diagnostics go to stderr.
  `cf cell get` prints JSON and represents an absent value as `null`.
- ANSI colors are emitted only when stdout is a TTY. `--no-color` or
  `NO_COLOR=1` disables them everywhere (including Cliffy help/usage output);
  `FORCE_COLOR=1`/`CLICOLOR_FORCE=1` forces them when piped. The policy is
  applied in `lib/color-mode.ts` and guarded by `test/color-mode.test.ts`. The
  rendering checks use child processes with explicit color environment settings,
  so the suite can run with `NO_COLOR` set or unset. The
  [Cliffy dependency guidance](../../docs/development/DEPENDENCIES.md#cliffy)
  owns the import-map constraint that keeps this behavior working.
- `-q/--quiet` (on `piece`/`wish` subcommands) suppresses the stderr hint and
  next-step blocks. It deliberately does NOT change the log floor: consumers
  parse `--quiet` runs' stderr for runtime warnings (Loom's stale-root heal
  greps for `load-pattern-by-identity-source-miss`). Use `--log-level error` to
  drop warnings; the two compose.
- `cf piece call` accepts its payload as an inline JSON argument, `-` for stdin,
  an implicit pipe (no payload argument), or schema-derived flags in the
  callable's section — directly after the verb, before any `--`.
- A `cf cell get` path that doesn't resolve prints a one-line error on stderr
  and exits 1 — it is a data error, not a usage error. A `piece link` that fails
  endpoint or contract validation reports the same way.
- The launcher spawns the child CLI with `deno run --quiet` so Deno's own
  warnings (npm "Ignored build scripts" banner) never reach users.

### What a read and a call do under server execution

With server execution on, the serving runtime runs the handlers and derives what
a read returns, and `cf` runs no piece. `cf piece call` sends the event, waits
for the server to confirm the handling, and reads the result off the handling's
receipt, without loading the pattern unless a payload needs its event contract.
A tool is the exception: it runs to completion in the command's own process, and
so does the wish behind `cf wish`.

`cf piece new`, `cf piece setsrc`, and `cf piece link` start nothing either.
`--no-start` on `cf piece new` still asks the serving loop not to derive the
piece until something demands it, and on `cf piece link` it changes nothing.
`--select`, `--schema`, and `--filter` shape what a read returned, with no
pattern graph and no commit.

`cf cell get`, `cf piece inspect`, `cf piece view`, `cf piece step`, and
`cf piece
render` pull what they read from the server. A pull waits until the
serving runtime has reacted to every authored commit at or below the server's
head as it stands when the read begins. A `cf cell set` that sends an event
returns with the event committed and that run still ahead, and a `cf piece call`
returns that way under `--no-wait`, so this is what makes a read that follows
one, from the same process or another, see what the run stored. A server that
does not report which commits are authored gets no such wait, and the command
says so on stderr, since the read may not show a run a send just started.

A pull also asks the server for the value, as a client rendering it would, and
waits until the serving loop has settled with that demand included
(`registerServedRead()`, `docs/features/view-scoped-client-replication.md`), so
a derived value nothing else was demanding is current when it is read. It
registers that request before the wait for the head. A server with no view
protocol, or one that predates `read` views, gets no such request: the command
says so on stderr and reads what the server has stored.

A space can have no serving loop that will start for the read: one whose serving
worker was stopped after its heap reached its limit is served again only when a
commit or a pattern-lifecycle verb names it. The server says so in answer to the
request, at once or when the worker stops during the wait, and the command stops
waiting for either step, warns on stderr that the space is not being served and
that the value may be stale, and reads what the server has stored. The command
still succeeds.

`cf piece step` is therefore only a pull, and writes nothing, and `--step` on
`cf
cell get` adds nothing to the read. `cf cell get --no-run` skips both waits
and returns what the store holds now, which for a derived value nothing has
demanded yet is nothing, reported as `null`.

With server execution off, this runtime runs what it reads, and none of this
applies.

### What a call refuses before it dispatches

When ordinary callable lookup finds no verb, `cf piece call` checks the deployed
pattern's catalog before attempting a stream cast. A name absent from an
available catalog is refused without dispatching: stderr lists the public verbs,
including labeled wrappers and deprecated verbs, and commands to discover and
read fields. The call exits 1 and writes no invocation result. Stored callables
remain callable without a catalog, and unavailable pattern metadata leaves the
stream fallback usable.

An unknown-verb refusal, rejected payload, or pre-dispatch argument validation
failure suppresses the deferred CLI-ahead version note. Other failures can carry
neutral version context: commit distance alone does not establish
incompatibility or explain a failure. For a local server you control, restarting
it from the CLI's checkout aligns the versions. Warnings for an older CLI,
diverged versions, or unknown ancestry retain their connection-time behavior.

`cf piece call` judges the payload against the verb's declared event schema
before anything is sent, so a refusal costs nothing: the invocation id was never
spent and the corrected retry can reuse it.

A field the verb does not declare is one of the things it refuses. The runtime
hands a handler the fields its event schema names and drops the rest, so a
payload carrying a field nobody declared would otherwise run the handler without
it and report the call settled. The refusal names the field, the position it sat
at, the vocabulary that position takes, and the declared name it is one edit
from:

```console
$ cf piece call --cell ID addItem '{"titel":"Milk","done":false}'
Invalid input for "addItem": "titel" at <event> is not a field this verb
declares. Did you mean "title"? <event> takes "title", "done"
```

Positions below the root are spelled the way a `--schema` position is —
`<event>.item`, `<event>.tags[1]` — so one vocabulary covers both refusals.

`cf exec` refuses the same mistake in the same words when it arrives as a flag,
which is how the mounted-file door spells a field. Only the spelling differs,
because that is what the caller typed and must retype; the position is always
`<event>`, since a flag can name nothing below the root:

```console
$ cf exec /tmp/cf/home/pieces/notes/result/addItem.handler invoke --titel Milk
"--titel" at <event> is not a field this verb declares. Did you mean
"--title"? <event> takes "--title", "--done"
```

What the two doors LET THROUGH matches as well, which is the half worth relying
on: a flag naming an undeclared field is accepted exactly where the same field
would be accepted in a payload, and refused exactly where it would be refused.
Both doors read that from one place, so neither can drift into its own opinion
of what a schema permits.

Every position that names its fields is judged, whether it states
`type: "object"`, carries a `properties` map with no type beside it, states a
type union admitting an object, or reaches its map through a conjunction, whose
fields are the union across its members. A **disjunction** (`anyOf`, `oneOf`) is
passed over — a payload need satisfy only one branch — and so is a position
marked as a cell or a stream, which may hold a link rather than a value. A call
reaching either goes out rather than being refused on a guess.

The declared vocabulary is what `cf piece call --cell ID <verb> --help` prints,
which is the list to check when a field comes back refused. It names the fields
the verb's handler READS, which can be fewer than its TypeScript event type
declares: a field the body never touches is one the runtime would have dropped,
and the refusal says so rather than accepting it and losing it.

A verb that publishes **no event schema at all**, or one whose schema carries no
`properties` key, takes any payload: with nothing declared, nothing is dropped
either. That is not the same as a schema whose `properties` is empty — that one
declares that there are no fields, so the runtime delivers none and every field
a caller sends is refused.

### Transforming command output

Reading is one operation reached from four starting points, and every one of
them takes the same three flags — `--filter`, `--select` and `--schema` — with
the same grammar, the same conflict rule and the same error messages. The
vocabulary is learned once and written wherever you arrived from.

`cf cell get` filters an array before it reaches stdout and projects the result
to a smaller shape:

```bash
cf cell get --cell ID items --filter '.status == "open"'
cf cell get --cell ID items \
  --filter '.status == "open" and .score >= 10' \
  --select id,title,author.name
```

A path read first resolves the piece's canonical result and metadata, then pulls
the selected path. It does not first synchronize the producer's entire result
schema. Reading the root still requests the whole result. With server execution
off, `--step` also starts the piece and waits for asynchronous work, including
session-scoped store queries and their reactive updates, to settle before
reading, and its execution can demand inputs beyond the selected output. Under
server execution it starts nothing. Missing-path diagnostics can require a
broader root read.

`cf piece call` writes them **past the `--` that closes the callable's
section**. The callable name opens that section, so everything between the two
belongs to the verb, and a projection reaches the read step by stepping past the
marker:

```bash
cf piece call --cell ID addTopic '{"title":"Ship it"}' -- --select topic.title
cf piece call --cell ID listTopics -- --filter '.status == "open"'
```

`wish` writes them beside the target it resolves:

```bash
cf wish '#profile' -i ./claude.key --select name,bio
cf wish '#mentionable' -i ./claude.key -s my-space --filter '.status == "open"'
```

`exec` writes them the same way, past the marker that closes the section the
mounted file opened:

```bash
cf exec /tmp/cf/…/result/search.tool --query milk -- --select id,title
cf exec /tmp/cf/…/result/add.handler --title Milk -- --select 'entry@'
```

That is one rule rather than two. The read options come after the thing they
shape on every command that has them, and the marker appears exactly where
something else owns flags in between:

```text
cf cell get  <addr> [path]           --select …
cf wish <target>                --select …
cf piece call <target> <verb> <input> -- --select …
cf exec <mountedFile> <input>   -- --select …
```

A projection written before the verb is refused rather than accepted quietly —
it would name positions in a result nothing has identified yet — and so is one
written inside the callable's section, where the verb's own fields are read.
Each refusal names the section the flag belongs to and prints the line that
works.

A mounted callable run through its own shebang — `./search.tool --query milk` —
cannot carry them, because the shim appends its arguments after the file. Reach
for the `cf exec` spelling when you want to shape what comes back.

Everything below describes all four. What differs is only what the selection is
about:

| Command         | What the selection shapes                                                                                |
| --------------- | -------------------------------------------------------------------------------------------------------- |
| `cf cell get`   | the value at the cell its address and path name                                                          |
| `cf piece call` | the **result of the call** — a handler's `result` inside the Invocation JSON, or a tool's JSON on stdout |
| `wish`          | the cell the query resolved to, before the walk that strips handles                                      |
| `exec`          | the same result `cf piece call` shapes, for the verb the mounted file names                              |

See [what a selection means for a call](#what-a-selection-means-for-a-call) for
the cases where the call's difference shows. `exec` is the same invocation
reached through a mount, so it meets the value-less verb and the readiness
coupling described there; it has neither `--no-wait` nor `--show-links`, so the
two cases about those flags do not arise. `wish` adds one of its own: a query
that matched nothing is an ordinary outcome rather than an error, so the
selection is never reached and the empty result comes back as it always did. A
selection that keeps nothing over a target that DID resolve is refused, because
"the wish matched nothing" and "your projection kept nothing" are different
facts.

`--filter` is jq-inspired rather than a full jq interpreter. It applies only to
arrays and accepts value paths (`.status`, `.author.name`, `.["display-name"]`,
`.tags[-1]`), JSON literals, `==`, `!=`, `<`, `<=`, `>`, `>=`, `and`, `or`,
`not`, and parentheses. Like jq, only `false` and `null` are falsey, so a
missing path simply does not match. A stored `undefined` is treated like a
missing value and is also falsey. Filtering happens before schema projection.

Two flags project, one per input language:

- `--select` takes a comma-separated field list such as `id,title,author.name`,
  in which a segment ending in `@` asks for an address rather than contents;
- `--schema` takes an inline JSON Schema object or `@path/to/schema.json`, and
  also accepts the same field list `--select` takes.

A command that names both has not said which shape it wants, and is refused
before the read or the call.

For an array result, the field list describes each item. An inline/file JSON
Schema describes the complete returned value, so a schema combined with
`--filter` must have an array root. Object `properties` are an allowlist by
default; use `"additionalProperties": true` to retain unspecified properties.
Projection schemas support structural `properties`, `items`, and scalar leaf
schemas. A position that names an object keyword (`properties`,
`additionalProperties`, `required`) projects an object and one that names
`items` projects an array, at every level of nesting and whether or not it also
states `type` — `{"properties":{"topic":{"properties":{"title":true}}}}` returns
`topic.title`. Neither `true` nor `{}` names a container, and both keep
everything at the position they sit at. A scalar leaf whose declared type does
not match the stored value is omitted by the runtime rather than reported as an
error, at any position; prefer `true` leaves unless that type filtering is
intentional. Schema combinators and references are rejected in caller-supplied
projection schemas. Concise dotted paths follow the declared source schema
through nested arrays, so `comments.body` selects `body` from every comment
without retaining comment siblings. The projection preserves source-declared
nullable items and properties, including `type` arrays and `anyOf` unions. When
the source schema does not identify a nested container, the concise form applies
the same field mask across arrays encountered in the value so siblings still
cannot leak; use an explicit JSON Schema when the output schema itself must be
fixed. If a present source value cannot materialize the transform, the command
exits nonzero and states that the failure is not JSON `null`. An absent optional
source remains the ordinary successful `null` CLI response, as does a valid
projected null.

**A field list names positions of the source, so the source's schema decides
whether a name can be there at all.** A position states its vocabulary by
carrying a `properties` map, so one declaring no fields (`properties: {}`)
refuses every name while a position with no map declares nothing and refuses
none. A path the schema proves nothing can appear at is refused before the read,
naming the position, the vocabulary that position declares, and — where the
vocabulary holds a name close enough — the one the path is a typo of. Three
shapes are proven: a field a position neither declares nor admits, a field named
below a scalar, and a field named below a verb, which dispatches rather than
holding a value. A field that is merely absent is a different fact and still
returns nothing at exit 0 — an optional field nobody has written, an interface
an item does not implement, a link that has not synced. The refusal therefore
fires only where the schema settles the question, and a position it does not
settle reads as it always did: an open `additionalProperties`, a
`patternProperties` map that names a pattern, a disjunction, an untyped
position, a position that only may hold an array (untyped beside an `items`, or
typed as both an array and an object), a tuple-shaped array, whose `prefixItems`
give its elements no one vocabulary, a reference site that declares fields of
its own, and a name several `allOf` members declare. A reference that does not
resolve is passed over as well, and what the caller then reads is the read's own
report of the reference rather than anything about the field. A JSON `--schema`
states a shape of its own rather than naming the source's fields and is not held
to the source's vocabulary, which is the spelling for reading a position the
source does not declare.

Both transforms run as a short-lived computed pattern in the caller's session.
When the declared source schema fixes the root container shape, the pattern
constructs its first storage read from the union of predicate-observed and
projected paths. Structurally declared properties, including local `$ref` item
schemas, are pruned to that union: predicate-only fields can decide membership
without appearing in the result, and omitted linked subgraphs are not hydrated.
A schemaless source first loads its stored root without following children; an
object or array establishes its projection shape directly. Root links and
instances need materialization, as do ambiguous schema unions, whose schema can
transform the stored value. Ambiguous source-schema compositions remain intact
and can retain a wider selector. The runtime's list filter/map builtins
therefore handle CFC exactly as authored pattern expressions do: predicate
observations label array membership, projection reads propagate labels, and
filtered elements retain their source links. Projection map/lift nodes construct
the requested shape from a source-schema-selected read rather than returning a
widening identity alias. Nested non-stream Cell handles are materialized before
the predicate/projection JavaScript runs; stream handles remain capabilities.
The source cell's schema remains authoritative for Common Fabric metadata. A
caller cannot introduce or override `ifc`, `asCell`, `scope`, or `default`
through `--schema`.

A selection only reads its source. What it writes are cells of its own: an
argument linking to the source, and results holding a copy of what it read. The
schemas on those cells are derived from the source's, and they keep the part of
`ifc` that restricts a reader — `confidentiality`, and the `observes` class
beside it — so a selected value stays under the label of the field it came from.
They leave out the keys that bind or vouch for the writer of the source field:
`writeAuthorizedBy`, `writePolicyAnyOf`, `uiContract`, `ownerPrincipal`,
`requiredIntegrity`, `maxConfidentiality`, `integrity`, `addIntegrity`,
`exactCopyOf`, `projection`, `collection` and `flowPrecisionClaim`. A position
the source schema writes as a reference to a content-addressed schema document
is read through that document, so a claim the document states is left out the
same way. Where the reading process does not hold that document, the reference
is kept as written, and a write claim inside it refuses the read rather than
being dropped. The selection is not that writer, so selecting a field that only
its owner's handler may write, as every owner-protected field of a profile is,
is not refused on that account, and the copy asserts none of the integrity the
source's writer vouched for.

#### Which keywords a `--schema` projection may contain

**The reader constructs the schema it applies rather than forwarding the one a
caller typed**, keyword by keyword. Four things can happen to a keyword.

- **Honored** — `type`, `properties`, `items`, `additionalProperties`, `$link`.
  These drive the projection and are what the constructed schema is built from.
- **Consulted** — `required`, `minProperties`, `maxProperties`, `minItems`,
  `maxItems`, `uniqueItems`. Each names a container, so writing one at an
  untyped position says which container that position describes. The constraint
  itself goes no further: nothing a caller writes in one reaches the read.
  `{"required":["id"]}` therefore projects an object without requiring `id` of
  it, and `{"minItems":2}` projects an array without imposing a length.
- **Tolerated** — the annotation keywords, `title`, `description`, `examples`,
  `deprecated`, `tags`, `tier`, `$id`, `$schema`, `$comment`. Accepted, and a
  read through a projection carrying one returns what the same projection
  returns without it.
- **Refused** — everything else, by name and with the position it sat at, plus
  the keyword it is nearest to. A misspelled `properties` is refused rather than
  silently returning the whole object or nothing at all.

The `required` a projected read applies comes from the **source** schema rather
than from the caller, restricted to the projected properties whose narrowing
cannot reject the property itself: a property the caller narrows to a scalar
type the value does not match drops out, and so does an array whose `items` the
caller narrows the same way, because one rejected element rejects the array
holding it. A narrowed position is then simply omitted from what comes back
instead of emptying the read around it.

A property the caller projects as a container keeps its derived `required` only
where the source declares that container and nothing else. `{"type":"array"}`
qualifies; `{"type":["array","string"]}` does not, nor does an `anyOf` whose
branches disagree, nor an undeclared position, nor an `allOf` — each of those
can hold something a container projection rejects, and the whole point of
deriving the key this way is that a rejected position is omitted rather than
emptying the object holding it.

A source that spells its shape as `{"$ref": "#/$defs/Thing"}` is followed to
what it names, at the document root and at any depth below it, so a named
interface carries the same `required` an inline one does. A reference that does
not resolve, or one that closes a circle, proves nothing and derives nothing —
the conservative direction, since the cost of declining is a key that would have
survived and the cost of guessing is the whole read.

#### Asking for an address instead of contents

A projection marks a position to get that position's address rather than what is
behind it. A JSON `--schema` marks with `"$link": true`:

```bash
cf cell get --cell ID notes --schema '{"type":"array","items":{"$link":true}}'
```

```json
[{ "$link": "/of:fid1:…" }]
```

The address is one string in the fabric's reference syntax —
`//<space>/<piece>[#member][@qualifier…][/path]` or its space-relative form
`/<piece>[#member][@qualifier…][/path]` — which is exactly what `cf piece call`
and `cf cell get` take in the positional they read a target from, scheme
included, so an address emitted by one command composes into the next unchanged,
without being reassembled. A different or unknown reader space requires the
`//did:key:…/` prefix. Scope follows the piece as `@space`, `@user`, or
`@session` unless the supplied context already implies it, and the path follows
as ordinary segments. An address emitted without a reader context carries both
space and scope explicitly. No schema is inlined and no write-redirect flag
rides along.

**Every address this CLI publishes is that one string** — a `$link` marker's
value, a `--select` suffix's, a `--show-links` entry's, and the Invocation
JSON's `receipt`. A caller that reaches into an address for an `id`, a `space`,
or a `scope` reads the string whole instead, and passes it on whole. The failure
mode is quiet: these values usually arrive inside an `unknown` or a `JSONValue`,
so code that indexes them merges cleanly, type-checks, and then reads
`undefined` at runtime against a real fabric.

The address names the deepest stored link crossed on the way to the marked
position, plus the segments that remain below that link. Marking `title` under
each element of a `notes` array whose entries are links returns the note's own
id followed by `/title`, not the board's id followed by `/notes/0/title`: a link
is a durable identity, while a position in a containing document is a slot, and
reordering the collection above it leaves the same path naming a different
value. Where the stored link carries a path of its own, that path comes first
and the segments below it follow — a link to `{"path":["content"]}` marked at
`title` renders `/content/title`. Where nothing is linked on the way, the value
lives in the source document itself and the address is its position there.

The marker sits beside a projection when both are wanted —
`{"$link":true,"type":"object","properties":{"title":true}}` returns the address
and the title — and replaces the contents when it is alone. It is accepted
anywhere `properties` is, except under `additionalProperties`, whose membership
the stored value rather than the selection decides.

A field list marks with a trailing `@`, which is that same marker at the
position the segment names:

```bash
cf cell get --cell ID --select 'topic@,topic.title'
```

```json
{ "topic": { "$link": "/of:fid1:…", "title": "First note" } }
```

The two paths union into the one position, and `topic@.title` says the same
thing in one path. `@` is special only as the final character of a segment:
`user@home` names a field, and `\@` writes a literal `@` where a trailing one
would otherwise mark, so `a\@` names the field `a@`. Naming a position both
ways, `topic,topic@`, returns the address beside the whole contents.

A field list applies to each element wherever it crosses an array, and an
address is one of the things it applies. Where the marked position holds an
array the answer is one address per element, so `notes@` is the concise spelling
of `{"type":"array","items":{"$link":true}}`:

```bash
cf cell get --cell ID --select 'notes@'
```

```json
{ "notes": [{ "$link": "/of:fid1:…" }] }
```

Those element documents are what a caller cannot work out for themselves; the
array position's own address is only the source address plus the path they just
typed. Where the marked position holds anything else, `topic@` among them, the
address is that position's own. Marking below an array — `notes.title@` — is
element-wise for the same reason, and answers with each note's own id followed
by `/title`.

A marked position that holds a link to a single piece — `inbox.piece@` — is one
of those: the address printed is the position's own (`/of:…/inbox/piece`), not
the address of the piece the link points at. That address is what
`cf piece call` takes to reach the linked piece, since it follows the link
stored at the path it is given; see
[Calling the piece a path links to](#calling-the-piece-a-path-links-to).

A path that is only `@` names the position the read is already at, which no
field path reaches because it sits above every field:

```bash
cf cell get --cell ID topic --select '@,title'
```

```json
{ "$link": "/of:fid1:…", "title": "First note" }
```

It composes exactly as a suffix one level down does: `@` alone replaces the
contents with the address, `@` beside a field path returns both in the one
result, and a source that holds an array answers with one address per element. A
leading `@` followed by anything else is an `@file`, which `--schema` reads and
`--select` does not, so `--select '@fields.json'` is refused and pointed there.

A marked position is never fetched: it contributes a rejecting selector to the
same path union the projection builds, and the address is composed from links
already stored in the documents the read visited rather than by following one. A
marked collection therefore costs one document read rather than one per element.
Neither spelling can be combined with `--filter`: the elements a predicate keeps
no longer say which positions they came from, and an address names a position.

#### What a selection means for a call

A selection over a schemaless handler receipt starts by loading the receipt
without following its children. If it holds an object or array, the CLI selects
from that container directly. An address-only selection can therefore return a
stored child link without loading the child. The verb's declared result remains
available for cycle bounding; it does not replace the selection's source schema.

A selection that names fields beside an address loads no more than it names. A
source with no schema of its own is read through the positions the selection
selects, with no claim about the shape at any of them: a named field is loaded
with what it links to, and every other child is left unloaded. What a read loads
is what the runtime's session goes on watching, and a serving runtime keeps
current every value a session watches, so a process that makes many calls keeps
only what their selections named.

Root links, instances, scalars, and receipts read through an explicit schema are
materialized before selection. A root link can resolve to an absent value, so
its stored existence alone does not establish a result. Tool calls also
materialize their result before selection.

A shaped readback uses the same shared read step as `cf cell get`. Its
`Cell.pull()` calls drive transitive computation and linked-document loads
through the runtime scheduler and its manager-wide convergence pool, so work
already active in that runtime can still share the wait. Declared object keys
are then ordered locally from the projection before rendering, and the keys an
open projection retains beyond its declaration follow them in the value's own
order; that step starts no graph or storage work. When isolating the read
matters, shape the collect instead. Call plain (or `--no-wait`), then collect
from the receipt with `cf cell get --cell <receipt id> --select …`.

Selections also follow these rules:

- **A value-less verb still reports nothing.** Its receipt is the empty witness,
  and the Invocation JSON omits `result` to say so. A selection is about a
  value, so with none there the step never runs and `result` stays absent — it
  does not become `{}`, and it is not an error. A selection that keeps nothing
  from a result that _does_ exist is a different fact, and it is refused rather
  than reported as an absent result.
- **`--no-wait` refuses all three flags.** That mode exits once the commit is
  acknowledged — the handling's commit, or under server execution the event
  append the server then handles — and skips the receipt readback, so there is
  no result to shape. The refusal names the flags that need the readback,
  alongside `--show-links` for the same reason. What it still returns is the
  envelope's `receipt` — the address of the cell holding the outcome, known at
  commit — so the shaping flags apply to the `cf cell get` that collects it.
- **`--show-links` composes with a projection, not with `--filter`.** Links are
  collected after the selection, over exactly the value the caller is holding: a
  projection leaves every surviving path where it was, so each address still
  names the position it annotates, and a path the projection dropped simply gets
  no entry. A predicate does not — the elements it keeps land at positions that
  are no longer the ones they came from — so `--filter --show-links` is refused,
  the same refusal a `$link` marker meets for the same reason.

#### A result that points back at itself

A verb returning the piece it created hands back a value that can be reached
from inside itself, whenever that piece carries a back-reference — `parent`
beside `children`, the shape
[self-reference](../../docs/common/concepts/self-reference.md) documents. A
circle has no JSON rendering at all, so a readback that follows one has nothing
to write.

Where the caller named no shape, `cf` derives one from the verb's declared
result. The declaration is the boundary the author drew: the position where the
declared type re-enters itself is the position that closes the circle, so that
position renders its address and everything else reads as it always did.

```json
{
  "item": {
    "title": "Rotate signing key",
    "status": "open",
    "children": [],
    "parent": { "$link": "/of:fid1:…/parent" }
  }
}
```

A verb can also declare a result far narrower than the value behind it — a
compact row over the piece it hands back, which is how an author keeps a create
from expanding that piece's prose and every sibling it references. The circle a
readback of that piece closes is then at a position the declaration does not
name at all, and the declaration re-enters nowhere, so there is no address to
render anywhere in it. The bound for that one is the declared shape itself:
every object position the declaration closes is held to the fields it declares,
and the row comes back. A position the declaration leaves open — an index
signature beside its named members — still reads every key stored at it, because
those keys are declared too.

```json
{ "topic": { "title": "Rotate signing key", "createdAt": 1756400000000 } }
```

Three things follow:

- **It is the same `$link` a caller writes by hand.** The derived bound composes
  its addresses through the same walk the selection step above composes a
  written `$link` with, so `--schema` over the same position produces the same
  address.
- **A caller's own shape wins wherever it renders.** `--filter`, `--select` and
  `--schema` are applied to the receipt first, and a projection that narrows
  past the circle — `--select item.title` — is answered exactly as written, with
  nothing derived added to it. A projection that names the re-entering subtree
  whole — `--select item` — keeps the circle it selected and is bounded on the
  way out, but the bound is a cut into what was selected rather than a shape
  that replaces it: the closing position renders its address, and no position
  the caller did not name comes back beside it. A position they asked for the
  address of — `--select 'item@,item.parent'` — is still answered with that
  address, which was their whole answer there and is not a field of what sits
  behind it. `--select item.parent` names the closing position itself, and is
  answered with that one address alone.
- **Nothing else pays for it.** A result that renders is written out exactly as
  it was read, and the compiled pattern a declared result is matched through is
  loaded only where a readback cannot render. The bound itself is a cut into the
  value already in hand — no pattern graph and no transaction — leaving the
  address walk a written `$link` is composed through as the only work beside it.

Where nothing bounds the circle — the verb declares no result, the declaration
it made describes no less than the value does, or a `--filter` is in play — the
call reports the position the circle closes at, states that the handling
committed, and names the receipt to collect the outcome from. It exits nonzero:
the outcome could not be rendered. The write still landed, which is the property
the message leads with.

A `--filter` is the case with no bound to reach for rather than one that failed:
the predicate hands back the elements themselves, which no longer say which
positions they came from, and a bound is written in addresses, which name
positions — the refusal `--filter --show-links` earns above, for the same
reason. Narrowing past the circle with a projection beside the predicate —
`--filter '.status == "open"' --select title` — renders.

## Built Binary

`deno task build-binaries cf` compiles the CLI to `dist/cf` — fully
cwd-independent, with no Deno startup noise and roughly half the per-invocation
cost. (`--cli-only` is a legacy alias for the same thing.)

It exists for release: on a push to `main`, the `build-cf` job builds it and
`attest-binaries` signs and publishes it. CI's lanes run `bin/cf` from source
rather than the binary, and the `binaries` suite compiles it as a test that it
still compiles.

On a push to `main`, nothing edits the source between building the binary and
shipping it, so the binary shipped cannot be stale. That does not hold for a
working tree you are editing, and there is no invalidation story to catch it —
see "Why not `dist/cf`" under Installing `cf` on PATH. Locally, use `bin/cf` or
`deno task cf`. If you do build it, rebuild after every `git pull`: a stale
binary rejects newer flags and can hit wire-protocol skew against an updated
server.

## Launcher Contract

`runtime/cli/launcher.ts` is the stable Deno launcher for consumers that need to
run the Common Fabric CLI from another repo or from a sandbox. It keeps the
selected Labs checkout as the source of truth while making the child CLI process
use an explicit Deno config/import map.

The launcher itself intentionally uses only Deno built-ins so callers can invoke
it before the Labs import map is active.

Launcher options are parsed before the first non-launcher argument or `--`. Use
`--` when a `cf` argument has the same name as a launcher option:

```bash
deno task cf -- --config piece-config.json
```

Launcher `--config` is the child Deno config/import map used to start the CLI.
It is not a `cf` command or pattern config.

The child CLI working directory defaults to `INIT_CWD` when present, otherwise
the launcher's current directory. This preserves `deno task cf` behavior from a
caller directory. Direct sandbox or wrapper callers should pass `--cwd` when
they need to ignore a stale inherited `INIT_CWD`.

The child CLI process inherits the parent environment unchanged, so
caller-provided `CF_API_URL`, `CF_IDENTITY`, experimental flags, and
CFC/sandbox-related environment variables continue to flow through.

From the Labs checkout:

```bash
deno task cf --help
deno task cf check runtime/cli/fixtures/pattern.tsx --no-run
```

From a repository checked out beside labs:

```bash
deno run --allow-run --allow-env --allow-read ../labs/runtime/cli/launcher.ts \
  -- check pattern/main.tsx --no-run
```

From a vendored consumer such as Loom:

```bash
deno run --allow-run --allow-env --allow-read vendor/labs/runtime/cli/launcher.ts \
  --labs-root vendor/labs \
  --config deno.jsonc \
  -- check .ops/patterns/example.tsx --no-run
```

Use `--launcher-help` for launcher-specific help. Normal CLI flags such as
`--help` are passed through to `cf`.

## Keeping, sharing and publishing in the pattern index

The pattern index is where a person's patterns are kept while they work on them,
and where shared and published patterns are found. `cf index` holds the
membership commands and `cf pattern` the rest: `cf index join` once, after which
each deploy of the person's own pattern is kept as a private version
(`cf pattern history`, `cf pattern rollback`); `cf pattern share` shares one
anonymously, `cf pattern publish` under the person's name, and `cf pattern ls`
(also `cf pattern mine`) says where shared ones stand. Every call to the index
signs with the identity (`--identity` or `CF_IDENTITY`), except the invite
redemption in `cf index join`, which the index-only root key it creates signs
(see "Joining"). All of them talk to the index `--pattern-index-url` or
`CF_PATTERN_INDEX_URL` names, the deployment's by default.

### Joining

The index admits people by invite. `cf index join` reads the invite link from
stdin, which keeps the secret code in its fragment out of shell history and
transcripts, or takes it as an argument. It makes a key for the index alone,
redeems the invite with it so it becomes the root of the person's membership,
and has that root delegate `/index` to the `cf` identity. The person's own
identity never becomes their index root, so nothing the index learns links to
their spaces or profile. The root key and the chains it issued are kept under
`$XDG_STATE_HOME/commonfabric/pattern-index/<host>/` (or `~/.local/state/…`, or
`CF_PATTERN_INDEX_HOME`), private to the user; that directory is the person's
standing on the index and is worth backing up. Joining again redeems nothing,
and a join whose redemption landed without its answer arriving is completed by
running it again.

A link to a signing key holds for at most 90 days, so every index call from `cf`
renews it from the kept root when it has under a week left. Other keys act for
the same person through chains the root issues:

- `cf delegation issue --index --to <did> --out <file>` writes the chain another
  key presents: a Loom instance key, or a second machine, which then runs
  `cf index join --chain <file>` instead of redeeming a second invite. A chain
  adopted this way is not renewed where the root is not kept; the root's machine
  issues a new one before it lapses.
- `cf delegation issue --index-root --to <did> --out <file>` writes the
  single-use delegation that moves the membership to a new root key, which
  presents it with `cf index move-root <file>`. Chains from the old root stop
  working.

`cf index sharing` shows the person's give-to-get setting, the same one their
loom's settings change, and `cf index sharing on|off` and `--self-built on|off`
change it. On, which is the default, their patterns are shared anonymously once
they have used them in their loom for a day with no newer version and they pass
the privacy check, and they see what others share; off, nothing of theirs is
shared on its own (what they shared with `cf pattern share` stays shared until
`cf pattern unshare`), and search and listings show them only patterns published
under a name, though a shared pattern opened by its id, as an import or
`--from-index` does, still works. `--self-built` says whether that covers the
patterns they build themselves in `cf` and Claude Code.

`cf index whoami` says which member the index sees the identity as, and how many
keys of its own it has (`keys` in `--json`, absent from an index that does not
count them): its root, a linked key for each further key the person enrolled by
signing in on the index's enroll page, and any legacy keys. A linked key signs
only for itself and always acts as `user`. An admin admits a key without an
invite with `cf index admit <did>`. An admin can also make an admitter, with
`cf index admit --role admitter <did>`. The index lets an admitter only admit
keys as users, remove the members it admitted, ask who it is, and move its root.
It is the role for a service that admits people.

Anyone may sign in on the enroll page. An address in the index's own domain
enrolls its keys at once; any other enrolls them only once an admin allows it.
One nobody has decided on waits in a queue with the keys it presented.
`cf index email-queue` lists the queue (`--status allowed` or
`--status rejected` lists the decisions instead). An admin lets an address in
with `cf index allow-email`, which enrolls the keys it was waiting with so the
person has nothing more to do, and turns one away with `cf index reject-email`;
both take the address. An address can be allowed before its person signs in. All
three are for admins.

### Private versions

On an index that keeps versions, each `cf piece new <file>` and
`cf piece setsrc` of a pattern the person owns is kept as a version only they
can read, once the deploy commits, and the deploy prints one line saying which
version it is (`piece new --json` carries it as `version`, whose `status` is
`recorded`, `unchanged`, `not-joined`, `skipped` or `failed`). A deploy whose
source the newest version already has keeps no new one and says so
(`unchanged`). An index from before private versions is sent nothing, and the
deploy prints no version line (`--json` reports `skipped`). A version holds the
source as deployed, personal details included, so it is kept where only its
owner can read it, and admins cannot see it. The versions of one entry file form
its lineage, which the index finds by a slot `cf` computes. In a git checkout
with an `origin` remote the slot is a hash of the remote and the file's path in
the repository, so every worktree and clone continues one lineage. Elsewhere it
is the absolute path keyed with a secret kept in this machine's index store, so
the index cannot confirm a guessed path; moving such a file starts a new
lineage. A deploy from the index (`--from-index`), a `setsrc --origin` deploy (a
system or repository pattern), and a file fetched from someone else's pattern
and deployed unchanged keep no version; an edited one is kept as the person's
remix of it. When this machine never joined an index, a deploy makes no index
call and says so once. The index write never changes a deploy's outcome: a
failure is reported in one line and the deploy's exit status stands.

`--no-index-version` on `piece new <file>` and `piece setsrc` keeps no version
of that deploy and makes no index call to record one, so a deploy in a tight
edit loop never waits on the index (`--json` reports `skipped`). A
`--from-index` deploy still reads the index for its source, and keeps no version
either way.

A version holds every file the pattern reads with `dataFile()`, and the deploy's
line says how many. One whose data files include anything but the files an
interface is written in (`.html`, `.htm`, `.js`, `.mjs`, `.css`) and media
assets (images, fonts, sounds) may hold the person's own data, so the index is
asked to keep it private: the sharing setting never shares it, and the deploy's
line names the first three such files and counts the rest (`--json` lists them
all). The same holds for a checkpoint, for a rollback to such a version, and for
the versions `cf pattern share` keeps. `cf pattern share` runs the privacy check
over every file of such a version, data files included, and shares it. The rule
goes by a file's extension: it does not read an interface file or an image for
what it holds, and it does not see data written into the pattern's source, which
`--keep-private` is for.

`--keep-private` on `piece new <file>` and `piece setsrc` keeps the version of
that deploy private in the same way, whatever its files, for a pattern whose
source holds something its author would not share. It does not go with
`--no-index-version`, `setsrc --origin` or `new --from-index`, none of which
keeps a version.

`--version-entry <path>` on `piece new` and `piece setsrc` keeps the version in
the lineage of `<path>` rather than of the file deployed, for a deploy of a copy
of it (a snapshot in a temporary directory), so the copy continues the
original's history.

An agent deploying a pattern it wrote for the person (a service building one for
their piece) says so with `--version-origin agent` on `piece new <file>` or
`piece setsrc`: the version is kept as agent work, so the person's sharing
setting treats it as one, in the history of the piece it is deployed to rather
than of the file, which for such a deploy is a staged copy. Its description and
hashtags come from the doc comment of the program the deploy committed, not from
the staged entry, which may be gone by the time the version is recorded.
`--version-description <text>` says what the version does, in place of that doc
comment's description (its hashtags stay). `--built-from <patternId>` names the
index pattern the source was built from, as `piece getsrc` notes it for a file
it writes: someone else's is credited as the remix's origin on the history's
first version, and that pattern deployed unchanged keeps no version. None of
them goes with `--no-index-version`, `setsrc --origin` or `new --from-index`
(none of which keeps a version), and `--version-origin` does not go with
`--version-entry`.

`cf pattern checkpoint <entry> --cell <piece>` keeps what a piece runs now as a
private version of the entry's lineage, without deploying: the pattern the piece
points at, with its source, so it is exactly what was deployed. It is shared as
a deployed version is: by `cf pattern share`, or by the sharing setting once it
settles. It pairs with `--no-index-version` deploys, keeping one when a change
is done, and exits 1 with the reason when no version was kept. A checkpoint of a
source the newest version already has keeps no new one, says so, and exits 0. It
refuses an entry file whose contents are not what the piece runs (another file,
or this one edited since its deploy). A piece following an origin keeps no
version, as a deploy of it does not.

A deploy never shares a version by itself: drafts land many times an hour. The
index shares a version once it settles, when its owner has used it in a loom for
a day with no newer version and it passes the privacy check, and only while
their sharing setting (kept by the index; `cf index sharing` and Loom's settings
change it) covers what they build; the deploy's line says so, and `--json`
carries it as `version.autoShare: "when_used"`. `cf pattern share` shares one at
once. The index write follows the deploy's commit and never changes its outcome,
but the command waits for it before exiting.

`cf pattern history` lists the person's lineages; `cf pattern history <entry>`
lists one entry's versions, newest first, and where each stands.
`cf pattern rollback <entry> <version>` writes an earlier version's files over
the entry's, then makes it the newest version in the index. It refuses when a
file it would write over holds something no version keeps, since nothing could
bring that back, unless `--force`, and it never writes outside the pattern's
directory. Naming the current version with `--force` writes its files back
without a new version. Running pieces keep the source they have until the next
`cf piece setsrc`.

`cf pattern delete <entry> <version>` deletes one kept version from the index
for good, and `cf pattern delete <entry> --all` every version of the pattern; it
takes exactly one of the two, and with neither it deletes nothing.
`--lineage <lineageId>` names the pattern in place of the entry file, by the id
`cf pattern history --json` lists, for a pattern with no file on this machine,
such as one an agent made. It asks for no confirmation. The files on disk and
running pieces are left as they are, and deploys go on keeping versions as
before. The command says what the deletion leaves: a version that was already
shared stays readable by anyone holding its id, a share still being checked is
dropped, and when the newest version is the one deleted, the one before it is
the newest again and the sharing setting covers it.

### Sharing

`cf pattern share <entry file>` compiles the pattern as `cf piece new` does,
against the same fabric (`--api-url`, `--space`), so that the id it shares under
is the one a deploy computes; `--test`, `--datafile`, `--main-export` and
`--root` package it the same way and must match how the piece was deployed. The
description is the first paragraph of the entry's doc comment, which may follow
`//` lines and imports, and the tags are its `@hashtags` and `@keywords` lines;
`--description`, `--hashtags` and `--keywords` override them. An identity that
is no member is refused before anything compiles. What it shares is a version of
the entry's lineage. Others who share see it under a pseudonym of that lineage
alone, never linked to the person's other lineages, beside a coarse tier of how
much their other shared work is used.

Before sharing, it asks the index's own privacy question locally: it fetches the
prompt the index's privacy check runs and sends it, with the pattern, to the
fabric toolshed's LLM. When the answer is that the pattern would reveal
something identifying, it asks for a generalized version, with specific values
lifted into arguments and fields renamed away from personal names, at most
twice, recompiling and checking each. A rewrite may change only the files the
findings name. A rewrite that passes is written over those files only when git
tracks each one, it has no uncommitted edits, it is not a symbolic link, and it
has not changed since it was read (`--allow-dirty` waives the git checks), or,
outside git or over uncommitted edits, once the source as it stood is kept as a
private version, which `cf pattern rollback` restores. The command then names
the kinds of change and the files, never a value, and says how to take it back.
When a rewrite passes but cannot be written, nothing is shared and the command
exits 1, saying what to do. When no rewrite passes, the pattern is shared as it
is, with the findings shown. The index's own check then holds it unlisted until
they are fixed: it is in no one else's search or listing, and only its author
and admins see it listed, though anyone given its id can still open it, as with
any unlisted pattern. When the LLM call fails, the local check is skipped with
one line saying so; the index checks every listing request either way.
`--skip-local-check` skips it on purpose.

A share names the id last shared from the same entry file on this machine as its
predecessor (`priorPatternId`), so the new version keeps the old one's standing.
A file `cf piece getsrc` wrote from a piece that `cf piece new --from-index`
created is published as a remix of that pattern (`remixedFrom`), or as a new
version of it when it was the caller's own; `--remixed-from` names the source
where `cf` has no record. `--standalone` offers the pattern to a person choosing
what to place, on its own at the top of a loom; `--part` offers it only as a
part other patterns build from. With neither, the index decides: a new version
keeps its predecessor's answer, a remix its source's, and any other first
version stands alone when its entry file is `main.tsx`. A pattern with a
required input and no default is a part whatever was asked, and the command
names that input. Sharing then shares that version on **beta**: once the index's
check passes it becomes the lineage's next numbered shared version (1, 2, 3…),
which anyone with its link can open, and nobody finds in search or a listing.
Source unchanged since the version already shared makes no new version, and the
command says `Already shared`. Past the index's daily limit it says when the
limit resets, and running the same command then shares it again. The next step
it prints is deploying the pattern with `cf piece new --from-index <id>`, or
opening it in a loom with `/deploy index:<id>`. Once stable, a listed pattern
moves from Unvetted to Main once its author opens it in a loom.

`cf pattern stable <entry>` makes the newest shared version **stable**: what
search, listings and a plain link give. It passed the check when it was shared,
so no new source is exposed; only who can find it changes. A share still being
checked is made stable instead, so it is findable once it passes and an older
number never becomes stable by being the newest so far. Both channels only move
forward: to go back, roll back, share again (a new number), then make that
stable. `cf pattern history` shows each version's shared number and channel.

`cf pattern link <entry>` prints a link that names the pattern by its lineage's
pseudonym, which shows the person's name only on a lineage published under it:
`<pseudonym>` for stable (beta when nothing is stable yet), `--beta` for
`<pseudonym>@beta`, and `--number <n>` for `<pseudonym>@<n>`, exactly version n,
which never changes. It checks the link with the index first, so it never prints
one that opens nothing.

`cf piece new --from-link <link>` makes a piece from what a link names now: it
asks the index which shared version that is, then deploys it and remembers where
it came from exactly as `--from-index` does with that version's id.

`cf pattern unshare <entry>` takes the pattern out of others' searches and
listings and shares no later version until `cf pattern share` runs again. A
version already shared stays readable by its id, so imports of it keep working.

### Publishing under a name

`cf pattern publish <entry file>` shares the pattern as `cf pattern share` does,
but on stable, since a published pattern is meant to be found, then names the
person as its author under one of their Common Fabric profiles
(`--profile <space>`, the one `#profile` answers with by default). Only that
lineage is named; the person's other lineages stay anonymous and are not linked
to it. Without `--as "<the profile's name>"` it prints one line saying the name
will be shown to every member and cannot be unseen, and names nothing: repeating
the name is how an agent shows it asked the person. The index takes the profile
only with proof that it is the person's: the delegation the profile space issued
to their identity, which Home records. A profile made before profiles owned
themselves has none and cannot be published under yet. Everything that can
refuse the naming is checked before anything is shared; a naming the index
refuses afterwards leaves the pattern shared, says so, and exits 1.
`cf pattern unpublish <entry>` stops showing the name from then on; the lineage
stays shared under its pseudonym.

### Where patterns stand

`cf pattern ls` lists the caller's patterns, one row per lineage (a pattern and
its later versions): whether the newest version is being checked, held (with the
findings to fix and the command that republishes it), in error waiting for an
admin re-run, or listed, and then its bucket, its use counts, and what moves it
on.

## JSON command contract

An invocation that contains `--json` reserves stdout for JSON. Status text and
errors go to stderr. If a command does not support `--json`, it rejects the
option without printing command help to stdout. Static `--help` and `--json`
cannot be combined. Callable schema help is the exception because it is JSON:
use `cf exec <mounted-file> --help --json` or
`cf piece call ... <callable> --help --json`.

The supported output switches are:

- `cf space ... --json` serializes the clone manifest, verify result, or
  fingerprint; `cf space reset --json` also names the other spaces' stores and
  the cell-derived databases it removed, in separate fields. `cf space verify`
  and `cf space reset` exit nonzero when the clone does not match its baseline,
  so a rehearsal script can gate on them; the printed report, not usage help, is
  the output in that case. The procedure these commands serve is
  `docs/development/space-clone-rehearsal.md`.
- `cf inspect ... --json` serializes an inspector result. `inspect html` does
  not have a JSON representation, so `html` and `--json` are mutually exclusive.
  `inspect graph --dot` and `--json` are also mutually exclusive.
- `cf piece ls`, `piece search`, `piece inspect`, `piece survey`,
  `piece repair`, `piece view`, and `piece render` use `--json` as an output
  switch. `piece survey` reserves stdout for the plan it emits (or, under
  `--json`, the full survey result); its tally and findings go to stderr.
  `piece repair` reserves stdout the same way — the emitted plan, or under
  `--json` the full report in the canonical FabricValue encoding — with its
  verdict tally and dry-run diff going to stderr. `piece retarget` and
  `piece rollback` reserve stdout for their report in every mode — a line per
  row as each settles, one canonical document under `--json`, or nothing beside
  `--out` — and start the pieces they write, so the runtime's console goes to
  stderr whether or not `--json` is on the line. `piece restore` reserves stdout
  for its revision listing, or the whole outcome as JSON under `--json`.
  `piece render --watch --json` writes only JSON render records to stdout; watch
  status goes to stderr. Rendering a piece without a UI fails instead of
  returning an empty successful JSON stream.
- `cf cell get` and `cf wish` always return JSON. Their `--json` options are
  accepted, documented no-ops for callers that select JSON explicitly.
- `cf delegation show --json` prints one row per delegation of each chain the
  file holds; `cf delegation issue --out <file> --json` reports the write as one
  object naming the file, the space, the audience, and the chain's length; with
  `--index` or `--index-root` the object names the command and the index root
  instead of a space, and the expiry.
- `cf index join --json` and `cf index move-root --json` print
  `{handle, role, root, signer, joined, storeDir, rootKeptHere}`, where
  `rootKeptHere` says whether backing up `storeDir` keeps the root key;
  `cf index whoami --json` prints the handle, the role and the signer.
- `cf pattern share --json` prints the share report. Its `outcome` is `shared`,
  with the id, the version, whether it was new, the listing request's outcome
  and the next step, or `blocked`, with nothing shared and the next step. Both
  carry the local check's outcome: findings and changes by category and file,
  never a value. `cf pattern publish --json` prints the same report with a
  `named` line once the name is shown. `cf pattern ls --json` prints its rows,
  `cf pattern history --json` the versions (or, without an entry, the lineages),
  and `cf pattern rollback --json` what it restored and wrote.
- `cf check --json` compiles without evaluating and prints one object with a
  `files` array. Each entry has the input `path` and the compiled module bodies
  in `output`.

`cf check --json`, `--show-transformed`, and `--pattern-json` are three mutually
exclusive stdout modes. The command buffers all three modes until every input
succeeds. A failure therefore leaves stdout empty instead of mixing successful
output with later errors.

For `cf exec`, `--json` belongs after the mounted callable path. For
`cf piece call`, it belongs after the callable name. In both commands, it
selects complete JSON input — and in both, that is the opposite side of the
callable from where the read options go, which shape what comes back rather than
what goes in:

```bash
cf exec /tmp/cf/home/pieces/notes/result/search.tool --json '{"query":"milk"}'
printf '%s' '{"query":"milk"}' |
  cf exec /tmp/cf/home/pieces/notes/result/search.tool --json

cf piece call ... search --json '{"query":"milk"}'
printf '%s' '{"query":"milk"}' | cf piece call ... search --json
```

Bare `--json` reads stdin. An inline value immediately after it is parsed as the
complete input. `cf piece call` also accepts a single positional JSON value.
Schema-derived piece-call flags are written in the section the callable name
opened, for example `cf piece call ... search --query milk`, and
`--json-file <path>` stands in the same place. These rules keep the options
before the callable name for `cf piece call` itself and the arguments after the
name for the invoked callable.

On `cf piece call` and `cf exec`, which have a callable section, `--` closes the
section the callable name opened and opens the read step's, so the only words
that follow it are `--select`, `--schema` and `--filter`; anything else there is
refused with the line that puts it back in the section. `--help` is the
exception, and deliberately: written past the marker it still reaches the
callable and prints that verb's own page, since a caller wanting this command's
page writes it with no verb at all.

`cf cell get`, `cf cell set` and `cf wish` have no callable section, so a `--`
written on one of those is refused rather than read: the parser sets every word
after it aside, and the command would otherwise return a value the caller did
not ask for and exit zero. The refusal names the words that were set aside and
the line that works.

A few commands give `--` its conventional meaning instead: it ends the options,
and the one word after it is read as an argument even when it begins with `-`.
`cf id derive` and `cf id from-mnemonic` read the secret from the file named
there, and `cf space invite redeem`, `revoke` and `receipts` take the invitation
ID from it, as [Space invitations](#space-invitations) describes.

## Command visibility

A registered command appears in `cf --help` unless it is hidden, as
`cf completion complete` is: the completion scripts call it, and nobody types
it. The direct `fuse-daemon` and `fuse-supervisor` entry points are visible
because packaged launchers use them. Shell completion drops commands whose
description opens with `Internal:`, because those are spawned by `cf fuse` and
never typed at a prompt.

## Evaluating patterns from another tool

`cf init` writes a TypeScript environment an external tool can evaluate patterns
in: the configuration and type declarations an editor, a scratch checkout, or a
generated workspace needs to resolve `commonfabric` the way this repository
does. It reaches no space — everything it does is to the current directory,
where it writes three things:

- `.cf-types/`, holding the declarations for `commonfabric`, `turndown`,
  `cf-env` and the JSX runtime, one `index.d.ts` each.
- `.cf-docs/`, holding a copy of the top-level pattern documentation.
- `tsconfig.json` — **written whole, over whatever was already there.**

The configuration is generated from the runtime's own compiler options and is
not merged with the file it replaces, so a directory that is already a
TypeScript project loses its `compilerOptions`, its `include`, and everything
else it had, without a prompt and without a backup. A second run replaces the
generated one in turn, discarding any edit made to it. Run it in a directory
that exists for patterns, or in a copy.

## Installing `cf` on PATH

Interactively, the CLI has always been invoked as `deno task cf`. Shell
completion is the first thing that needs a `cf` on PATH on a developer machine:
the function it installs calls `cf completion complete` by name on every Tab, so
**completion does nothing at all without one** — including for
`deno task cf <TAB>`, which the same function services. Because a failing
completion is swallowed by design (it must never paste text into the command
line), a missing `cf` shows up as "completion doesn't work", not as an error.
`cf completion bash|zsh` therefore warns on stderr when it cannot find itself on
PATH.

(CI resolves `cf` by name too. `integration/integration.sh` runs `command cf`,
and the lane's `cf` capability puts the checkout's `bin/` directory at the front
of the PATH it hands the suite, so CI runs `bin/cf` from source as well. Local
runs of those same scripts can set `CF_CLI_INTEGRATION_USE_LOCAL` to run
`deno task cli` in place of `cf`.)

`bin/cf` is the install, with `bin/cfsh` beside it for the interactive shell.
Both run from source, so neither goes stale against the checkout. One route,
once per machine, mise or not:

```bash
deno task install-cf              # --dry-run to see what it would do
```

It is a real file in a directory on PATH, so every shell sees it: a login shell,
an agent's non-interactive one, `make`, an editor's task runner. The repo's
`mise.toml` pins Deno and declares no PATH entry, since a per-directory entry
reaches only shells whose mise hook ran for that directory and needs
`mise trust` in every new worktree. Where `cf` is not on PATH at all,
`deno task cf` runs the same CLI and needs nothing.

`install-cf` copies `bin/cf` and `bin/cfsh` to a directory already on your PATH
— refusing to guess if there isn't one, since installing somewhere unreachable
would reproduce the silent failure this exists to prevent. A copy rather than a
link, because the lookup below travels with the script: no particular checkout
has to survive for the install to keep working. `cfsh` carries no lookup of its
own — it forwards to `cf sh` and finds `cf` by name — so the copy needs nothing
rewritten on the way through. Re-run it to upgrade. It never edits your shell
rc; it prints the completion line for you to add.

It copies **this** checkout's `bin/cf` — the one whose task you invoked, which
may carry changes not yet on `main` — while baking the **primary** checkout in
as the outside-a-checkout default, so removing the worktree you installed from
does not strand it.

### Which checkout runs

Several checkouts coexisting is normal — worktrees, and a vendored labs inside
another repo (a supported, tested layout: see `test/launcher.test.ts`). So the
copy above does **not** pin `cf` to the checkout you installed it from. It
selects, in order:

1. **`$CF_LABS_ROOT`**, when set — the explicit override for when your cwd
   cannot say what you mean, such as working on a pattern under `/tmp`. A value
   that is not a checkout is an error, not a quiet fall-through. It chooses
   which CLI runs; it does not change your working directory.
2. **The nearest checkout walking up from `$PWD`.** A directory is tested as a
   checkout before it is tested as a host vendoring one at `vendor/labs`, so
   standing inside `<host>/vendor/labs` selects that labs rather than
   re-deriving it from the host.
3. **A default fixed at install time**, then **the checkout the script itself
   lives in** — for when you are not standing in one at all. An installed copy
   carries the default (`install-cf` points it at the primary checkout, since
   worktrees are removed routinely); the in-repo file and any symlink to it fall
   through to their own checkout. Both are ignored unless they are still real
   checkouts, so a stale default cannot silently send you somewhere that no
   longer exists. With none of them usable, `cf` says so and exits 2 rather than
   guessing.

`cf which` answers "which one would run?" — it prints the CLI path on stdout and
the reason on stderr, and is handled by the wrapper rather than forwarded, since
asking the CLI which CLI would run begs the question:

```bash
$ cf which
/path/to/checkout                                  # stdout
cf: entry /path/to/checkout/runtime/cli/mod.ts    # stderr
cf: selected by nearest checkout above the current directory

$ cf which 2>/dev/null    # just the checkout, for scripts
```

stdout is the checkout because that is the part that varies; the entry inside it
is always `runtime/cli/mod.ts`, which _is_ the CLI (it ends in
`if (import.meta.main)` and nothing outside `runtime/cli/` imports it as a
library).

Rule 2 is what lets one installed copy serve every checkout. The consequence
worth knowing: `cf` inside checkout B runs B's code even though you installed
the copy from A. That is the point, but it means a stack trace is the quickest
way to confirm which checkout answered.

### Why not `dist/cf`

The compiled binary is roughly twice as fast per invocation (~0.33s versus
~0.6s), which is tempting when every Tab press is a full CLI invocation. **Do
not put `dist` on your PATH anyway.** There is no invalidation story for it:
`tasks/build-binaries.ts` has no up-to-date check, nothing compares the binary
against its sources, and the whole mechanism is the "rebuild after every
`git pull`" instruction in the Built Binary section above. A stale `dist/cf`
rejects newer flags and can hit wire-protocol skew against an updated server —
see "FUSE mount wrapper mismatch" in `skills/cf/SKILL.md` for an instance of
this actually biting.

Nor is mtime a usable substitute: `revertWorkspace` restores `deno.jsonc` and
the compile-cache version module _after_ the binary is written, so `dist/cf` is
older than its own inputs the moment the build finishes.

A release is a different case: nothing edits the source between building the
binary and shipping it. That reasoning does not transfer to a working tree you
are actively editing.

## Shell completion

`cf completion <shell>` prints a completion script for bash or zsh. It requires
`cf` on PATH — see "Installing `cf` on PATH" above.

```bash
# zsh — eager form, in ~/.zshrc after compinit. Required for the `deno` binding
# described below; the fpath form does not activate it until `cf` completes once.
source <(cf completion zsh)

# zsh — fpath form. Completes `cf` itself; add the two lines under
# "deno task cf" below if you also want `deno task cf` to complete.
cf completion zsh > "${fpath[1]}/_cf"
autoload -U compinit && compinit

# bash
cf completion bash > /usr/local/etc/bash_completion.d/cf
# or, for the current shell only:
source <(cf completion bash)
```

Completion covers the command tree — subcommands, flags, and enumerated values
such as `--log-level` — plus live values read from the fabric:

| Slot                                                         | Completes to                                                  |
| ------------------------------------------------------------ | ------------------------------------------------------------- |
| `--cell`                                                     | the space's slugs, then its piece ids                         |
| `cf piece call <callable>`                                   | the piece's callables, annotated with the doc comment on each |
| `cf cell get`/`cf cell set <path>`                           | cell keys, one path segment at a time                         |
| `cf cell get --select`/`--schema`                            | field paths into the value, and their `@` form                |
| `piece set-slug <slug>`                                      | the space's slugs                                             |
| `piece link <source>/<target>`                               | `pieceId/path/to/field` endpoints                             |
| `--space`, a positional space                                | space DIDs of local memory-v2 stores                          |
| `inspect <entity>`, `inspect graph --root`                   | that space's entities, as `cf inspect entities` lists them    |
| `cf wish <target>`, `cf wish --scope`                        | the vocabulary `cf wish --help` enumerates                    |
| `--identity`, pattern arguments                              | `*.key` / `*.tsx` files, via the shell                        |
| `--datafile`, `--out`, `--output`, `space clone --from`      | any file, via the shell                                       |
| `--dir`, a source `--root`, `space clone --to`, a mountpoint | a directory, via the shell                                    |
| `--remote`                                                   | what `--api-url` takes, in the `--remote=<url>` spelling      |

A callable is annotated with what its author said it is for, falling back to its
kind where they wrote nothing. A wrapper or deprecated verb — the two
`cf piece verbs` holds back unless `--all` — is offered with its marks leading
that annotation, joined the way the listing joins them and both shown where a
verb carries both, since either is callable and a name that works should be
reachable.

A projection's grammar is its own and not the cell path's: a list splits on `,`
and a path on `.`, and a trailing `@` asks for a position's address rather than
its value. A path below an array names a field of each element, however many
array layers deep it sits, because that is what the projection does with one.

A bare `@` asks the read for its own address and is accepted wherever an element
of the list begins — with one exception `--schema` makes: an argument _starting_
with `@` is its `@file` form, so `--schema @` is an empty path while
`--schema revision,@` is the suffix. A field named `true` or `false` is offered
wherever it is not the whole argument: written alone it is a boolean JSON Schema
to `--schema` and refused by `--select`, and written as `revision,true` it is an
ordinary name to both. Completion restates none of that — it puts each
prospective candidate back through the flag's own parser and offers what comes
back as a field list, so the two sets cannot drift. `cf piece call`'s and
`cf exec`'s projections shape a verb's result rather than the piece's root, and
are not completed from it; `cf wish`'s resolution writes to the space, and a Tab
must not.

An option name can mean two things on two commands, so the ones that do are
completed per command rather than by name. `--root` is a source directory on the
commands that compile one and an entity on `cf inspect graph`; `--to` is a clone
directory on `cf space clone` and a sequence number on `cf inspect diff`;
`--from` and `--scope` divide the same way. Where the value is a sequence number
the slot offers nothing, which is the honest answer for a word no set can name —
offering the wrong set is worse than offering none.

A positional divides the same way. Every `cf inspect` subcommand that opens a
local space completes it from local stores, but `inspect pull` names a space on
the remote and resolves it through the remote's own listing, so it offers
nothing rather than a local DID the command would reject — listing the remote is
a network round trip a keystroke must not start. The entity beside a space comes
from the view that subcommand will read: its `--branch` and `--scope`, except on
`inspect overlay`, which takes no `--scope` and reports every scope, so its
candidates span every scope too.

`--remote` says the same thing about every `inspect` slot at once. It is a
global option there and it decides where the space comes from: the token is
resolved through the remote's own listing and the snapshot it names is fetched,
so a local DID, a local entity and a local `graph --root` are each a candidate
that read rejects. Every one of those slots answers nothing while it is on the
line, in either of its spellings — `--remote=<url>` or bare.

An option's value completes the same whether it is written after a space or
after `=`, and every spelling of a target reaches the same slots behind it: the
bare id, the slug, the reference (space-qualified or not, with an embedded
path), and a reference written positionally in place of the flag — each of them
carrying the `#argument` member and `@scope` qualifier.

Past a `stopEarly()` boundary — after `cf piece call`'s callable name, after
`cf exec`'s mounted file — nothing is offered. The CLI's own flags are refused
there, so offering them would name something the command rejects; the words that
do belong there are the callable's, and completing those is not yet built.

Live values need an identity and an api-url. Both are read from the line being
typed (`-i`, `-a`, `-u`) before falling back to `CF_IDENTITY`/`CF_API_URL`, so
`cf piece call -s other-space --cell <TAB>` lists that space's pieces rather
than the environment's. A space DID embedded in a reference supplies one the
line did not name. When nothing is resolvable, or the server is unreachable,
completion yields nothing — it never prints an error into the command line. Each
request costs one CLI invocation plus one round trip, so value completion is as
fast as the fabric it queries.

A path-shaped slot — a cell path, a link endpoint, a projection path — completes
one segment at a time and holds the cursor for the next separator. bash gets
that by having the binding registered `complete -o nospace`, with a candidate
that should end the word carrying its own space: `compopt` is the per-completion
switch and it is bash 4 and later, while macOS ships bash 3.2, so the space is
inverted rather than suppressed. zsh does it natively.

The inversion is registered on the `cf` binding alone. A `deno` line can be
handed back to whatever completed `deno` beforehand, and that completion's own
spacing has to survive the handoff, so the `deno` binding keeps bash's default
and `deno task cf` pays a keystroke per path segment where `cf` does not. On
bash 4 and later `compopt` reaches that binding too and the cost disappears;
under bash 3.2 there is no per-completion switch to reach it with, and taking
the space away from every `deno test` and `deno run` completion is the larger
loss.

A candidate that opens with `#` — every `cf wish` target but the root — is
inserted backslash-escaped in bash, as `\#profile`. Written bare it would be a
comment, and the target would never reach the command; the escape is one word to
the shell and the bare target to the CLI, and completing it again reads back the
same target. zsh quotes what it inserts, so it arrives escaped there without the
script doing anything.

### `deno task cf` and other invocations

The scripts bind `deno` as well as `cf`, so `deno task cf piece <TAB>` completes
the same way the binary does; `deno run … runtime/cli/mod.ts` and the
`launcher.ts` form (including arguments after `--`) are recognized too. The
binding is cooperative: a `deno` line that is not a CLI invocation is handed
back to whatever completed `deno` beforehand, so `deno test` and
`deno task build-binaries` keep their own completions. Pass `--no-deno-task` to
bind only `cf`.

The binding is installed by the script body, so it needs the script to be
_evaluated_, not merely autoloadable. bash's `bash_completion.d` and zsh's
`source <(…)` both do that. zsh's fpath form does not: `_cf` is autoloaded on
the first `cf` completion, so until then `deno task cf <TAB>` does nothing. To
keep the fpath install and still bind `deno`, add this after `compinit`:

```zsh
_cf_deno_previous="${_comps[deno]:-}"   # preserve deno's own completion
compdef _cf deno
```

Capturing eagerly matters: `_cf` records the previous completer when it loads,
and by then `_comps[deno]` is already `_cf`. It refuses to chain to itself
(which would recurse and hang the terminal) and keeps any value recorded
earlier, so the line above survives.

### Implementation

Cliffy ships a `CompletionsCommand`, but its dynamic hook passes the callback
only `(command, parent)` — no cursor word and no access to the options already
typed — so it cannot answer "the callables of the piece named by the `--cell` on
this line". `lib/completion/` therefore emits its own scripts, which are
deliberately thin: they forward the raw command line and let
`cf completion complete` decide everything. A sourced completion function lives
in a user's shell profile and is not updated when the CLI is rebuilt, so it must
not encode a command tree that can go stale.

Resolution walks Cliffy's live `Command` tree rather than a hand-maintained
table, so a newly registered subcommand or flag completes as soon as it exists.
Two facts cannot be read off that tree and are carried explicitly in
`lib/completion/`: the pre-parse globals `--log-level` and `--no-color` (both
stripped from `argv` before Cliffy parses, in `lib/log-level.ts` and
`lib/color-mode.ts`), and the provider table binding slots to live data.

`deno task check-completion-slots` is what keeps the provider table from falling
behind that tree. It walks the same commands and names every value-taking option
and every positional with no provider, no enumerated set, and no recorded reason
for having none — and the same subtraction the other way, so a provider entry
matching no slot fails too. It asks per command rather than per option name,
since a provider scoped to one command answers nothing on the others declaring
the same flag. It cannot decide that a slot should complete; it requires that
somebody decided.

The tests divide the same way. `test/completion-*.test.ts` cover everything
answerable without a fabric — line resolution, candidate shaping, and the
degrade-to-empty path. Every provider that reads state — a fabric, the local
memory-v2 stores, or the environment — is exercised by
`integration/completion-over-the-cli.sh` at one of the slots it answers: it
deploys a fixture and asserts what a Tab offers at each slot of the chain. Two
slots sharing a provider are covered by that one step, since `piece survey`'s
and `piece repair`'s `--list` take exactly what `--cell` takes. Which slots a
provider is keyed to is the other question, and
`deno task check-completion-slots` is what asks it, per command.

The remaining table entries hand the shell a constant `files` or `dirs`
directive, which a fabric cannot change: those are asserted one by one, kind and
glob, in `test/completion-providers.serial.test.ts`. The set that has to be
asserted is derived there rather than remembered — every slot the tree declares
is probed with no fabric configured, and one that hands the shell a directive no
case pins fails the test. A case pins one command where the provider says it
answers per command, and every command at once where it does not — the same
distinction the slot gate draws, and a provider held to it by a test of its own.

That split is not tidiness: a provider that reaches a fabric and comes back with
the wrong set is invisible to a unit test and invisible at the prompt, because
failure here is silent by design. The script also carries `gap` assertions for
slots that answer nothing today, so one starting to answer fails loudly rather
than passing quietly.

## Space invitations

`cf space invite` uses generic invitation service version 1. All commands take
`--api-url`, `--identity`, and an explicit space DID through `--space`, or the
corresponding `CF_API_URL`, `CF_IDENTITY`, and `CF_SPACE` variables, and return
JSON. Each command sends on a memory session on the space as the signing
identity, which reaches the toolshed process serving the space: `create`,
`list`, `revoke`, and `receipts` as a `space.invite` request, and `redeem` as
the invitation a `session.open` carries, since the redeeming identity holds no
grant on the space until the invitation is redeemed. Against a memory server
that does not take the operation there, the command sends the signed HTTP
request instead.

- `cf space invite create --access READ --ttl 3600 --max-uses 2` creates an
  invitation. Access is READ, WRITE, or OWNER, TTL is 1–2,592,000 seconds, and
  max uses is 1–1,000 (default 1). Only an explicit owner of the space can
  create an invitation, and an OWNER invitation makes whoever holds the link a
  full owner, able to change the space's ACL and issue invitations of its own.
  Redemption never lowers access someone already has. Output includes the bearer
  code; `--shell <origin>` also produces a join URL whose code is in the
  fragment. The link carries no access; the service holds it.
  `--for-profile <space>` addresses the invitation to the profile that is that
  space's root: the command reads the one principal the profile's label
  represents, through a runtime of its own, and only that principal can redeem
  or preview the invitation. It admits one identity, so `--max-uses` must be 1.
  A space with no profile there, or one whose profile does not represent one
  principal alone, is refused before anything is sent.
- `cf space invite redeem <invite-id> --code-file <path>` reads the code from a
  file; `--code-file -` reads stdin. The signing identity receives the grant.
- `cf space invite list` lists active metadata without codes or verifiers.
- `cf space invite revoke <invite-id>` ends admission without removing grants.
- `cf space invite receipts [invite-id]` lists unique invitation/DID pairs.

An invitation ID may begin with `-`. Written where the argument goes, such an ID
is read as an option, so `redeem`, `revoke`, and `receipts` also take the ID as
the one word after `--`, which comes after every option:
`cf space invite revoke -- -Pj4…` or
`cf space invite redeem --code-file code.txt -- -Pj4…`.

Creation saves its credentials before sending the request. With
`--request-file <path>`, the command requires a private parent directory (0700)
and exclusively creates a private file (0600), or loads an existing private
regular file. Existing files are never overwritten; symlinks, malformed data,
and mismatched host, space, signing identity, access, TTL, or max uses are
refused before sending, as is a mismatched addressee, which the command reads
again on a retry. Retry with the same creation flags and `--request-file` to
reuse the exact invitation after a lost response or CLI restart. `--shell` only
changes the output link and may differ on a retry. Retained requests are read
through one verified open file descriptor. The CLI refuses reuse when it cannot
verify the opened file's identity.

Without `--request-file`, each creation saves a new file under
`$XDG_STATE_HOME/commonfabric/space-invites`, defaulting to
`$HOME/.local/state/commonfabric/space-invites`; the directory is private
(0700). The absolute recovery path is printed to stderr before sending and
returned as `requestFile` in successful JSON output. The file contains the
bearer code and remains local until the caller removes it. Keep it private and
retain it while a creation outcome is uncertain. Saving and syncing the file
precedes sending; this supports process restart recovery, without promising
recovery from filesystem or power failure. Errors never print the file contents.

Only explicit owners can create, list, revoke, or list receipts. One distinct
DID uses one slot in each invitation; a same-DID retry uses none. Copying the
same identity to another client preserves its DID. A receipt with null current
access means access was removed; retrying cannot restore it. See
[the service contract](../toolshed/README.md#space-invitations) for the SDK,
proof, deployment, and storage rules.

## Delegating a space to another key

A space is opened by the key its access list grants, or by a key holding a chain
of delegations from one it grants, which is how a profile space that owns itself
is opened at all (`docs/specs/profile-delegation.md`). `cf delegation` issues
such a chain to another key, an agent's or a daemon's, and holds one when the
CLI connects.

- `cf delegation issue --to <did> --out <file>` issues a delegation over the
  space from your identity to the key `--to` names, and writes the chain that
  key presents: the delegation alone where the access list grants you, and
  behind the chain you hold yourself where you hold the space through one, as a
  profile's owner does through the delegation Home records, or as a key
  delegated to in turn does through the chain `--delegations` names. The server
  resolves the holder's capability from the chain's root, so the holder acts
  under the grant you act under. It takes `--identity`, `--api-url`, and
  `--space` or `--url`, or the corresponding `CF_IDENTITY`, `CF_API_URL`, and
  `CF_SPACE`. `--expires-in <seconds>` gives the delegation an expiry, which the
  server holds a session to after admitting it. The file `--out` names must not
  exist; without `--out`, the chain is written to stdout.
- `cf delegation show <file>` describes each delegation of each chain the file
  holds: its CID, issuer, audience, subject, command, expiry, and whether a
  runtime would hold the chain and present it now, with what is wrong with it
  where it would not, an expired link among them. `--json` prints the rows as
  JSON.

A chain file is JSON naming its format, `commonfabric/delegation-chains`, and
listing chains, each the delegations' envelope bytes root first in base64url.
The delegations inside are UCAN envelopes, so the file adds nothing a holder has
to trust beyond them; a chain that does not verify is refused where it is held.
The format is this repository's own rather than the UCAN working group's
container, which bundles tokens in no order for the recipient to link; reading
and writing a container is a later feature, for tooling that speaks it.

The `cf piece` and `cf cell` commands, which carry these options, hold the
chains in the files `--delegations <path>` names, repeatable, or the one
`CF_DELEGATIONS` names, before they open any space, Home included, so a session
on a space a chain is over presents it. A file that cannot be read, a chain in
it that ends at a key other than the identity, one no session would present
then, expired or not yet valid, or one the runtime refuses, fails the command
rather than warning: the caller named the file. The delegations your own Home
records for your profiles are held without naming anything.
