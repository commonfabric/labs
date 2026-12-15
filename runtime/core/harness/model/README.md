# harness-model

The model gateway of the agent harness
([module 26](../../../../docs/specs/compiled-row-runtime/26-agent-harness.md),
AGENT-20 to AGENT-25). It implements the loop's `Gateways` and `Gateway`: it
turns the loop's model request into a request to a model service and the
service's response back. It links `harness-loop` and `harness-records`, and
`harness-kit` for its tests alone.

| Part                                             | File                 |
| ------------------------------------------------ | -------------------- |
| Configuration of gateways (AGENT-6, AGENT-21)    | `src/config.rs`      |
| The gateways of a configuration                  | `src/gateways.rs`    |
| One model at one gateway, both adapters          | `src/gateway.rs`     |
| The Responses format and the Codex stream        | `src/responses.rs`   |
| The chat completions format                      | `src/chat.rs`        |
| What the formats share when a context is written | `src/render.rs`      |
| Failures and their retry classes (AGENT-17)      | `src/failure.rs`     |
| Usage and cost estimates (AGENT-23)              | `src/usage.rs`       |
| The credential file (RUN-21)                     | `src/credentials.rs` |
| The Codex sign-in and its renewal                | `src/sign_in.rs`     |
| Secrets and their removal from text              | `src/secret.rs`      |
| One request on one connection                    | `src/http.rs`        |
| Server-sent events                               | `src/sse.rs`         |
| Recorded traffic (T-HTEST-6)                     | `src/recording.rs`   |
| Recordings                                       | `recordings/`        |
| The program that makes a recording               | `examples/record.rs` |

## Configuration

`ModelGateways::new` takes a `Configuration`, the path of the credential file,
and an `Environment` that supplies the variables and the clock. The crate holds
no address, no model name, and no price: each is in the configuration.

```json
{
  "gateways": {
    "main": {
      "adapter": "openai-compatible",
      "format": "responses",
      "address": "https://gateway.example",
      "service": { "confidentiality": [], "integrity": [] },
      "credential": { "kind": "api-key", "variable": "MODEL_GATEWAY_KEY" },
      "models": {
        "example-large": {
          "context_tokens": 400000,
          "reasoning_efforts": ["low", "medium", "high"],
          "compaction": true
        }
      },
      "prices": {
        "name": "example-list",
        "version": "2026-12",
        "currency": "USD",
        "models": {
          "example-large": {
            "input": 2.5,
            "output": 15,
            "cache_read": 0.25,
            "cache_write": 3.125
          }
        }
      }
    },
    "codex": {
      "adapter": "codex",
      "format": "codex-responses",
      "address": "https://codex.example",
      "service": { "confidentiality": [], "integrity": [] },
      "credential": { "kind": "sign-in" },
      "sign_in": {
        "address": "https://sign-in.example",
        "client_id": "app_example"
      },
      "models": {
        "example-codex": {
          "native_tools": {
            "web_search": {
              "tool": { "type": "web_search", "external_web_access": true },
              "destination": { "confidentiality": [], "integrity": [] }
            }
          }
        }
      }
    }
  }
}
```

The adapter `openai-compatible` speaks the formats `responses` and
`chat-completions`. The adapter `codex` speaks `codex-responses`. A profile's
`model.gateway` names an entry and its `model.model` names one of the entry's
models. The controls a profile may state are `reasoning_effort` and
`max_output_tokens`, and for the two Responses formats `verbosity`.

A credential is `none`, an `api-key` from a variable or from the credential
file, or a `sign-in` whose tokens are in the credential file. The credential
file holds, for each owner and each entry, one credential and the origin it may
be sent to. The file is readable by its owner alone, and a file that is not is
refused.

## Tests

Run each from `runtime/core`.

```sh
cargo test --locked -p harness-model
```

`tests/formats.rs`, `tests/failures.rs`, and `tests/credentials.rs` run the
adapters against the kit's scripted gateway and against servers the tests start
on a loopback address. No test sends a request anywhere else, and every
credential in them is made up.

## Recorded traffic

`tests/t_htest_6.rs` replays each file under `recordings/<format>/`. A recording
is one JSON object:

| Member     | Holds                                                                                                 |
| ---------- | ----------------------------------------------------------------------------------------------------- |
| `about`    | What the recording shows                                                                              |
| `origin`   | `recorded` from a model service, or `constructed` by hand                                             |
| `source`   | The test or document a constructed response was taken from, or the service and date of a recorded one |
| `format`   | The wire format                                                                                       |
| `entry`    | Members of the gateway entry the replay sets, such as `stream`                                        |
| `request`  | What the adapter is asked to send: model, instructions, tools, context                                |
| `path`     | The path the request goes to                                                                          |
| `sent`     | The body of the request the adapter writes                                                            |
| `response` | The status, the headers that matter, and the body as `json`, `events`, or `text`                      |
| `expect`   | The text, calls, parts, counters, and failure the adapter reads                                       |

The test asks the adapter for `request`, serves `response` from a loopback
address, and compares the body the adapter wrote with `sent` and what it read
with `expect`. It also compares each counter of `expect` with the usage object
of `response`, so a counter the service did not report cannot appear and cached
tokens cannot be added to or taken from the input tokens.

Every recording in the tree is `constructed`: its response is taken from the
tests of `runtime/cf-harness` or from the kit, and `source` names the place.

When the adapter's request changes on purpose, rewrite the `sent` and `expect`
members and read the diff:

```sh
HARNESS_MODEL_UPDATE_RECORDINGS=1 cargo test -p harness-model --test t_htest_6
```

To replace a constructed recording with one a service returned, run the
recording program by hand. It sends one request to the gateway its configuration
names, and that request is billed.

```sh
cargo run -p harness-model --example record -- \
  --configuration gateways.json \
  --credentials ~/.config/harness/credentials.json \
  --request harness/model/recordings/responses/message.json \
  --source "the deployment's gateway, 2026-12-15" \
  --out harness/model/recordings/responses/message.json
```

The program writes no credential into the file, and leaves out the identifiers
and times of the response (HTEST-16). Read the file before committing it: it
holds whatever the model wrote.
