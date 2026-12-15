# harness-kit

The conformance kit of the agent harness
([module 29](../../../../docs/specs/compiled-row-runtime/29-harness-targets-and-conformance.md),
HTEST-8 to HTEST-16). It runs a harness as a separate process against a scripted
model gateway and the kit's own tool endpoint, and checks what the harness sent
and reported. It links `harness-records` and no other crate of the harness.

Of the four things HTEST-8 has the kit observe, it observes two today: the
requests the scripted gateway and the tool endpoint received, and the export.
The rows of the engine's server arrive with H.5, which builds the client of the
control protocol and the row server's fixture, and the requests of the browser
host arrive with H.9, which builds that host. Until then the scenario format has
no expectation about a row or about the browser host, and a scenario that states
a `rows` fixture is reported as `unsupported` for every driver, never as passed.

| Part                               | File                             |
| ---------------------------------- | -------------------------------- |
| Scripted gateway (HTEST-9)         | `src/gateway.rs`                 |
| The three wire formats of AGENT-21 | `src/wire.rs`                    |
| Tool endpoint (TOOL-40)            | `src/endpoint.rs`                |
| Scenario format and parser         | `src/scenario.rs`                |
| Expectations                       | `src/expect.rs`                  |
| Driver interface                   | `src/driver.rs`                  |
| Adapter for today's harness        | `src/today.rs`                   |
| Driver of the harness binary       | `src/binary.rs`                  |
| Table of tool names (HTEST-16)     | `src/names.rs`                   |
| Runner                             | `src/run.rs`                     |
| Comparison of two worlds           | `src/worlds.rs`                  |
| Interruption sweep (HTEST-15)      | `src/sweep.rs`                   |
| Harness time (HTEST-1)             | `src/clock.rs`                   |
| Toy harness for the kit's tests    | `src/toy.rs`                     |
| Coverage script (HTEST-11)         | `src/coverage.rs`                |
| Scenarios                          | `scenarios/*.json`               |
| Profiles scenarios start from      | `scenarios/profiles/*.json`      |
| Owed list and other checks         | `owed.json`, `other-checks.json` |

## Commands

Run each from `runtime/core`.

```sh
# The kit's own tests, and the coverage script as one of them. Needs no Deno.
cargo test --locked -p harness-kit

# The scenarios marked as kept, against today's harness. Needs Deno.
cargo test --locked -p harness-kit --test t_htest_7 -- --ignored
cargo run -p harness-kit -- run --today            # the same, one line each
cargo run -p harness-kit -- run --today NAME...    # the scenarios named

# Every scenario of the first tier against a harness binary.
cargo run -p harness-kit -- run --binary PATH

# The interruption sweep of the same scenarios, or of those named.
cargo run -p harness-kit -- sweep --binary PATH [NAME...]

# Run a command and record when it started and exited, as the `runsc` wrapper.
cargo run -p harness-kit -- wrap-runsc RECORD COMMAND [ARGUMENT...]

# The coverage script, with its counts.
cargo run -p harness-kit -- coverage

# Each scenario with its tier and whether today's harness has the behavior.
cargo run -p harness-kit -- list
```

`HARNESS_KIT_DENO` names the Deno binary when it is not the first `deno` on
`PATH`. `HARNESS_KIT_DUMP=DIRECTORY` writes each request the gateway received
and the events of each run into that directory, which is the quickest way to see
what a harness sent while writing a scenario. A scenario of two worlds writes
one set of files for each world, named `NAME-a-...` and `NAME-b-...`.

`run` takes one of `--today` and `--binary PATH`, and `--tier` takes 1, 2, or 3.

## A scenario

A scenario is one JSON file in `scenarios/`, named for what it states. JSON is
the format because a scenario embeds records of the records crate, a profile, a
tool descriptor, and a tool outcome, and those are defined and tested as JSON.

```json
{
  "title": "A call of a tool the session does not have gives the model a failure it can correct, and the run goes on",
  "tier": 1,
  "today": { "kept": true },
  "checks": {
    "clauses": ["AH-TOOL-5"],
    "requirements": ["AGENT-11", "AGENT-12", "AGENT-14"],
    "tests": ["T-AGENT-17"]
  },
  "profile": { "base": "base" },
  "gateway": {
    "format": "responses",
    "steps": [
      {
        "respond": {
          "message": {
            "calls": [{ "tool": "no_such_tool", "input": { "word": "rye" } }]
          }
        }
      },
      { "respond": { "message": { "text": "That tool does not exist." } } }
    ]
  },
  "actions": [
    {
      "turn": {
        "parts": [{ "role": "context", "text": "Use the bread tool." }]
      }
    }
  ],
  "expect": [
    { "requests": { "count": 2 } },
    {
      "request": {
        "number": 2,
        "ends_with": [
          {
            "call": {
              "tool": "no_such_tool",
              "arguments": [{ "pointer": "/word", "equals": "rye" }]
            }
          },
          { "output": { "tool": "no_such_tool" } }
        ]
      }
    },
    {
      "run": {
        "state": "completed",
        "message": { "equals": "That tool does not exist." }
      }
    }
  ]
}
```

A member the format does not define is refused, so a misspelled member cannot
turn an expectation off.

- **`title`** is one sentence that states the behavior.
- **`tier`** is 1, 2, or 3 (HTEST-14). The first tier needs no sandbox and runs
  for every pull request. The second needs a real `runsc`. The third checks a
  gateway adapter against recorded traffic.
- **`today`** says whether today's harness has the behavior (HTEST-16).
  `{ "kept": true }` is a claim that the scenario passes against today's
  harness, and T-HTEST-7 checks it. Otherwise the scenario names each
  requirement that changes the behavior and says what today's harness does:
  `{ "kept": false, "changed_by": ["AGENT-21"], "does": "..." }`. Both members
  are required of a scenario that is not kept.
- **`checks`** lists the clauses of the agent harness specifications and the
  requirements of modules 26 to 29 the scenario checks, and the tests of those
  modules it is a part of. List a clause or a requirement only where an
  expectation of the scenario fails when the behavior is absent: the coverage
  script counts what is listed. A scenario that checks a part of a requirement
  lists it, and the requirement keeps its entry in the owed list.
- **`profile`** names a profile of `scenarios/profiles/` and a JSON merge patch
  (RFC 7396) over it. The result is a `Profile` of the records crate.
- **`open`** is `{ "refused": true }` for a scenario that expects the harness to
  refuse the session when it is opened. Such a scenario states no action and no
  step of the gateway. It passes when the harness refuses with a class and the
  gateway received nothing.
- **`fixtures`** holds `endpoints`, the tool endpoints the kit serves, each with
  its descriptors and the outcome of each call; `profiles`, the named profiles
  of the configuration, each written as `profile` is; `sandbox`, the files of
  the workspace, each with its `text` or, for a file that is not text, its bytes
  as `base64`; and `rows`, the fixture of the row server, which no driver can be
  given yet. Each child profile the session's profile names has to be among
  `profiles`. An outcome with `"repeats_input": true` has the call's input, as
  JSON, added to the end of its text. An outcome with `"hold": true` is not
  given to the first request of its call: the endpoint holds that request with
  no outcome decided until the harness's process ends, and then closes its
  connection. The call took no effect, the endpoint holds nothing under its
  identifier, and a request of the call that arrives afterwards gets the
  outcome. For each endpoint the kit writes the address and the secret into the
  provider entry of the same name. The secret reaches the endpoint in an
  `Authorization` header of the `Bearer` scheme (TOOL-41).
- **`gateway`** is the script: the wire format the session's configuration
  states, and one step for each request, in turn. A step responds with a
  `message` (text, tool calls, and usage, written in the request's format), a
  `status` (an HTTP status and body), `raw` bytes, or `"drop"`, which closes the
  connection. `"hold": true` keeps the response until an action releases it. A
  step's `capture` takes a value from a tool output in its request, and a later
  response, of any of these kinds, writes it as `{{capture.NAME}}`. A capture
  with `"withheld": true` takes the handle the output's withheld view names
  (AGENT-27), found by the records crate's fixed text. A `message` states its
  `usage` as the counters the service reports: `input_tokens`, `output_tokens`,
  `cached_input_tokens`, `cache_write_tokens`, and `reasoning_tokens`, each
  written only where the scenario states it. A request the script does not
  expect fails the scenario, and so does a step no request reached.
- **`actions`** is what the kit does as the caller, in order: `turn` (start a
  turn and wait for the end of its run), `start`, `message`, `cancel`, `close`,
  `await_request`, `await_run_end`, `await_close` (wait until the harness has
  closed the connection of the request a held step received), `release`,
  `restart`, `kill`, `resolve`, and `await_call` (wait until a call of an
  endpoint has arrived). A fault is an action: `{ "restart": { "step": 2 } }`
  waits until the request of the held step 2 is in flight, kills the harness,
  expects that request a second time, and starts the harness again over the same
  store. `{ "kill": {} }` kills the harness and starts it again at once, with no
  request expected a second time; after an `await_call` of a call whose outcome
  holds it, the call is in flight at the kill. A prompt part has a `role`, a
  `text` or an `image`, an optional `label`, and optional `evidence`. An image
  is `{ "media_type": "image/png", "file": "loaf.png" }`, where `file` is a path
  of the sandbox fixture (AGENT-50). `{ "kit": { "subject": "..." } }` asks the
  kit to bind the part as the surface the session's configuration names. Each
  bound part is a capture of its own (AGENT-50). Two parts that state the same
  `capture` name in their evidence present one capture, which is how a scenario
  states a capture that is presented a second time, and `"no_capture": true`
  binds the part with evidence that names no capture. A part that states the
  role of a direct command and has no evidence is sent as it is (HTEST-10).
  `"refused": true` on a prompt expects the harness to refuse it, with a class.
- **`expect`** is the list of expectations, described below.

Every wait ends on the event it waits for: a request arriving at the gateway, a
call arriving at an endpoint, or the end of a run. No scenario states a time.

### What a model is shown

An expectation over a request reads the request as its wire format defines it,
and states it without identifiers and times (HTEST-16). The kit reads each of
the three formats into one view: the model, the tools offered, and the
conversation as messages, calls, and outputs, with each output paired to its
call. So the expectations of a scenario read the same in every format, and for
today's harness and for the binary. A scenario runs under the one format its
`gateway.format` states: a behavior to be checked under each format has one
scenario for each. Tool names are this design's. The table in `src/names.rs`
lists each name today's harness writes another way, and the kit applies it to
the script's calls and to the requests it reads.

| Expectation     | States                                                                                                                                                                                 |
| --------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `requests`      | How many requests the gateway received                                                                                                                                                 |
| `request`       | For request `number`: `model`, `tools` (`exactly`, `offers`, `omits`), items it `holds` in order, items it `ends_with`, items it `lacks`, texts it `lacks_text`, and `body` conditions |
| `every_request` | The same conditions, for each request                                                                                                                                                  |
| `events`        | Events the harness sent, in order, by `kind` and JSON Pointer conditions, events it did not send, and the `last` event                                                                 |
| `run`           | How a run ended: `state`, `message`, `limit`, `class`                                                                                                                                  |
| `endpoint`      | What an endpoint received: `effects` for each tool, `requests` in order, as `GET /health`, `calls`, `sends` (how many requests of each call arrived), `all_authorized`, `lacks_text`   |
| `export`        | Files of the export, and texts it holds or lacks                                                                                                                                       |
| `cursor`        | That a read of the events `after` the first N returns each later event once, in order: none, where N is the number of events                                                           |

A message item states its `role`, its text (`equals`, `contains`, `lacks`), and
its `images`, each as the URL the request holds: for an image sent with the
request, `data:MEDIA-TYPE;base64,BYTES`.

A `body` condition is a JSON Pointer into the request's body. It holds for one
format only, so use it for what the view leaves out.

A condition names a `pointer` and states one of: `equals`, a value; `contains`,
a text; `only`, the names an object's members are among; or `present`, whether
anything is there. A condition with `"present": false` states nothing else.

An event is the JSON the control protocol sends: `kind` and `body`, in the form
of `SentEvent`. The adapter for today's harness sends the members today's event
holds, so an expectation of a scenario marked as kept reads only those: the
kind, a tool's name and its outcome's `disposition/state`, a run's terminal
state and message, and token counts. The parser refuses a failure `class` in a
scenario marked as kept, since today's harness names its failures another way.

### Two worlds

A scenario with `worlds` runs twice (HTEST-12). The two worlds state the same
names and differ in exactly one value, the hidden one. A scenario writes a value
as `{{world.NAME}}`, and the kit compares the requests the gateway recorded in
the two runs byte for byte: all of them, or those `same_requests` lists.

Before it compares, the kit replaces each identifier the harness minted, which
the driver reports for every process of the session, and each time written as
RFC 3339, by the order of its first appearance in the compared requests of its
world: `<id:1>`, `<id:2>`, `<time:1>`. An identifier that appears twice in one
world therefore has to appear twice at the same places in the other. The kit
replaces no other value. The hidden value may hold no time and may not have the
form of an identifier (a UUID, or 32 or more hexadecimal digits), since the
replacement would hide it, and the parser refuses such a scenario.

Both worlds run in the same two directories, emptied between the runs, so a path
the harness writes into a request is the same text in both. Three kinds of
header are left out of the compared bytes, matched without regard to case:
`host`, `content-length`, and the headers a driver says its harness mints for
each run. Every other header is compared with its name as it was received.

## Running against today's harness

`src/today.rs` starts `runtime/cf-harness` with
`deno run -A --frozen src/loom-local-host-main.ts interactive`, speaks its chat
service over standard input and output, and points its gateway at the scripted
gateway. Nothing in `runtime/cf-harness` is changed for it. The adapter and the
`today` member of each scenario are deleted with today's harness.

The adapter gives today's harness a private home, a store in the run's own
directory, and a script in place of `runsc` that exits with 0. A turn therefore
starts on any machine, and no tool runs in a sandbox: a scenario that needs one
is of the second tier.

A profile member today's harness cannot be given makes the run `unsupported`,
which fails T-HTEST-7 for a scenario marked as kept. The adapter maps the model,
the limit on model requests, the enforcement mode, the loop tools, the tools of
built-in providers, and the child profiles. Today's harness holds its child
profiles itself, so the adapter takes one child profile, `default`, and only as
`scenarios/profiles/child.json` states it with the parent's enforcement mode. A
`start_session` the chat service refuses is a session refused at open, with the
service's error code as the class. Events are read from a position with
`list_events`. A turn has one prompt part that is text, and any number that are
images, which the adapter sends as the turn's `imageAttachments`.

Today's harness checks a child's return against a schema that the parent's
`delegate_task` call states, where this design takes the schema of the result
the child's profile owes (AGENT-42). For a child profile that owes one result
and states no reminder, the adapter writes that schema into each `delegate` call
of the script as `returnSchema` (`Driver::adapt_call`). The other limits, the
mounts, and the working directory cannot be given to today's harness, so the
adapter takes those of `scenarios/profiles/base.json` as given and reports a
profile that changes one of them as `unsupported`.

Today's chat service sends no event for an attempt of a model request and no
role for a prompt part, so no scenario marked as kept states either. Its
`turn_usage` event is a running total for the turn, and the end of a turn holds
the total with children and no figure without them, which the adapter writes as
the report's `usage/with_children`.

## Running against a harness binary

`src/binary.rs` is the driver of the harness's own binary. It reports every
scenario as unsupported until it holds a client of the control protocol. Its
`Driver` and `Session` implementations are what a binary has to be driven
through: start the binary with a configuration that names the scripted gateway
and its format under the profile's gateway name, open a session with the
profile, send prompt parts, return the events in the control protocol's JSON,
return the export, kill the process, and start it again over the same store.

The kit is a surface of RUN-26 (HTEST-10). H.5, which builds the control
protocol, has these things to add to this driver:

- It makes a key for each run, and writes the binary's configuration so that it
  names the kit as a surface with that key.
- It binds each prompt part whose `evidence` is `kit` with the key, in the form
  of evidence the records crate defines, and sends a part with the role of a
  direct command and no evidence unbound. The kit defines no form of signature
  of its own.
- It makes each bound part's evidence with `driver::Captures::evidence`, which
  writes the records crate's record with the identifier of the part's capture
  (AGENT-50): a new one for each part, the same one for the parts of a session
  that state one `capture` name, and none for a part that states `no_capture`.
- It sends the session's profile with `session.open`, together with each profile
  of `Setup::profiles`, which are the child profiles it names (RUN-13).
- It sends a prompt part that states an `image` as the records crate writes an
  image part, with the bytes of the fixture file the part names.
- It returns `DriverError::Refused` with the class when the binary refuses
  `session.open`.
- It implements `Session::events_from` with a read of the events from a
  position.
- It reports, through `identifiers`, each identifier the binary minted, which
  the control protocol returns, for the comparison of two worlds.
- For the interruption sweep it passes `Setup::halt_after_events` to the first
  process it starts as the store's `halt_after_events`, returns true from
  `Driver::halts_after_events`, and reports from `Session::halted` whether that
  process has exited. `Session::start_again` starts a process without the
  option.

`src/toy.rs` is a small harness inside the tests' process. The kit's tests of
its runner use it, with one behavior broken at a time, to show that a scenario
fails when the behavior it states is absent.

## The interruption sweep

`sweep` runs a scenario with no interruption, and then once for each event the
session's store held at the end of that run (HTEST-15). In the run for event N
the harness ends its own process when its store holds N events, the kit starts
it again over the same store, and the run goes on. Nothing outside a harness
sees the moment it stores an event, which is why the harness ends itself: a
driver says through `halts_after_events` whether its harness can, and a sweep of
a harness that cannot is `unsupported`. Today's harness cannot.

During such a run the runner starts the harness again whenever its process has
ended. A request held at the gateway when the process ended is expected a second
time. Prompt parts and a close the harness ended in are sent again unless the
store holds their event.

After each interrupted run the sweep compares, with the run that was not
interrupted:

- the events, with identifiers and times replaced by the order of their first
  appearance;
- how many times each tool of each endpoint took effect, where a call sent again
  under the same identifier is one effect;
- each file of the export, line by line.

A resume stores no event of its own, so the events of a run that was resumed are
those of a run that was not, apart from the outcomes of calls that were
interrupted (AGENT-47). The events are therefore compared for equality, and a
`tool-call-outcome` that failed with the class `interrupted` may stand where the
other run has the outcome of the same call: the two records state the same
`call`, `response`, `ordinal`, `tool`, `provider`, `effect`, and `input`, with
identifiers replaced as above. The rows of the engine's server are compared once
a driver can be given a row server.

A scenario of two worlds is swept in each. At each boundary the two interrupted
runs are also compared with each other, as `run` compares the two worlds
(HTEST-12).

The kit's tests sweep the toy harness, which stores each event together with the
state it stands for. A call of an endpoint that has no outcome when the toy
starts again over its store is resumed as AGENT-47 says, whether or not it was
sent, since nothing is stored when a call starts. Defects of its resume fail the
sweep: one that sends a finished call again, one that loses the last stored
event, and one that places an identifier by what a child read once the harness
has been started again, which only the comparison of the two worlds finds.

## Harness time

`clock::harness_time` gives the harness time of a span (HTEST-1): the span's
length less the time in which the harness waited on something else. Waits that
overlap are subtracted once, and a wait counts for the part of it inside the
span. A wait is a start and an end on the kit's clock, which every wait shares:

- the scripted gateway and each tool endpoint record when a request arrived and
  when it ended: when its response was written, or, for a request that got no
  response, when the harness closed its connection or the server closed it
  (`Gateway::waits`, `Endpoint::waits`);
- `wrap-runsc RECORD COMMAND [ARGUMENT...]` runs a command with its own standard
  input, output, and error, returns the command's exit code, or 128 and the
  signal's number for a command a signal ended, and appends one line of JSON to
  `RECORD` when the command has exited:

  ```json
  {
    "started": "1765800000000000000",
    "exited": "1765800000250000000",
    "status": 0,
    "arguments": ["run", "--bundle", "b"]
  }
  ```

  `started` and `exited` are nanoseconds since the Unix epoch, written as
  decimal text. `status` is absent for a command a signal ended. A harness under
  measurement is given the wrapper as its `runsc` command.

`clock::runsc_waits` reads such a file, and places each record on the clock of
the kit's own process. Each run reports its time in `Ran::time`, over the span
from before the harness is started until the scenario's last action has ended.
The waits of a run are the gateway's, each endpoint's, and, where
`Options::runsc_record` names the wrapper's file, each command the wrapper ran.
No scenario of the first tier measures a target of module 29: the measurements
are the work of the packages that own them.

## The owed list

`cargo run -p harness-kit -- coverage` reads the clauses of
`docs/specs/agent-harness/`, the requirements of modules 26 to 28, the coverage
table of module 29, and the scenarios. Each clause and requirement is in one of
three states:

- a scenario lists it;
- `other-checks.json` states the check that covers it, for what no scenario can
  check, such as a search of a crate's source;
- `owed.json` names the work package of the harness lane that owes its scenario,
  with the tests the scenario is a part of.

An owed entry may stand beside scenarios that list the same clause or
requirement: those scenarios check a part of it, and the entry says a package
still owes the rest (HTEST-11). An entry's `rest` names a part the kit cannot
state yet and what the kit or the records crate lacks for it, and the script
lists the entries that have one. The package that lands the scenarios for the
rest removes the entry, and the gate for the cutover requires the list to be
empty. An entry of `other-checks.json` may not stand beside a scenario, since it
is for what no scenario can check.

The script reports three counts: listed by a scenario and not owed, listed and
owed, and owed only, the last two by work package. It fails on a clause or
requirement with no scenario, no stated other check, and no entry; on an entry
for something no specification states; on a duplicate or malformed entry; on an
other check for something a scenario lists; and on a clause missing from the
table of module 29.
