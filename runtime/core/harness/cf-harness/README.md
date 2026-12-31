# harness-binary

The `cf-harness` binary: the commands of the agent harness, its control
protocol, and the wiring of the loop, the store, the model gateway, and the tool
providers
([module 28](../../../../docs/specs/compiled-row-runtime/28-harness-runs-and-records.md)).

| Part                                                          | File                       |
| ------------------------------------------------------------- | -------------------------- |
| The commands (RUN-1)                                          | `src/commands.rs`          |
| The sessions of one store, and every method on them           | `src/service.rs`           |
| One connection of the control protocol, its bounds            | `src/connection.rs`        |
| The Unix socket, its lock, and the secrets beside it (RUN-12) | `src/socket.rs`            |
| The static console and control WebSocket (RUN-22)             | `src/console.rs`           |
| `run`, a client of the protocol                               | `src/run.rs`               |
| The request worker (RUN-15, RUN-27, RUN-28)                   | `src/worker.rs`            |
| Who may give a command (RUN-26)                               | `src/surfaces.rs`          |
| The capability description (RUN-2)                            | `src/describe.rs`          |
| The export (RUN-18)                                           | `src/export.rs`            |
| The offline audit (RUN-19)                                    | `../audit/src/lib.rs`      |
| Closed sessions (RUN-20)                                      | `src/service/retention.rs` |
| The configuration                                             | `src/configuration.rs`     |
| The harness's home (RUN-21)                                   | `src/home.rs`              |
| `config init`                                                 | `src/init.rs`              |
| What is said of a document that cannot be read                | `src/unread.rs`            |
| Files that only the harness's user may reach                  | `src/private.rs`           |
| The profiles that callers sent (RUN-13)                       | `src/inline.rs`            |
| The model sign-in and API keys                                | `src/sign_in.rs`           |
| Notices on their way to follows (RUN-8)                       | `src/hub.rs`               |
| Profiles, providers, and the clock                            | `src/wiring.rs`            |
| Defects and faults, with the feature `faults` alone           | `src/faults.rs`            |

`cf-harness help` prints the commands.

## A first run

`cf-harness config init` writes `configuration.json` and `profiles.json` into a
home that has neither. The binary has no default address, model or price, so the
command takes the address and the model as arguments and states no price.

For a gateway that speaks the OpenAI Responses or chat completions format, state
which one it speaks. The harness adds `/v1/responses` or `/v1/chat/completions`
to the address, so leave `/v1` out of it.

```sh
cf-harness config init --adapter openai-compatible --format responses \
  --address https://gateway.example --model "$model"
cf-harness auth key main < "$key_file"
cf-harness run --profile main "Say hello."
```

`auth key` reads the key from standard input and stores it in
`model-credentials.json`. To take the key from an environment variable instead,
pass the variable's name with `--key-variable`. For a gateway that takes no
credential, pass `--no-key`. Neither needs the `auth` command.

For a ChatGPT subscription, use the adapter `codex` and sign in. These are the
address and the client identifier that OpenAI's own Codex client uses.

```sh
cf-harness config init --adapter codex --address https://chatgpt.com \
  --sign-in-address https://auth.openai.com \
  --client-id app_EMoamEEZ73f0CkXaXp7hrann --model "$model"
cf-harness auth login main
cf-harness run --profile main "Say hello."
```

The gateway and the profile are both named `main` unless `--gateway` and
`--profile` name them. A stored credential belongs to the owner `operator`
unless `--owner` names another. If either file exists, the command writes
nothing and exits with the status 1. `cf-harness config check` reads both files
and reports what cannot be used.

The profile starts with these restrictions. Edit `profiles.json` to change them.

| Field         | Starts as                                                                                      |
| ------------- | ---------------------------------------------------------------------------------------------- |
| `ceiling`     | The person of the `--fabric` entry, or public without one.                                     |
| `enforcement` | `enforce-strict`                                                                               |
| `limits`      | 20 model requests, 40 tool calls, ten minutes, 1 MiB of output, three attempts at each request |
| `loop_tools`  | `finish`                                                                                       |
| `providers`   | None, or the entry of `--fabric`                                                               |
| `mounts`      | None                                                                                           |
| `network`     | None                                                                                           |

`--fabric FILE` adds an entry of the built-in `fabric` provider to the profile.
The file holds that one object, as a profile's `providers` lists it. The command
refuses an entry of any other kind, because the entry of a tool endpoint holds a
secret. The issuer of the entry's first delegation link is the person the agent
acts for. The command names them in the profile's `ceiling`. The agent then
works with what that person can read, and **what it reads goes to the gateway's
model provider**. A label in the data that excludes the provider still holds.

A session under a public ceiling is shown nothing of a space that not everyone
can read, and the provider refuses to open there. `cf-harness config person`
names the person in the ceiling of an existing profile, for the profile `main`
or the one of `--profile`. It takes the person from the profile's Fabric entry
and from the request queues that list the profile. `serve --requests` prints
this command for each listed profile with a public ceiling.

## The harness's home

The home is `--home`, or `CF_HARNESS_HOME`, or `.cf-harness` of the user's own
directory. The home, the store, and the directory of the socket have the mode
`0700` and belong to the user the harness runs as, and the harness refuses to
start otherwise.

| Path                        | Holds                                                                              |
| --------------------------- | ---------------------------------------------------------------------------------- |
| `configuration.json`        | The configuration. It holds no secret                                              |
| `profiles.json`             | The named profiles, a `ProfileSet` of the records crate. The mode is `0600`        |
| `model-credentials.json`    | The model credentials, which `auth` writes                                         |
| `store/`                    | The store (RUN-16), unless `work_root` names another directory                     |
| `skills/`                   | Pinned skills, copied from a local mirror and checked against their digests        |
| `acquired-skills/<name>/`   | A store of skills that sessions acquired from a registry                           |
| `sent-profiles/`            | The profile a caller sent, for each open session that has one. It can hold secrets |
| `serve.sock`                | The socket, where `serve` is given no other                                        |
| `serve.sock.<entry>.secret` | The secret of one entry of the socket, made anew by each `serve`                   |
| `serve.sock.secret`         | The secret of the command `run`, made in the same way                              |
| `serve.sock.lock`           | Which socket the last `serve` bound. The process that listens holds its lock       |

A gateway is a service of the deployment. Each tool endpoint and native model
tool declares a `recipient`. Use `"deployment"` only when the service alone
receives the data and a later request cannot retrieve it. Use `"everyone"` when
others can see or recover the data. A provider's `destination` names a send
outside the deployment. The kernel checks it as a send to everyone, including
values passed by handle, even when a deployment service forwards it.

Remove `destinations` and gateway `service` from the configuration. Replace a
native tool's `destination` and an endpoint's `spaces` with `recipient`. Stored
endpoints without a recipient count as `everyone`. The auditor checks
destination labels through event revision 7 and recipients from revision 8 on,
including when both occur in one resumed session.

A configuration:

```json
{
  "gateways": {},
  "connections": {
    "standard_io": { "inline_profiles": true },
    "socket": {
      "desktop": {
        "credential_owners": ["ada"],
        "export_roots": ["/var/harness/exports"]
      },
      "viewer": {}
    }
  },
  "interrupted_runs": "resume",
  "idle_ms": 300000
}
```

`gateways` is as the README of `harness-model` shows it.

## Requests from patterns

`cf-harness serve --requests` runs the worker alongside the control protocol on
the socket or with `--stdio`. Give `configuration.json` a `requests` array with
one entry for each person and server the worker serves. Each entry has these
fields.

| Field         | Meaning                                                                                                                                                                                                                                                                                                                |
| ------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `fabric`      | The Fabric provider settings. Set `target` to the root of the person's home with `home: true`, or to the queue instance with `home: false`. Set `deployment` to the deployment DID, `identity` to the worker's seed file, `delegation` to the ordered link files and `journal` to a private directory.                 |
| `home`        | Set to `true` to follow the person's requests on this server. The worker reads each prompt in the space that asked. The default is `false` for a direct queue.                                                                                                                                                         |
| `profiles`    | The named profiles that a request may ask for, at least one. A request that names none gets the first. The ceiling of each declares the read bound of its runs. Any Fabric provider in a profile or its children uses the same deployment, key and delegation. `profile` with one name does the same as a list of one. |
| `lease_ms`    | The lease to claim and renew, in milliseconds. The default is 30000. The engine clock advances in whole seconds. Choose a duration longer than one second and within the limit of 300000 milliseconds.                                                                                                                 |
| `progress_ms` | The minimum interval between progress writes in milliseconds. The default is 1000.                                                                                                                                                                                                                                     |
| `unlisted_ms` | How long a request that names a profile outside the list waits before the worker ends it with an error, in milliseconds. The default is 60000. Another harness of the same person can claim it in that time.                                                                                                           |

One person needs one queue. A pattern names a profile with `profile` in the
options of `agent()`, so one harness can do the work of patterns that need
different tools or limits. The worker follows the queue under the ceilings of
all listed profiles together, so the delegation has to cover them together. The
worker sends no model request for a profile that its queue does not list. If no
other harness claims such a request within `unlisted_ms`, the worker claims it
and the pattern gets an error. The worker's standard error names the request and
the profile. A harness that has its limit of runs in flight claims nothing until
one ends. So where two harnesses of one person list different profiles, set
`unlisted_ms` in both to more than the longest wait for a free place.

Only an unquoted part of a structured request in the space outbox can be a
direct command. The handler must store the text the requester gave by the press
that started the run, either intact or after `trim()`, in a field that declares
`CommandByAction` (`LABEL-129`). The command lets the run make changing calls.
Plain queue text carries no command.

A press counts for one run. The harness records it in its store. If one press
starts two runs, two harnesses with separate stores can each accept it once. The
same holds if a second harness takes over a request after the lease of the first
one has ended. Its prompt then says that an earlier run may have acted on the
request.

No other part is a command, whoever wrote its text. A part whose label names
another person or an outside source is quoted material, and every other part is
context. A structured request states who wrote each part. The worker takes
authorship from the space instance. In an application queue, each part of a
structured request, its schema and the names of its inputs are quoted material
with the label that the server gives the field. If that label exceeds the
ceiling of the profile, no model reads the request. It ends with an error that
names `promptParts` and the profile's `ceiling`. None of them is a command.
Under an enforcing mode, a run without a command can make a changing call only
to a tool whose provider declares a write sink. The mode must be
`enforce-explicit`, the profile must state `prompt_confidentiality`, and the
sink must admit what the call carries. Without `prompt_confidentiality` the
confidentiality of the write is unknown and the call is refused. The built-in
providers declare no sink.

With `home: false` the worker connects to the configured pattern instance. It
follows its `requests` and calls its `claim`, `renew`, `reportProgress`
(`recordProgress` for a structured task) and `recordResult` verbs. The
deployment can sign a queue's plan as `harness_requests_plan`. Before switching
to the server list, finish or cancel outstanding requests in that queue. The
outbox does not import them.

With `home: true`, the worker follows the space instance's `requests` view with
`all` and `includeRemoved` set for the chain's issuer. It sends `claim-request`,
`renew-request`, `report-request` and `settle-request` in the space that asked.
A failed or canceled run records the reason under the same label as its answer.
The worker records the identifier, space and state in Home through its
`announceAgent` verb when available. It clears a run there only on an explicit
removal. The engine checks the read bound against the response label on each
write. The worker reserves session keys starting with `cf-request:`. On restart
it reads the row before resuming an interrupted turn or replaying a result. A
lost claim ends the run as `superseded`. A new claimant sees a warning about
earlier effects and starts from the prompt.

Each queue admits up to eight requests at a time. The worker checks local
settings and paths before starting any queue. If a delegation expires or a
connection fails, that queue retries independently with a delay that doubles
from one second to at most one minute. The other queues and the control protocol
stay available. A disconnect leaves a live lease in force until its committed
deadline. The worker keeps a separate journal for each target and issuer, so
renaming a profile preserves pending writes.

In server mode the worker calls `claim-request`, renews with `renew-request`,
and sends the value of `submit_result` to `settle-request`, or the final message
for a completed turn without a submitted value. It sends progress through
`report-request`. For a request with progress enabled, the worker sends the
latest `report_progress` message in each interval. A refused progress write
leaves the run in flight. The worker intersects the profile's read bound with
the request's `readCeiling` before opening the run and writing to the queue. In
a space that not everyone can read, the worker reads the queue as the requester,
and every part of the prompt and the inputs carry the space's readers. A profile
with a public ceiling then ends each request before the first model request. A
request that the harness ends for such a reason has that reason as its result. A
pattern reads the message in `error` and the class in `stopClass`, under the
same label. A request of the direct protocol gets the message alone. A
structured request carries the schema that `submit_result` must satisfy in
`resultSchema`. The model reads it in a part of the prompt. That part has the
response label of the request, or none where the response label is public and
everyone can read the space.

The requester can stop a request with the space's `cancel-request` verb or
[`cf agent cancel`](../../../../docs/development/cf.md#agent-requests). The
worker reads the canceled row, stops the model request, tool calls and child
runs, and ends the run as `cancelled`. It never claims a canceled request. A
worker that was stopped with the run in flight and reads the canceled row after
it restarts sends no model request. It asks each provider to cancel the calls
that were sent and for their outcomes. If the session cannot be restored, or
another worker claimed the request since, it asks no provider and the record
says that the effect of each such call is unknown.

## A Fabric provider

`fabric_instances` lists the instances visible to the person, one space at a
time. Pass the `more` handle to continue. An unrestricted delegation uses the
target, Home and the spaces and profiles Home lists. Each row has an `instance`
handle and a `made_by_agent` field. The handle selects the space for
`fabric_name`, `fabric_bind` and `fabric_remove`.

A profile starts at one instance of a deployment through the built-in `fabric`
provider. `cf dev --agent` writes such an entry for the root of the local home,
and it goes in the profile's `providers`:

```json
{
  "name": "fabric",
  "trust": "mediator",
  "mediator": "server",
  "required": true,
  "tools": ["fabric_describe", "fabric_read", "fabric_call"],
  "source": {
    "built_in": {
      "provider": "fabric",
      "settings": {
        "target": "cf://127.0.0.1:8090/did:peer:3zQmHome/~root",
        "deployment": "did:peer:3zQmServer",
        "identity": "/home/ada/.cf/agent.key",
        "delegation": ["/home/ada/.cf/agent.link"],
        "journal": "/home/ada/.cf/agent-journal"
      }
    }
  }
}
```

`delegation` holds the link files in issuer order. The profile's `ceiling`
bounds what the session reads. To read the person's own data, or anything in a
space that not everyone can read, its confidentiality names that person. The
local home is such a space. The entry can also allow the target's own exports by
name. To list instances, add `fabric_instances` to `tools`. To let the agent
manage them, also allow the operations the person wants it to use, such as
`fabric_name`, `fabric_bind` or `fabric_remove`. The harness reads these
settings from the profile alone.

## Who may give a command

A prompt typed into `cf-harness run` gives one command. The process that starts
`serve --stdio` supplies captures for direct commands too. The issuer of the
session's Fabric delegation is the person who gave the command. The harness uses
only the providers the session opened. With no delegation it records the local
operator. With more than one distinct issuer the text is context.

A socket entry supplies context. A worker accepts the person's press for the run
it starts (RUN-15). A later rule that reads the same text supplies context. A
capture with a different digest or one that another turn used supplies no
authority (AGENT-50).

A connection of the socket presents a secret with `connect` to select an entry
of `connections.socket`. With no entry stated there is one, `default`.

An entry also says whose stored model credentials the connection's sessions may
use, in `credential_owners`. With none listed they use no stored credential: a
session is refused when it is opened if it names another owner, if it names none
and its gateway's entry would give it another's, or if a child of it would use
another's. A key that a gateway takes from a variable is the deployment's, and
every session at that gateway uses it. An entry also says whether a connection
may send a profile with `session.open`, where it may export a session, and which
label is joined with its prompt parts.

A connection sees the sessions it opened, those whose keys it presents, and the
children of both. It can read a child, follow it, and export it. It cannot
start, add to, cancel, or close one: a child acts under what its parent's turn
passed it.

`run` is started by the user who owns the home and can read all of it. It
presents a secret of its own, which lies beside the others, and may do what
`serve --stdio` lets its caller do. It also sees every session of the store.

## The console

`cf-harness serve --console` serves the Unix socket and prints the console's
loopback URL on standard error. Open that URL and enter the secret from
`serve.sock.<entry>.secret` beside the socket. With no entries configured, the
file is `serve.sock.default.secret`. The operator secret in `serve.sock.secret`
works only on the Unix socket.

The binary embeds the [static pages](../../../harness-console/README.md). The
page connects to `/control` on the same origin and presents the entry secret and
any session keys in its first request. A page has the same rights as a Unix
socket caller of that entry.

## A connection

A message is one JSON object on a line or in one WebSocket text message. The
requests that name one session are handled in the order they arrived, and those
of different sessions at the same time. What one connection can make the process
hold is bounded:

| Bound                                        | Value               |
| -------------------------------------------- | ------------------- |
| A line                                       | 32 MiB              |
| The first line of a connection of the socket | 64 KiB, within 10 s |
| Requests handled at a time                   | 32                  |
| Follows                                      | 64                  |
| Messages that wait to be written             | 4 MiB               |
| Notices that wait for one follow             | 256                 |
| Events one response of `events.read` holds   | About 1 MiB         |
| Connections served at a time per listener    | 128                 |

A caller that reads slowly slows its own connection and no run. It loses notices
and no event.

A follow that states a ceiling is sent an event without its content where the
event's label is above the ceiling. An event with no label of its own is tested
by the conversation's label as it stood at the event. The outcome of a tool call
is tested by both labels, because it names the tool and the input that the model
chose from the conversation. Such a follow is sent notices only where the
session's ceiling is within its own.

## Processes and sessions

One process holds a store. `serve` resumes the runs that were in flight when the
last process ended, while it serves connections; a run of a child is resumed by
its parent. A session with no run in flight leaves the process's memory after
its idle time, and the next request that needs it restores it. When the process
is asked to end, or its standard input ends, runs in flight stay in flight in
the store, and the next process resumes them. A process whose store has failed
ends with the status 1.

A session is restored only under what it was opened with (RUN-5). Where its
profile, its gateway, its credential's owner, or its providers' tools differ
from its snapshot, it is refused, and a run it had in flight fails with the
class `interrupted` and the name of what differs. A provider that cannot be
reached is no difference: the run stays in flight, and the next request that
names the session tries again.

## `run`

`cf-harness run --profile NAME PROMPT` opens a session, runs one turn, prints
the result, and closes the session, however the turn came out. `--keep-open`
leaves it open, and so does `--session SESSION`, which resumes that session's
run or starts its next turn. Without a prompt it prints how the resumed run
ended, however soon that was, and a session with no run in flight is an error.
Where the run cannot be resumed, for example because a required tool endpoint
cannot be reached, the command says why and ends with the status 2. A run whose
provider cannot be reached stays in flight, and a later command can resume it. A
session whose log cannot be read is marked failed, and its run is not resumed.
The session of a child is refused, because its parent alone resumes its run.

An interrupt of the terminal cancels the run and waits for its end, and a second
one ends the wait. One that arrives while the session is being opened waits for
at most ten seconds for the harness to open it, and closes it. One that arrives
while the run of `--session` is being resumed ends the command at once, and the
run is not canceled.

Where the store fails while the run is in flight, for example because the disk
is full, the command says why, names the session, and ends with the status 1.
The run stays in flight, and `run --session SESSION` resumes it once the store
can be written. Where the run has ended and its session cannot be closed or the
store cannot be synced, the command prints how the run ended, says what went
wrong, and ends with the status 1.

| Status | Means                                                                                                             |
| ------ | ----------------------------------------------------------------------------------------------------------------- |
| 0      | The run completed                                                                                                 |
| 1      | The run failed, or the harness could not go on                                                                    |
| 2      | The arguments could not be used, or the harness refused the session or the turn, so no run was started or resumed |
| 3      | The run was canceled, or the command was interrupted before its run started                                       |

## Export, audit, and retention

An operator can check a session and its children without reopening the store.

```sh
cf-harness export --session "$session" --to "$directory"
cf-harness audit "$directory" --signer "$expected_did"
```

Keep the export private. It contains the raw outcomes, handle table and decision
evidence, including values withheld from the model. The exporter writes
`seal.json` last. It signs the session identifier and a chain of the paths and
SHA-256 digests of every other file, including the child directories. The
signing key is derived separately for each session from its private salt. The
signature is a JSON Web Signature (RFC 7515) with its payload left out:
`protected` names the algorithm, the `jwk` of `header` holds the signing key,
and `signature` is in base64url. Without `--signer`, the audit verifies the
signature with the public key in the export. To authenticate the source, obtain
the expected DID independently, for example from a trusted earlier export of the
same session.

The audit replays the event log and checks the transcript, reports, decisions,
usage, labels and handles against it. A failure names the clause on standard
error and exits unsuccessfully. On success the JSON result reports the scope and
signer. Check `reduced_assurance` for a weaker posture and `missing_parent` for
a child exported alone. Export its parent to verify delegated authority.
`unreferenced_outputs` counts the files under `outputs/` that no event and no
handle names, which a process that ended while it stored one can leave.

Under `observe` a check that fails stops nothing. `gaps` counts these failures
in the session and its children, by check, by what the check was about, and by
tool where that was a call. This run changed three things that
`enforce-explicit` would have refused, since nobody had commanded them:

```json
"gaps": [{ "check": "gate", "subject": "call", "tool": "send_mail", "count": 3 }]
```

A run under an enforcing mode has no gaps. A run under `disabled` has none
either, because no check ran. The list also counts the gaps of child runs, and a
child can observe where its parent does not. To add up the gaps of many exports:

```sh
for directory in "$exports"/*; do cf-harness audit "$directory"; done |
  jq -s 'map(.gaps[]) | group_by([.check, .subject, .tool])
         | map(.[0] + { count: map(.count) | add })'
```

A session export cannot establish deployment-wide or corpus claims, the contents
of a separate cell store, or the bytes a gateway actually received. The
paired-world tests compare requests recorded at the gateway. RUN-19 in
[module 28](../../../../docs/specs/compiled-row-runtime/28-harness-runs-and-records.md)
lists what each `AUD` clause checks, and the reason for each number the audit
does not check.

Closed sessions stay in the store unless `configuration.json` sets `retention`.
This example keeps them for a day and archives them before removal.

```json
{
  "retention": {
    "age_ms": 86400000,
    "export_root": "/var/harness/archives"
  }
}
```

The age starts at the root session's close event. An age of zero removes the
session and its children at close. Omit `export_root` to remove them without an
archive. Where configured, the directory must already exist outside the store.
The harness verifies the archive against the session's signer before removing
the records. Where that fails, it leaves the records in place, names the session
on standard error, and goes on with the others. It also deletes the failed
archive, and names it where that is not possible. It tries again at its next
start. Both `serve` and a local `run` catch up at startup. The store keeps the
removal event and the identifiers of spent captures.

## Tests

Run each from `runtime/core`.

```sh
# Unit tests, the kit's scenarios, and the tests of several connections, the
# socket, the commands, and a changed store.
cargo test --locked -p harness-binary

# A harness with each defect (T-HTEST-2) and the interruption sweep
# (T-HTEST-8).
cargo test --locked --workspace --features harness-binary/faults --test faults

# Harness time (T-HTEST-1). It needs a machine with little other work: the
# figures of a busy one spread by more than the 5 ms a step it looks for, and
# the test fails. Continuous integration does not run it.
cargo test --locked --workspace --features harness-binary/faults --test clock

# A release has no defect. It builds one.
cargo test --locked --workspace --test release -- --ignored
```

The feature `faults` adds the option `--fault` to `serve` and `run`. A build
without debug assertions refuses to compile with it, so no release has it.

To look at one scenario by hand:

```sh
cargo build --locked --workspace --bin cf-harness --bin harness-kit
HARNESS_KIT_DUMP=dump target/debug/harness-kit run \
  --binary target/debug/cf-harness finish-ends-the-turn-with-its-message
```

## Child runs

A run starts a child with the loop's tool `delegate`. Allow it in `loop_tools`,
and name the profiles of the children in `child_profiles`. To prepare a trip,
one response can start a child that reads mail, one that looks for trains and
one that reads the calendar. The three run at the same time if the tools of
their profiles only read. A child that can change something runs alone, in its
place among the calls.

`child_runs_at_once` in the parent's profile says how many run at the same time,
and four do where it is absent. The parent waits for all of them. A child that
fails leaves the others running, and the parent is shown each return or failure.
All of them count toward the parent's limits on cost and elapsed time, and
canceling the parent cancels them.

## Browsing

Allow `delegate` and name a browsing task in `child_profiles`. Give the task and
its reader or action roles their own profiles, result schemas and tool lists.
The [browsing provider](../browsing/README.md) describes the profile entry, site
release labels and the protocol a deployment's browser host implements. Search
supplied by the model service is a gateway feature selected through
`model.native_tools`.

## Knowledge

To give a research child read access to a manual and a pattern index, name the
child's profile in the parent's `child_profiles`, allow `delegate` in the
parent's `loop_tools`, and put these entries in the child's `providers`. Set the
child's own request and tool limits. The searches make no model calls.

```json
[
  {
    "name": "manual",
    "source": {
      "built_in": {
        "provider": "knowledge",
        "settings": { "roots": ["/srv/bakery/docs"] }
      }
    },
    "trust": "mediator",
    "default_label": { "confidentiality": [], "integrity": [] },
    "required": true,
    "tools": ["search_docs"]
  },
  {
    "name": "catalog",
    "source": {
      "built_in": {
        "provider": "knowledge",
        "settings": {
          "endpoint": "https://index.example.org/index",
          "identity": "/srv/bakery/keys/agent"
        }
      }
    },
    "trust": "labeled-by-origin",
    "default_label": { "confidentiality": [], "integrity": [] },
    "destination": { "kind": "tool-endpoint" },
    "required": true,
    "tools": ["search_patterns", "read_pattern_source"]
  }
]
```

Each entry may stand alone. Set its default confidentiality to cover all the
content it can return and leave its default integrity empty.

Documentation roots and the index identity must be absolute paths without
symbolic links or parent traversal. A documentation root cannot be at or below
the harness home or work root. Search skips those directories inside a broader
root. A child's roots must also be disjoint from every host path hidden by a
parent sandbox.

Search returns up to ten quoted passages from UTF-8 `.md`, `.mdx` and `.txt`
files of at most 1 MiB each. The first component of each result path numbers the
root from one.

The index uses the agent's 32-byte seed file (raw or hex) outside the corpus.
Use HTTPS with a DNS hostname or IPv4 address. An `open-internet` index requires
every resolved address to be public. A `tool-endpoint` index also allows HTTP on
`127.0.0.1` and `[::1]`. The index client refuses redirects.

Source and feedback take a pattern handle from a search. To allow
`record_pattern_feedback`, an external effect, add it to the index entry's tools
and name the mediator that bounds the change.

The [kit index](../kit/src/pattern_index.rs) verifies the signature over the
endpoint and request bytes. The index call takes at most 15 seconds and accepts
at most 256 KiB, with a 64 KiB model view.

## Skills from a registry

A profile can let a model search a public registry of skills, download one, read
it and run its scripts in the sandbox. `config init` does not add this. Put both
entries in the profile's `providers`:

```json
[
  {
    "name": "skill-registry",
    "source": {
      "built_in": {
        "provider": "skills",
        "settings": {
          "acquired": "public",
          "registry": {
            "search": "https://skills.sh/api/search",
            "repositories": "https://api.github.com",
            "files": "https://raw.githubusercontent.com"
          }
        }
      }
    },
    "trust": "labeled-by-origin",
    "mediator": "skill-store",
    "default_label": { "confidentiality": [], "integrity": [] },
    "destination": { "kind": "open-internet" },
    "required": false,
    "tools": ["search_skills", "acquire_skill"]
  },
  {
    "name": "skills",
    "source": {
      "built_in": {
        "provider": "skills",
        "settings": { "acquired": "public" }
      }
    },
    "trust": "mediator",
    "default_label": { "confidentiality": [], "integrity": [] },
    "required": true,
    "tools": ["list_skills", "read_skill_resource"]
  }
]
```

A profile with a sandbox also needs the store's content in `mounts`:

```json
{
  "source": "/home/ada/.cf-harness/acquired-skills/public/content",
  "target": "/skills/acquired",
  "writable": false
}
```

A search sends its query to the registry, and an acquisition tells GitHub which
skill it wants, so a session that has read private data can do neither. It can
still read the skills it has.

`acquired` names a store in the harness's home. Sessions in the same work root
that authenticate the same single delegation issuer share the catalog. The
registry label and the limits of the conversation that selected a skill stay
with it. Only public acquisitions appear on the public sandbox mount. Other
skills are available through `read_skill_resource` within the session's ceiling.

`acquire_skill` needs a person's direct command in the turn. It resolves the
default branch of the skill's repository to a commit and downloads the skill's
directory at that commit: at most 256 files, 256 KiB each and 16 MiB together.
It refuses the whole skill, with the paths, if the directory holds a link, a
submodule, a hidden file or a name outside `A-Z a-z 0-9 . _ -`. It also refuses
one with a file under `scripts/` that is not text. The requests are anonymous,
and GitHub limits how many one address may send in an hour.

A skill that sets `disable-model-invocation: true` in `SKILL.md` can be
acquired. It stays out of `list_skills`. To use it, send a direct command
consisting of its name after a slash, such as `/starter` or
`/baker/skills/bread`. The skills provider allows reads only on that turn. For a
local skill, the same command is required for an approved host script. An
acquired skill can run scripts only inside the sandbox. The setting does not
change which files the sandbox can read on its mounts. A missing skill returns
`not-found`. A skill with `user-invocable: false` allows model selection alone.

A skill's text is a stranger's. It reaches the model as quoted material with the
label of its address, and it adds no tool. `run_skill_script`, which runs
approved scripts outside the sandbox, refuses acquired skills. A command in the
sandbox names an interpreter, since files are kept without their executable bit:
`sh /skills/acquired/<digest>/scripts/bake.sh`.

A session keeps up to 32 acquisitions, for later turns and after a restart.
Receipts without an authenticated person stay with the session and its children.
Closing a session does not remove them. Without `retention` in
`configuration.json` they stay. With it, a harness that runs with the same
`work_root` removes a session's records with the session (see
[retention](#export-audit-and-retention)), and the content of a skill once no
session's record names it. A work root that is no longer used keeps its
acquisitions in the store. A file that changed on disk is refused with the class
`changed`, and acquiring the skill again replaces it.

An entry with the destination `tool-endpoint` takes a registry on this machine
instead, at `http://127.0.0.1:PORT`.

## Sandbox

A sandbox entry in `providers` names its runtime, even if the entry is optional.
For example, this entry offers all five tools.

```json
{
  "name": "sandbox",
  "source": {
    "built_in": {
      "provider": "sandbox",
      "settings": { "runtime": "runsc" }
    }
  },
  "trust": "mediator",
  "required": true,
  "tools": ["bash", "read_file", "write_file", "edit_file", "view_image"]
}
```

The profile supplies the mounts, working directory and network posture. Mount
sources must be disjoint host directories. To give two subtrees different labels
or write permissions, mount them separately and omit their common parent.

`settings.hidden` lists absolute guest paths below mount roots. No component
below the root may be a symbolic link. A child that mounts a directory
containing a hidden path must hide that path or an ancestor under its own guest
target. It cannot mount the hidden path or anything below it.

The guest's directory listings omit hidden paths and the work root. Their
parents expose only existing regular files and directories, with no creation of
siblings there. Use a separate writable directory for new files.

The harness uses the CFC fork of `runsc` and the kitchen-sink image. On Linux
the store is `~/.local/share/runsc-cfc`. On Apple silicon the shim runs commands
in the VM at `CFC_VM_HOME`, which defaults to
`~/Library/Application Support/cfc-vm`. The operator can set
`CF_HARNESS_RUNSC_BINARY`, `CF_HARNESS_SANDBOX_ROOTFS` and
`CF_HARNESS_RUNSC_CFC_POLICY` to absolute paths. File tools use Python 3 inside
the guest. The shell runs `/bin/sh`.

With network posture `none` a command has its own loopback. Under `constrained`
Linux uses pasta to forward only the named loopback destinations, each written
as `127.0.0.1:PORT`. The macOS VM cannot isolate forwarded ports from its
general network and refuses that posture. A general network requires the open
internet destination. Named terminals are available under `observe` and
`disabled` without pasta. Each keeps its own directory and ends when the
provider closes.

Descriptor 3 carries the conversation label and evidence. The shell can access
every mount, so its initial confidentiality includes every mount's label, even
for commands that leave those files untouched. A file tool takes the label of
the mount it walks. The runtime tracks further reads and writes and reports the
resulting label on descriptor 4. An enforcing session withholds an outcome with
no readable record.

## Declaring the prompt label

An operator or connection authorized to supply profiles may declare
`promptConfidentiality` on `session.open`. Repeat the declaration on each
`turn.start` and `turn.message`. A fixed deployment profile can supply its own
label for the conversation. A missing label is unknown. An empty array declares
that the entire prompt is public. Only the host that assembled the prompt can
make this claim. The harness cannot verify it from the text.

For `run`, pass `--run-manifest PATH` on the opening command and on each
follow-up. The runner's version 1 file holds only the declaration. Use the Rust
kernel's array of clauses. Each clause is a nonempty array of alternative atoms.
The reader rejects unknown atom types.

```json
{
  "type": "cf-harness.loom-run-manifest",
  "version": 1,
  "source": "agent-runner",
  "cfc": { "promptConfidentiality": [[{ "user": "baker" }]] }
}
```

This source leaves credential selection, ceiling and enforcement with the
deployment. A retry or resume under another declaration fails before the next
model request. A sink must admit the declared confidentiality joined with the
run's reads and any held inputs.
