# System model and HTTP patterns · Wave 80b

At `c858b5e141`, nine native cases pass per seed for the original inventory,
including six for the independent
[default index](common-fabric/list-pattern-index.ts). One original file has a
complete native counterpart. The [clarification tool](suggestion/question.ts)
covers two steps in a second file. An additional
[note suite](notes/note-tools.test.tsx) passes three cases outside the original
inventory. No whole application has sign-off. All unmatched assertions, policies
and inputs remain required.

## Original test coverage

Counts refer to assertion steps in the original `[TESTS]` arrays, including
repeated checks. The last column counts retained native cases per seed. A dash
means no runnable counterpart. Temporary probes do not count.

| Target and original test                                                                          | Status  | Covered steps |                    Native pass/fail |
| ------------------------------------------------------------------------------------------------- | ------- | ------------: | ----------------------------------: |
| [Chatbot](../../patterns/system/chatbot/chatbot.test.tsx)                                         | Blocked |           0/4 |                                   — |
| [Suggestion](../../patterns/system/suggestion/suggestion.test.tsx)                                | Partial |          2/10 | [3/0](suggestion/question.test.tsx) |
| [Quick Capture](../../patterns/system/quick-capture/quick-capture.test.tsx)                       | Blocked |           0/6 |                                   — |
| [Space Overview](../../patterns/system/space-overview/space-overview.test.tsx)                    | Blocked |           0/9 |                                   — |
| [Knowledge Graph](../../patterns/system/knowledge-graph/knowledge-graph.test.tsx)                 | Blocked |          0/15 |                                   — |
| [Omnibox FAB](../../patterns/system/omnibox-fab/omnibox-fab.test.tsx)                             | Blocked |          0/16 |                                   — |
| [Daily Journal](../../patterns/system/notes/daily-journal.test.tsx)                               | Blocked |          0/17 |                                   — |
| [Sub-agent](../../patterns/system/cfc/prompt-injection/sub-agent.test.tsx)                        | Blocked |           0/6 |                                   — |
| [Common Fabric tools](../../patterns/system/common-fabric/common-fabric.test.tsx)                 | Blocked |          0/18 |                                   — |
| [Common Fabric default index](../../patterns/system/common-fabric/pattern-index-default.test.tsx) | Rebuilt |           1/1 |                                 6/0 |
| Original inventory                                                                                |         |         3/102 |                                 9/0 |
| [Additional note tools](../../patterns/system/notes/note-tools.test.tsx)                          | Partial |           4/5 |    [3/0](notes/note-tools.test.tsx) |

### Note tools

`grep` checks a literal, case-sensitive line search on current text, a valid
edit from Kept to Edited and search after replacement.
[Translation](notes/translate.ts) uses the original delimited prompt and
language instruction. The Spanish case checks the exact multiline answer. The
French case checks the settled “Error occurred” response. The original test
invokes translation independently. Registering a tool bound to the live note
remains open. Sending `{detail:{value:42}}` to `editContent` yields
`[LIFE-78] expected String, received Number` before delivery. This cannot prove
that the handler leaves Kept intact. LANG-65, T-LANG-3, LIFE-78, LIFE-83.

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

Diagnostics below refer to reduced native probes. The IDs refer to the
[language](../../docs/specs/compiled-row-runtime/02-pattern-language.md),
[plan](../../docs/specs/compiled-row-runtime/03-compiler-and-plan.md),
[data](../../docs/specs/compiled-row-runtime/05-data-model.md),
[effects](../../docs/specs/compiled-row-runtime/10-effects-and-agents.md) and
[parity](../../docs/specs/compiled-row-runtime/13-lifecycle-and-migration.md)
contracts. LANG-78 and LIFE-39–44 apply to every open counterpart.

The [dialog API](../../base/pattern-language/src/authoring.ts) supports a model,
structured exported verbs, view tools and `clear({})`. Four controls from the
[compiler fixtures](../../runtime/core/compiler/tests/execution/pattern_test.rs)
passed at both seeds. They exercised rename followed by an authorized lookup,
repeated clear, clear during a pending turn and a fresh turn, generation context
changes and refusals for private context and private view reads. These controls
do not count as application tests.

Supplying `messages`, `context` or `resultSchema` separately to `llmDialog`
gives `[PLAN-61] unknown dialog option`. Reading `d.result` gives
`[Type error] unknown field result`. Exported view tools still need the actual
authorized data and ceiling (EFFECT-46).

### Chatbot

LANG-21, LANG-55, LANG-69, EFFECT-37–41, LIFE-81. The model picker needs the
keys of the fetched object in order. A typed JSON decode into
`Record<string, unknown>` gives
`5:63 [Unresolved type] unsupported type Record; write a concrete type`. Both
`cf-prompt-input` and `cf-chat` give `[Type error] unregistered component`.
Reading dialog pins gives `[Type error] unknown field pinnedCells`. The title
helper's string or parts input gives
`2:33 [Unresolved type] write a string enum or tagged record union`. Inline
paste, independent dialog and title requests, pending state and Clear still need
the full conversation.

### Suggestion

EFFECT-41, EFFECT-43–46, DATA-8, LIFE-81. The
[native suite](suggestion/question.test.tsx) covers
`assert_question_has_no_options` and `assert_question_keeps_options`. It
exercises replacement in both directions, an actual dialog tool turn through the
same verb and rejection of a numeric option without overwriting the question.
The original eight other steps require candidate selection, confirmation, hidden
controls, startup, refinement and sending an answer. `cf-picker`, `cf-question`
and `cf-autostart` give `[Type error] unregistered component`. The dialog lacks
its result schema. `generateObject<{cell:InstanceRef<{name:string}>}>` gives
`[Type error] EFFECT-41 requires plain JSON data without references`. An
authorized result needs a handle resolved within the turn.

### Quick Capture

LANG-62, LANG-88, EFFECT-39, EFFECT-43–46. Structured title and content inputs
work. Creating a note in the tool, pushing it into the registry and returning it
(`const note=Note({title:e.title,content:e.content}); s.notes.push(note); return note`)
gives `[Type error] handler results must be plain data`. Preserve live Note and
Notebook results, registration and search. The view still needs both
registrations, the empty state, two failed turns counted as two then four
messages, pasted text and restoration of the empty state on clear.

### Space Overview

LANG-55–56, EFFECT-37, EFFECT-41, EFFECT-46, LIFE-81. `<cf-autostart />` gives
`[Type error] unregistered component`. A search view can be exported, but the
structured overview needs `resultSchema` and `d.result` as above. The initial
title, summary, empty transcript and hidden themes, the exact startup request,
both finished overviews and conditional Connections remain open.

### Knowledge Graph

EFFECT-37–41, EFFECT-46, LIFE-42–43. The neighbor query can use a view tool. The
supplied message history and result schema hit the dialog option limit above.
Annotations need the missing `d.result`. Rebuild must start a fresh transcript.
Coverage also requires live mention links, counts, controls, directional
neighbors, edge and group searches, name resolution and both populated and empty
analyst prompts.

### Omnibox FAB

LANG-55–56, LANG-113–115, DATA-92, EFFECT-46, LIFE-81. A FAB with Escape and
backdrop bindings compiled and a click opened it. That probe did not fire the
two custom events. The attachment bar gives
`[Type error] unregistered component` and `d.pinCell` gives
`[Type error] unknown field pinCell`. The dynamic wish tool gives
`1:1 [Unresolved type] no authoring export wish`. A named static wish cannot
take a runtime query and context. Open cases include closing and reopening,
drops, pin accumulation and replacement, latest reply preview, history,
dismissal and navigation to the resolved cell.

### Daily Journal

LANG-47, LANG-55–56, EFFECT-37, EFFECT-41, EFFECT-43, LIFE-81. `<cf-calendar />`
gives `[Type error] unregistered component`. A structured `presentResult` verb
can be offered. The rollup still needs the missing dialog result schema and
`d.result`. The original checks local dates, deduplicated registration,
templates, Today, name, summary, calendar marks, settings, refresh with one
recent note, the tool turn and follow-up, full and sparse rollups and suggestion
context.

### CFC prompt-injection sub-agent

LANG-21, LANG-65, EFFECT-23, EFFECT-40–41, LIFE-43, LIFE-83. With a fixed
verdict type, each additional request field independently fails at `1:1`.

```text
[PLAN-61] unsupported generateObject option schema
[PLAN-61] unsupported generateObject option observationMaxConfidentiality
[PLAN-61] unsupported generateObject option schemaSanitizePromptInjection
```

The original takes an object or serialized schema, preserves policy options and
appends text or JSON parts to the system prompt. Its two successes require the
corresponding verdict and absent error. The failed turn requires an absent
verdict and the original error text. With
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
```

`fetchJson` accepts GET. Supplying POST options gives
`[PLAN-61] unsupported fetchJson option options`. Reading the POST response from
`fetch` gives `[Unresolved type] unsupported member pending for Unit`. A handler
can enqueue a mutation. The sandbox and web tools need decoded replies. The
doubler must be fetched and instantiated with 21 and return 42. Filtering
favorites by `userTags.includes("patternindex")` and projecting `f.cell.url`
gives `1:1 [PLAN-61] project the member from its instance input`. The combined
test also covers calculator syntax, bases and errors, list append and malformed
storage, sandbox output and the profile write. All 18 steps remain open,
including the favorite-driven index assertion.

## Verification

All 221 native cases in 78 row files passed at seeds 0 and 42. Mocks queue by
sink. No network or browser delivery is inferred. The row gate verified 74
entries and 120 plans with the prebuilt compiler. A temporary external launcher
accepted only the gate's compile command. No Rust build ran.
