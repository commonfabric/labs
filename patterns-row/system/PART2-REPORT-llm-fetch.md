# System model and HTTP patterns · Wave 77a

At `3572a17cb6`, one independent pattern,
[listPatternIndex](common-fabric/list-pattern-index.ts), has a passing
[native suite](common-fabric/pattern-index-default.test.ts). **Six passed, zero
failed at each of seeds 0 and 42.** None of the nine targets has whole-pattern
parity. One of ten original test files has a complete counterpart. No original
assertion, policy or input is waived.

## Original test coverage

Counts refer to assertion steps in the original `[TESTS]` arrays, including
repeated checks. The last column counts retained native cases per seed. A dash
means no runnable counterpart. Temporary probes do not count.

| Target and original test                                                                          | Status  | Covered steps | Native pass/fail |
| ------------------------------------------------------------------------------------------------- | ------- | ------------: | ---------------: |
| [Chatbot](../../patterns/system/chatbot/chatbot.test.tsx)                                         | Blocked |           0/4 |                — |
| [Suggestion](../../patterns/system/suggestion/suggestion.test.tsx)                                | Blocked |          0/10 |                — |
| [Quick Capture](../../patterns/system/quick-capture/quick-capture.test.tsx)                       | Blocked |           0/6 |                — |
| [Space Overview](../../patterns/system/space-overview/space-overview.test.tsx)                    | Blocked |           0/9 |                — |
| [Knowledge Graph](../../patterns/system/knowledge-graph/knowledge-graph.test.tsx)                 | Blocked |          0/15 |                — |
| [Omnibox FAB](../../patterns/system/omnibox-fab/omnibox-fab.test.tsx)                             | Blocked |          0/16 |                — |
| [Daily Journal](../../patterns/system/notes/daily-journal.test.tsx)                               | Blocked |          0/17 |                — |
| [Sub-agent](../../patterns/system/cfc/prompt-injection/sub-agent.test.tsx)                        | Blocked |           0/6 |                — |
| [Common Fabric tools](../../patterns/system/common-fabric/common-fabric.test.tsx)                 | Blocked |          0/18 |                — |
| [Common Fabric default index](../../patterns/system/common-fabric/pattern-index-default.test.tsx) | Rebuilt |           1/1 |              6/0 |
| Total                                                                                             |         |         1/102 |              6/0 |

### What the index tests prove

`serverIndex` applies the pattern with no arguments and checks the exact
Markdown `# Pattern index\n- counter`. The URL output lets the test check the
path used by `fetchText`. The mock queue selects by sink alone. `selectedIndex`
binds the wish to a custom URL as permitted by LANG-113. Both check pending,
settlement and reuse after another clock advance with only one reply queued.
`empty` covers an empty URL and an empty document. `failed`, `destination` and
`decode` require an absent result on timeout, an absolute URL refused by the
HTTP destination, and a mocked decode failure. Markdown is plain text. No
structured decoding runs in this pattern.

The row pattern exposes `url`, `pending`, `error` and an optional Markdown
`result`. Only a nonempty response produces a result. The installed HTTP
destination accepts relative paths beginning with a single slash. The custom
binding exercises the consumer only. The original tools test sets a tagged
favorite before reading the index. [Home](home/main.tsx) has no `patternIndex`
export. A live installation needs that viewer-specific choice from Home,
including an empty choice when no favorite matches. An unavailable export and an
empty choice differ under DATA-91–93 and LANG-113–115.

## Boundaries reproduced with the native runner

These are reduced probes of required operations at both seeds. Locations refer
to temporary `main.tsx` files. Compilation failures returned exit 2 with no
tests. Runtime mismatches returned exit 1. The IDs refer to the
[language](../../docs/specs/compiled-row-runtime/02-pattern-language.md),
[plan](../../docs/specs/compiled-row-runtime/03-compiler-and-plan.md),
[data](../../docs/specs/compiled-row-runtime/05-data-model.md),
[effects](../../docs/specs/compiled-row-runtime/10-effects-and-agents.md) and
[parity](../../docs/specs/compiled-row-runtime/13-lifecycle-and-migration.md)
contracts. LANG-78 and LIFE-39–44 apply to every open counterpart.

The [dialog implementation](../../runtime/core/compiler/src/lower/effects.rs)
exposes messages, pending, addMessage and stop. A native control sent a turn,
executed a bound rename tool, observed the next assistant reply and stopped a
second turn. An error turn also produced the user and assistant rows. Three
limits recur across the targets.

- Supplying `model`, `messages` or `resultSchema` separately gives
  `1:1 [PLAN-61] unknown dialog option`. Reading `d.result` gives
  `[Type error] unknown field result`.
- Binding an exported query as a tool gives
  `1:1 [PLAN-61] bind an exported verb for each tool`. Binding a verb with
  structured fields gives
  `1:1 [PLAN-61] tools require a verb with a string input and a unit result`.
  Reading tools must run under the dialog principal and ceiling (EFFECT-46).
- Reading `d.clear` gives `5:60 [Type error] unknown field clear`. Stopping a
  pending turn and expecting an empty transcript instead returned
  `[{"role":"user","state":"settled","text":"hello"},{"role":"assistant","state":"stopped","text":""}]`.
  Calling stop on a settled error turn gave
  `refused handler (Reason { class: Handler, detail: None })`.

### Chatbot

LANG-21, LANG-55, LANG-69, EFFECT-37–41, LIFE-81. The model picker needs the
keys of the fetched object in order. A typed JSON decode into
`Record<string, unknown>` gives
`5:63 [Unresolved type] unsupported type Record; write a concrete type`. The
prompt input gives `5:59 [Type error] unregistered component`. The dialog
rejects model selection and exposes no pins
(`5:59 [Type error] unknown field pinnedCells`). The title helper's string or
parts input gives
`2:33 [Unresolved type] write a string enum or tagged record union`. A text-only
title request fell back to `Untitled Chat` on failure. Inline paste, independent
dialog and title requests, pending state and Clear still need the full
conversation.

### Suggestion

EFFECT-41, EFFECT-43–46, DATA-8, LIFE-81. The question verb with
`{ question: string; options?: string[] }` hits the structured tool limit.
Trying to decode a cell directly with
`generateObject<{cell: InstanceRef<{name: string}>}>` gives
`5:13 [Type error] EFFECT-41 requires plain JSON data without references`. The
result needs a turn-scoped handle resolved to an authorized instance. Open cases
cover single and confirmed choices, hidden controls, startup, refinement,
sending an answer, and questions with and without options.

### Quick Capture

LANG-62, LANG-88, EFFECT-39, EFFECT-43–46. Even the two fields
`{ title: string; content: string }` on the create-note verb hit the structured
tool limit. The tools also need to return live Note and Notebook instances,
register them and search the space. Clear needs transcript reset. The test
checks both registrations, the empty view, two failed turns counted as two then
four messages, pasted text and restoration of the empty view.

### Space Overview

LANG-55–56, EFFECT-37, EFFECT-41, EFFECT-46, LIFE-81. `<cf-autostart />` gives
`5:59 [Type error] unregistered component`. The search query hits the view tool
limit and the overview read gives `5:89 [Type error] unknown field result`. The
initial title, summary, empty transcript and hidden themes, the exact startup
request, both finished overviews and conditional Connections remain open.

### Knowledge Graph

EFFECT-37–41, EFFECT-46, LIFE-42–43. The neighbor query hits the view tool
limit. The dialog rejects both the supplied message history and the result
schema. Reading annotations gives `5:88 [Type error] unknown field result`.
Rebuild must start a fresh transcript. Coverage also requires live mention
links, counts, controls, directional neighbors, edge and group searches, name
resolution and both populated and empty analyst prompts.

### Omnibox FAB

LANG-55–56, LANG-113–115, DATA-92, EFFECT-46, LIFE-81. A FAB with Escape and
backdrop bindings compiled and a click opened it. That probe did not fire the
two custom events. The attachment bar gives
`5:67 [Type error] unregistered component` and `d.pinCell` gives
`5:58 [Type error] unknown field pinCell`. The dynamic wish tool gives
`1:1 [Unresolved type] no authoring export wish`. A named static wish cannot
take a runtime query and context. Open cases include closing and reopening,
drops, pin accumulation and replacement, latest reply preview, history,
dismissal and navigation to the resolved cell.

### Daily Journal

LANG-47, LANG-55–56, EFFECT-37, EFFECT-41, EFFECT-43, LIFE-81. `<cf-calendar />`
gives `5:59 [Type error] unregistered component`. The weekly `presentResult`
verb hits the structured tool limit even with just a headline and open threads.
The rollup read gives `5:83 [Type error] unknown field result`. The original
checks local dates, deduplicated registration, templates, Today, name, summary,
calendar marks, settings, refresh with one recent note, the tool turn and
follow-up, full and sparse rollups and suggestion context.

### CFC prompt-injection sub-agent

LANG-21, LANG-65, EFFECT-23, EFFECT-40–41, LIFE-43, LIFE-83. With a fixed
verdict type, each additional request field independently fails at `1:1`.

```text
[PLAN-61] unsupported generateObject option schema
[PLAN-61] unsupported generateObject option observationMaxConfidentiality
[PLAN-61] unsupported generateObject option schemaSanitizePromptInjection
```

A parts-array prompt gives
`5:13 [Type error] Record is not assignable to Record`. A fixed schema and text
prompt produced a verdict and rejected malformed JSON and a numeric verdict with
`Decode`. The original takes an object or serialized schema, preserves policy
options and appends text or JSON parts to the system prompt. Its two successes
require the corresponding verdict and absent error. The failed turn requires an
absent verdict and the original error text. With
`mock("model", { error: "The model is unavailable." })` the result was absent
but the substring check returned false. The direct comparison reported
`value: stated "The model is unavailable.", read "Connector"`. The
[runner](../../runtime/core/workloads/src/pattern_test/effects.rs) maps
unrecognized errors to that class and queues by sink without a prompt matcher.

### Common Fabric tools

LANG-65–66, LANG-70, LANG-86–88, EFFECT-47, DATA-91–93. Separate imports gave
the following at `1:1`.

```text
[Unresolved type] no authoring export fetchProgram
[Unresolved type] no authoring export compileAndRun
[Unresolved type] no authoring export fetchJson
```

Reading the POST response gives
`5:97 [Unresolved type] unsupported member pending for Unit`. A handler can
enqueue a mutation. The sandbox and web tools need decoded replies. The doubler
must be fetched and instantiated with 21 and return 42. Filtering favorites by
`userTags.includes("patternindex")` and projecting `f.cell.url` gives
`1:1 [PLAN-61] project the member from its instance input`. The combined test
also covers calculator syntax, bases and errors, list append and malformed
storage, sandbox output and the profile write. All 18 steps remain open,
including the favorite-driven index assertion.

## Verification

Run the following with the prebuilt runner and a temporary Cargo shim that
forwards only the row checker's compiler command to the prebuilt compiler.

```sh
for seed in 0 42; do
  "$CF_ROW" test --json --seed "$seed" \
    patterns-row/system/common-fabric/pattern-index-default.test.ts
done
deno task check-row-patterns
```

The check verified 69 entries and 115 plans. No Rust builds, deployment or
browser tests ran.
