---
status: historical
created: 2026-08-04
archived: 2026-12-19
reason: "Describes APIs of the retired Cell runtime."
---

# LLM Testing

## Overview

LLM-powered patterns have test coverage at four layers:

1. **Client guard** — `LLMClient` blocks live LLM calls in test environments
2. **Server-side tests** — toolshed route logic (model resolution, JSON mode,
   tool conversion)
3. **Runner smoke tests** — full pattern-to-mock-response path
4. **Pattern tests** — `cf test` answers every model request a pattern test
   makes from the answers the test states in its `llmMocks` export

## Test-environment guard

`base/llm/src/client.ts` includes a test-environment check (evaluated once
at module load) which detects:

- `CI=true` (CI runners)
- `ENV=test` (set by `deno task test` in llm, runner, and toolshed packages)

The guard throws before any `fetch` call when running in a test environment
without mock mode enabled:

```
LLMClient: live LLM calls are blocked in test environments.
Use enableMockMode() and addMockResponse() to set up mocks.
```

When mock mode is enabled via `enableMockMode()`, the mock interception runs
first and the guard is never reached.

A client constructed with a `fetch` of its own, as in
`new LLMClient(fakeFetch)`, sends its requests through that function. The
guard refuses only the global `fetch`, so it lets such a client through; a
test that hands a client the global `fetch` is refused like any other.
`base/llm/src/client.test.ts` tests the client's request and response
handling that way.

## Responders

Mock mode is one case of a more general hook. While a responder is installed
with `setLLMResponder()`, every request any `LLMClient` in the process makes
goes to it, and none reaches the guard or the network. A responder implements
`LLMResponder`: a `sendRequest()` that receives the request, the streaming
callback, and the abort signal, and a `generateObject()`. The JSON-transport
checks on schemas run before the responder sees a request.

`enableMockMode()` installs the mock catalog below as the responder, and
`disableMockMode()` removes it. `cf test` installs one of its own for each
pattern test (`runtime/cli/lib/llm-mock.ts`), which answers from the test's
`llmMocks` and fails the test for a request none of them answers;
[Pattern Testing](../../common/workflows/pattern-testing.md#model-requests) says
how a test states them.

## Writing tests that use LLM

```ts
// Shown at module scope.
import {
  enableMockMode,
  addMockResponse,
  addMockObjectResponse,
  clearMockResponses,
  resetMockMode,
} from "@commonfabric/llm/client";

// Enable once at module level
enableMockMode();

// In beforeEach, clear previous mocks
beforeEach(() => clearMockResponses());

// Register mock responses with matchers
addMockResponse(
  (req) => req.messages.some(m =>
    typeof m.content === "string" && m.content.includes("hello")
  ),
  { role: "assistant", content: "Hi!", id: "mock-1" },
);

// For generateObject (no tools path). `req.schema` is a `JSONSchema`, which
// includes the boolean schemas `true` and `false`, so narrow before reading a
// keyword off it.
addMockObjectResponse(
  (req) => typeof req.schema === "object" && req.schema.type === "object",
  { object: { name: "Alice" }, id: "mock-2" },
);
```

Mock responses are **one-time use** — they're consumed when matched.

## Testing the toolshed route against a mock model

The mock mode above intercepts the client's `fetch`, so it never reaches the
route handler. To exercise the route's own handling of a response — an empty
answer, a provider that turns the request down, a stream that stops early —
drive `generateText` with a stand-in language model instead.

`generateText` and `generateObject` take the model registry to resolve the
request's model from, and `createLLMRouter()` in `llm.router.ts` builds the
routes over a registry and a response cache. A test builds a registry of its
own with `createModelRegistry()` from
`runtime/toolshed/routes/ai/llm/models.ts`, with no provider keys and no
gateway, registers its stand-in model, and passes that registry along.
`runtime/toolshed/test/fixtures/llm-models.ts` holds the helpers the route
tests share:

```ts
// Shown for illustration only.
const models = registryWith(
  "mock:test-model",
  new MockLanguageModelV4({ doStream: { stream } }),
);
await generateText({ model: "mock:test-model", messages }, models);
```

The registry takes the `fetch` its providers send through, gateway discovery
included, so `routes/ai/llm/models.test.ts` drives discovery, its failures,
and the choice of the `default` model with a `fetch` of its own and no
network.

Two properties of the AI SDK shape what these tests can assert.

A request that fails **after it has started** does not reject. The SDK reports
it as an `{ type: "error", error }` part carried inside the response stream and
passes it to the `onError` callback. Reading only `textStream` therefore yields
an empty response and no sign of the failure, so a test that wants to see the
provider's complaint has to look at what the route does with `onError`, not at
whether `streamText` threw.

The SDK retries a failure it considers retryable — a 408, 409, 429, or any 5xx
— sleeping between attempts, and reports the exhausted attempts wrapped in a
`RetryError` that carries no status of its own. Both routes ask for a single
attempt with `maxRetries: 0`, so a mock can fail with any status and the
failure comes straight back. A test that sets its own `maxRetries` gets the
sleeps and the wrapper too.

## Conversation Fixtures

For multi-turn or complex LLM interactions, use **conversation fixtures** —
declarative JSON files that queue responses sequentially instead of writing
inline `addMockResponse()` calls.

### Fixture format

```jsonc
// runtime/runner/test/fixtures/my-conversation.json
{
  "description": "Two-turn chat with tool call",
  "responses": [
    {
      "type": "sendRequest",
      "expectRequest": {
        "messagesContain": ["hi"],
        "messageCount": 1
      },
      "response": {
        "role": "assistant",
        "content": "Hello!",
        "id": "turn-1"
      }
    },
    {
      "type": "sendRequest",
      "response": {
        "role": "assistant",
        "content": [
          {
            "type": "tool-call",
            "toolCallId": "call_1",
            "toolName": "lookup",
            "input": { "query": "weather" }
          }
        ],
        "id": "turn-2-tool"
      },
      "expectRequest": {
        "hasTools": ["lookup"]
      }
    },
    {
      "type": "sendRequest",
      "response": {
        "role": "assistant",
        "content": "It's sunny!",
        "id": "turn-2-final"
      }
    }
  ]
}
```

Supported entry types: `"sendRequest"` and `"generateObject"`.

### Optional assertions

Each entry can include an `expectRequest` object to validate the request:

| Field | Description |
|-------|-------------|
| `messageCount` | Request has exactly this many messages |
| `messagesContain` | Each string appears in at least one message (strings may match different messages) |
| `lastMessageContains` | Last message content contains this string |
| `hasTools` | Request includes these tool names |
| `systemContains` | System prompt contains this string |

### Loading fixtures in tests

```ts
import {
  clearMockResponses,
  loadConversationFixture,
  loadConversationFixtureFile,
} from "@commonfabric/llm/client";

// From a file
await loadConversationFixtureFile("test/fixtures/my-conversation.json");

// Or inline
loadConversationFixture({
  responses: [
    {
      type: "sendRequest",
      response: { role: "assistant", content: "Hi!", id: "1" },
    },
  ],
});
```

Both functions enable mock mode automatically. Call `clearMockResponses()`
in `beforeEach` to reset between tests.

## Test files

| File | What it tests |
|------|--------------|
| `base/llm/src/client.test.ts` | Guard behavior, mock mode API, responders, fixture loading |
| `runtime/cli/test/llm-mock.test.ts` | Reading a pattern test's `llmMocks` and answering from them |
| `runtime/cli/test/test-runner-llm-mocks.test.ts` | `cf test` answering requests, and failing a test for an unanswered request |
| `runtime/toolshed/routes/ai/llm/generateText.test.ts` | JSON mode config, response cleaning, failure reporting against a mock model |
| `runtime/toolshed/routes/ai/llm/generateObject.test.ts` | Model resolution, error paths |
| `runtime/toolshed/routes/ai/llm/llm.status.test.ts` | The HTTP status a failed generation answers with, through the real router |
| `runtime/toolshed/routes/ai/llm/errors.test.ts` | Sorting a failure into a status, including shapes the routes cannot produce |
| `runtime/runner/test/llm-pattern-smoke.test.ts` | generateText, generateObject, and tool-calling through runtime |
| `runtime/runner/test/llm-conversation-fixture.test.ts` | Multi-turn conversations and tool chains via fixtures |

## Running tests

```bash
# LLM client tests (guard + mock + fixtures)
cd base/llm && deno task test

# Toolshed server tests
cd runtime/toolshed && deno task test

# Runner tests (includes smoke tests + fixture tests)
cd runtime/runner && deno task test
```

## Related documentation

- [TESTING.md](../../development/TESTING.md) — running the suites and the general unit and
  integration test structure.
- [COVERAGE.md](../../development/COVERAGE.md) — how the runtime coverage these tests produce feeds
  the coverage trend. Of `base/llm`, `runtime/toolshed` and
  `runtime/runner`, only `base/llm` carries a measured set, so only its
  tests feed the measured-set gate.
