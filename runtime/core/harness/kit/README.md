# harness-kit

The conformance kit of the agent harness
([module 29](../../../../docs/specs/compiled-row-runtime/29-harness-targets-and-conformance.md),
HTEST-8 to HTEST-16). It runs a harness as a separate process against a scripted
model gateway and the kit's own tool endpoint, and checks what the harness sent
and reported. It links `harness-records` and no other crate of the harness.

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
| Runner and paired worlds           | `src/run.rs`                     |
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

# The coverage script, with its counts.
cargo run -p harness-kit -- coverage

# Each scenario with its tier and whether today's harness has the behavior.
cargo run -p harness-kit -- list
```

`HARNESS_KIT_DENO` names the Deno binary when it is not the first `deno` on
`PATH`. `HARNESS_KIT_DUMP=DIRECTORY` writes each request the gateway received
and the events of each run into that directory, which is the quickest way to see
what a harness sent while writing a scenario.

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
  `{ "kept": false, "changed_by": ["AGENT-21"], "does": "..." }`.
- **`checks`** lists the clauses of the agent harness specifications and the
  requirements of modules 26 to 29 the scenario checks, and the tests of those
  modules it is a part of. List a clause or a requirement only where an
  expectation of the scenario fails when the behavior is absent: the coverage
  script counts what is listed.
- **`profile`** names a profile of `scenarios/profiles/` and a JSON merge patch
  (RFC 7396) over it. The result is a `Profile` of the records crate.
- **`fixtures`** holds `endpoints`, the tool endpoints the kit serves, each with
  its descriptors and the outcome of each call; `sandbox`, the files of the
  workspace; and `rows`, the fixture of the row server. For each endpoint the
  kit writes the address and the secret into the provider entry of the same
  name.
- **`gateway`** is the script: the wire format the session's configuration
  states, and one step for each request, in turn. A step responds with a
  `message` (text, tool calls, and usage, written in the request's format), a
  `status` (an HTTP status and body), `raw` bytes, or `"drop"`, which closes the
  connection. `"hold": true` keeps the response until an action releases it. A
  step's `capture` takes a value from a tool output in its request, and a later
  response writes it as `{{capture.NAME}}`. A request the script does not expect
  fails the scenario, and so does a step no request reached.
- **`actions`** is what the kit does as the caller, in order: `turn` (start a
  turn and wait for the end of its run), `start`, `message`, `cancel`, `close`,
  `await_request`, `await_run_end`, `release`, `restart`, and `resolve`. A fault
  is an action: `{ "restart": { "step": 2 } }` waits until the request of the
  held step 2 is in flight, kills the harness, expects that request a second
  time, and starts the harness again over the same store. A prompt part has a
  `role`, a `text`, an optional `label`, and optional `evidence`.
  `{ "kit": { "subject": "..." } }` asks the kit to bind the part as the surface
  the session's configuration names. `"refused": true` on a prompt expects the
  harness to refuse it.
- **`expect`** is the list of expectations, described below.

Every wait ends on the event it waits for: a request arriving at the gateway, a
call arriving at an endpoint, or the end of a run. No scenario states a time.

### What a model is shown

An expectation over a request reads the request as its wire format defines it,
and states it without identifiers and times (HTEST-16). The kit reads each of
the three formats into one view: the model, the tools offered, and the
conversation as messages, calls, and outputs, with each output paired to its
call. So one scenario holds for every format, and it holds for today's harness
and for the binary. Tool names are this design's. The table in `src/names.rs`
lists each name today's harness writes another way, and the kit applies it to
the script's calls and to the requests it reads.

| Expectation     | States                                                                                                                                                                                 |
| --------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `requests`      | How many requests the gateway received                                                                                                                                                 |
| `request`       | For request `number`: `model`, `tools` (`exactly`, `offers`, `omits`), items it `holds` in order, items it `ends_with`, items it `lacks`, texts it `lacks_text`, and `body` conditions |
| `every_request` | The same conditions, for each request                                                                                                                                                  |
| `events`        | Events the harness sent, in order, by `kind` and JSON Pointer conditions, and events it did not send                                                                                   |
| `run`           | How a run ended: `state`, `message`, `limit`, `class`                                                                                                                                  |
| `endpoint`      | What an endpoint received: `effects` for each tool, `calls`, `all_authorized`, `lacks_text`                                                                                            |
| `export`        | Files of the export, and texts it holds or lacks                                                                                                                                       |

A `body` condition is a JSON Pointer into the request's body. It holds for one
format only, so use it for what the view leaves out.

An event is the JSON the control protocol sends: `kind` and `body`, in the form
of `SentEvent`. The adapter for today's harness sends the members today's event
holds, so an expectation of a scenario marked as kept reads only those: the
kind, a tool's name and its outcome's `disposition/state`, a run's terminal
state and message, and token counts. The parser refuses a failure `class` in a
scenario marked as kept, since today's harness names its failures another way.

### Two worlds

A scenario with `worlds` runs twice (HTEST-12). The two worlds give different
values to the same names, a scenario writes a value as `{{world.NAME}}`, and the
kit compares the requests the gateway recorded in the two runs byte for byte:
all of them, or those `same_requests` lists. Before it compares, it leaves out
what differs between any two runs: the `host` and `content-length` headers, the
headers a driver says its harness mints for each run, the identifiers a driver
reports for the run, and times written as RFC 3339.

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
built-in providers, and the child profiles. A turn has one prompt part.

## Running against a harness binary

`src/binary.rs` is the driver of the harness's own binary. It reports every
scenario as unsupported until it holds a client of the control protocol. Its
`Driver` and `Session` implementations are what a binary has to be driven
through: start the binary with a configuration that names the scripted gateway
and its format under the profile's gateway name and names the kit as a surface
that binds direct commands, open a session with the profile, send prompt parts,
return the events in the control protocol's JSON, return the export, kill the
process, and start it again over the same store.

`src/toy.rs` is a small harness inside the tests' process. The kit's tests of
its runner use it, with one behavior broken at a time, to show that a scenario
fails when the behavior it states is absent.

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

The script fails on a clause or requirement in none of the three states, on an
entry for something no specification states, and on an owed entry whose clause
or requirement a scenario now lists. The last rule means the list only gets
shorter: the change that adds a scenario removes the entries it covers.
