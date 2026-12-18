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
| The evidence of a search a service ran           | `src/evidence.rs`    |
| The credential file (RUN-21)                     | `src/credentials.rs` |
| The Codex sign-in and its renewal                | `src/sign_in.rs`     |
| Secrets and their removal from text              | `src/secret.rs`      |
| HTTP/1.1 transport and idle connection pool      | `src/http.rs`        |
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
      "attribution": true,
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
      "attribution": false,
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
`max_output_tokens`, and for the two Responses formats `verbosity`,
`cache_affinity_key`, and `prompt_cache_key`.

To share a prompt cache across sessions with a common prefix, set
`model.controls.cache_affinity_key` to the same string in each profile.
`prompt_cache_key` is an alias. If both are set, `cache_affinity_key` wins. Each
supplied key must be nonempty, use only printable ASCII characters, and have no
leading or trailing ASCII whitespace. The default is the session identifier. The
adapter shortens keys over 64 bytes to a prefix and a SHA-256 suffix. It sends
the key as `prompt_cache_key` in the Responses request and as the Codex
`session-id` header. The session's identity and attribution stay the same.

A credential is `none`, an `api-key` from a variable or from the credential
file, or a `sign-in` whose tokens are in the credential file. The credential
file holds, for each owner and each entry, one credential and the origin it may
be sent to. The file, its lock, and their directory belong to the user the
harness runs as. No other user may open the file or change the directory, and
none of the three is a link. One that is otherwise is refused. On a system other
than Unix the harness cannot check this and refuses every credential file. A
gateway whose credential is `none` or comes from a variable never opens the file
and works on any system. A credential is sent to its origin alone, over a
connection that follows no redirect and that is encrypted unless the address is
the loopback address or the entry states `plaintext` (AGENT-22).

A request carries the session's attribution as headers only when its entry
states `"attribution": true`. An entry that does not state it sends none,
whichever its adapter (AGENT-24).

### Compaction by the service

A model's `compaction` is off unless its entry states it. With it on, a
replacement of the context is a request to `/v1/responses/compact`, and the
items of the response replace the context in their order. A message the service
retained has to be one the request held, with its role, or the attempt fails. A
part of the prompt that the loop still sends stands once in the next request, in
the place the service gave it. The request and the reading of its response
follow the service's public description. No recording of a real response has
checked them, so a deployment records one with the program under
[Recorded traffic](#recorded-traffic) and adds it to `recordings/responses/`
before it states `compaction` for a model.

### Sign-in

`ModelGateways::sign_in` returns the sign-in service of an entry. A sign-in in a
browser is `authorization`, which binds a listener and returns the page a person
opens, then `Authorization::receive`, which waits for the browser to come back,
then `exchange`. The listener is bound to the loopback address alone, at the
entry's `sign_in.callback_port`: absent, the port the sign-in service knows for
the client, and with `0`, any free port. It reads the one path of the redirect,
takes a code only from a request that carries the state the sign-in started
with, and refuses every other request without ending the wait. The caller bounds
the wait. A sign-in with a device code is `device_code` and `device_poll`.

When a gateway refuses the token of a sign-in with a status of 401, the adapter
renews the sign-in for the same account and returns a failure that lets the
request be sent again at once. A token that came from a renewal and is refused
in its turn is not renewed again, and that refusal fails the run (AGENT-17).

## Failures

Each `send` is one attempt. A failure whose `retry_after_ms` is present may be
sent again after that many milliseconds, and any other fails the run. Every
failure has the class `gateway`, with four exceptions. A refused credential has
the class `credential-refused` (`CREDENTIAL_REFUSED`), whether or not the
request may be sent again after a renewal. A response the service cut at its
limit of output has the class `output-limit` (`OUTPUT_LIMIT`) and is not sent
again (AGENT-20). An attachment that cannot be read keeps the class of the fault
that read it.

A response that repeats the API key, the access token, or the refresh token it
was sent, in anything the loop would store or show, fails with the class
`credential-repeated` (`CREDENTIAL_REPEATED`) and is not sent again (RUN-21).
The end of a stream's text is kept from its followers for as long as it could be
the start of one of them. A secret shorter than 16 bytes is not looked for in a
successful response, because a placeholder key such as `dummy` would match
ordinary text. What a failure says and what a tap is shown is redacted for a
secret of any length.

A response that names a more specific model than the selected one, such as a
dated variant, is the selected model's response. The response states the name in
`model`, and its usage states it in `observed_model` beside the selected one
(AGENT-20).

A response with no text and no tool call is returned as a response. Whether it
is a failed attempt is the loop's decision (AGENT-17).

## Evidence of a search

`native_evidence` holds what a search the service ran returned:
`{"search_calls": [...], "sources": [{"url", "title"}]}`. The calls are the
service's `web_search_call` items as it wrote them, and the sources are the
public web addresses the response cites, each once. Calls and sources are each
bounded to 128 KiB, and sources to 256. An item that does not fit is left out
whole, and `omitted` counts those. The evidence goes to no request. What the
service needs back is in the continuation.

A chat completions response states its sources in the `annotations` of its
message. That form follows the public description of the format, and no
recording of a real response has checked it.

## Images of a prompt

An image of a prompt part is sent as the format's image part in a message of the
user. A file cannot be written as a string inside an object, so an image of a
quoted part follows an object of the adapter in the same message, whose note
says that the files after it are quoted material (AGENT-20). An image that
cannot be read fails the attempt before any request.

### A machine that sleeps

The Codex adapter of `runtime/cf-harness` watches for the machine sleeping while
a request is open. It reads the wall clock and the monotonic clock every ten
seconds, and when the wall clock has run ahead by more than ten seconds it ends
the attempt as an interrupted stream, which its retry schedule sends again. It
does so because a service may close a connection while the machine sleeps, and a
read of that connection after the wake receives nothing and no error.

This crate has no such watch. A request that is open across a sleep ends when
the gateway has sent nothing for the entry's `bounds.idle_ms`, counted in time
the machine is awake, as a failure that may be sent again. The default of
`idle_ms` is ten minutes. The binary decides whether to add a watch, or to state
a shorter `idle_ms` for a harness that runs on a machine that sleeps.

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
| `expect`   | The text, calls, parts, counters, model, evidence, and failure the adapter reads                      |

The test asks the adapter for `request`, serves `response` from a loopback
address, and compares the body the adapter wrote with `sent` and what it read
with `expect`. It also compares each counter of `expect` with the usage object
of `response`, so a counter the service did not report cannot appear and cached
tokens cannot be added to or taken from the input tokens.

Every recording in the tree is `constructed`. The `source` member names the
test, service documentation, or synthetic transcript it follows.

Two upstream streams under `recordings/` are paired with the traffic of a
compatible gateway. The replay compares text deltas, tool arguments and usage
across each pair. For
[Anthropic Messages](https://platform.claude.com/docs/en/build-with-claude/prompt-caching),
the Chat Completions entry counts cache reads and writes beside input and takes
the
[cumulative output count](https://platform.claude.com/docs/en/build-with-claude/streaming).
For [Gemini GenerateContent](https://ai.google.dev/api/generate-content), the
Responses entry keeps the candidate count separate from thoughts and uses the
service's total for the context. In
[OpenAI Responses](https://developers.openai.com/api/docs/guides/agents-api/observability),
cached input and reasoning are included in input and output respectively. These
tests use the configured gateway formats of AGENT-21 throughout.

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

The program checks its options, the request, and the configuration before it
sends anything, and takes the recording's `entry` from the configuration. The
secrets of the attempt are removed from the exchange, with the identifiers and
times of the response (HTEST-16). A request that holds the credential is refused
before it is sent, whatever the credential's length. An exchange with no
response, or with a response that repeats the credential, is not written. Read
the file before committing it: it holds whatever the model wrote.
