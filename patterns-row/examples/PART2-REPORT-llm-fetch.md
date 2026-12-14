# Native model and HTTP patterns · Wave 80b

The shared compiler and runner at `c858b5e141` pass **17 cases per seed** across
four suites. Ten cases are new. The table separates original assertion steps and
logic cases from native tests. Of 350 assertion steps, 12 have native behavior
checks, 338 remain open. All 72 app logic cases remain open. The six existing
suggestion helper cases and one access test are separate. No original test or
baseline changed. No whole pattern has browser sign-off.

Diagnostics come from reduced native probes. IDs refer to the
[language](../../docs/specs/compiled-row-runtime/02-pattern-language.md),
[effects](../../docs/specs/compiled-row-runtime/10-effects-and-agents.md) and
[migration](../../docs/specs/compiled-row-runtime/13-lifecycle-and-migration.md)
contracts. LIFE-39–44 and LIFE-81–83 apply throughout.

| Original target                                                                             |   Covered / total |                                 Native passes | Remaining work                     |
| ------------------------------------------------------------------------------------------- | ----------------: | --------------------------------------------: | ---------------------------------- |
| [llm](../../patterns/examples/llm/)                                                         |               7/7 |                         [3](llm/llm.test.tsx) | Custom input and elapsed time      |
| [fetch-json](../../patterns/examples/fetch-json/)                                           |               4/9 |           [3](fetch-json/fetch-mock.test.tsx) | Delayed mock and GitHub viewer     |
| [profile-aware-writer](../../patterns/examples/profile-aware-writer/)                       |               0/5 |                                             0 | Profile write-through              |
| [suggestable](../../patterns/examples/suggestable/)                                         |              0/47 |            [7 helpers](suggestable/PARITY.md) | Open context and controls          |
| [queue-test](../../patterns/examples/queue-test/)                                           |               0/4 |                                             0 | Shared concurrency limit           |
| [cfc-agent-prompt-injection-demo](../../patterns/examples/cfc-agent-prompt-injection-demo/) |              0/23 |                                             0 | Observation ceilings               |
| [assumption-surfacer](../../patterns/apps/assumption-surfacer/)                             |              0/31 |                                             0 | Editable dialog history            |
| [smart-rubric](../../patterns/apps/smart-rubric/)                                           |              1/46 | [4](../apps/smart-rubric/extraction.test.tsx) | Fit, preview and acceptance        |
| [story-weaver](../../patterns/apps/story-weaver/)                                           |  0/43 + 0/7 logic |                                             0 | Requests per spindle               |
| [codenames-helper](../../patterns/apps/codenames-helper/)                                   |              0/40 |                                             0 | Image prompts and per-row requests |
| [shopping-list](../../patterns/apps/shopping-list/)                                         |              0/38 |                                             0 | Independent item requests          |
| [self-improving-classifier](../../patterns/apps/self-improving-classifier/)                 | 0/57 + 0/65 logic |                                             0 | Dynamic rule validation            |

## Native counterparts

- [LLM](llm/main.tsx) · `questions` checks the name and heading, initial and
  post-blank absence, trimmed question, first answer, replacement and failed
  response in the active view and outputs. Only one answer is queued before idle
  reads and blank submission. A distinct `Timeout` on the second question
  detects an exhausted queue. `drafts` checks session separation. `send`
  exercises the same `{detail:{message}}` verb directly and checks reader
  refusal. The form uses a rounded native input, Ask and progress.
  `cf-message-input` and `cf-loader` each give
  `[Type error] unregistered component`. Custom event delivery and elapsed time
  remain open. LANG-55, LANG-65, EFFECT-19–20, EFFECT-24–26.
- [Typed GET](fetch-json/fetch-mock.ts) · `example` checks 42, “mocked”, settled
  pending and absent error from the original `fetch-mock`. The
  [installed destination](../../runtime/core/exec/src/outbox/native.rs) takes
  `/api/example` relative to its configured origin. `selection` and `failures`
  check idle, whitespace, replacement, clearing, malformed JSON, wrong and
  missing fields, timeout and recovery. The delayed 7 in `fetch-delay` needs
  `delayMs: 50`, which gives `[LIFE-78] invalid test step or outcome`. The four
  Rocket viewer checks still need the real GitHub response, link, placeholder
  removal and clearing on invalid input.
  `fetchJson<{name:string;description:string|null}>` gives
  `[Type error] null in stored state at description; use | undefined`. Omission
  differs from JSON null, the decoder rejects extra fields and the connector
  rejects absolute URLs. LANG-65–66, LANG-70, LANG-100, EFFECT-25, LIFE-83.

## Other examples

- **profile-aware-writer** · Binding a guarded edit through
  `Wish<Writable<string,"home","learnedSummary">` gives
  `[PLAN-14] unsupported value type Writable(String)`. The plain string wish
  gives `[PLAN-45] unresolved field parameter`. Retain profile write-through,
  default title, initial and blank states, trimmed topic, personalized result
  and cleared loader. LANG-113–115, LANG-65, EFFECT-19, EFFECT-23.
- **suggestable** · `summary` (7), `diagram` (7), `svg-diagram` (7), `question`
  (10), `checklist` (7), `budget-planner` (9). Idle suppression and concrete
  context work. Both generation APIs reject even `Record<string,string>` with
  `[Unresolved type] unsupported type Record; write a concrete type`, an index
  signature with `[Unresolved type] write a concrete type or narrow the value`
  and `unknown` with `[Type error] context requires plain JSON data`. A fixed
  record would restrict the caller's arbitrary context. Both `cf-question` and
  `cf-svg` give `[Type error] unregistered component`. Keep the default empty
  states, names, headings, “Next weekend” interaction, editable checkboxes and
  amounts, totals and balances of 1000 and 250. LANG-52, LANG-55, LANG-65–66,
  LANG-100, EFFECT-19–20, EFFECT-41, LIFE-81.
- **queue-test** · `queue: "test-queue"` gives
  `[PLAN-61] unsupported generateText option queue`. Mapping over prompts also
  gives `[PLAN-61] declare demand at the top level of the pattern`. Keep five
  cards in prompt order, four completed answers, one waiting card after failure
  and no loaders. The rate budget counts misses per interval and cannot enforce
  at most two concurrent calls across the queue. LANG-65, EFFECT-28–29.
- **cfc-agent-prompt-injection-demo** · Main suite (15), `model-turns` (8).
  `observationMaxConfidentiality` gives `[PLAN-61] unknown dialog option`.
  Structured verbs, exported view tools and clear compile. The two clearances
  still have to be enforced by the runtime. Preserve the model picker, separate
  run and clear controls, both six-message histories, raw briefing versus opaque
  `@link`, higher-clearance delegation, both distinct denials and zero emails. A
  fabricated redaction or a handler that always refuses would bypass the policy
  under test. EFFECT-40–41, EFFECT-43–44, EFFECT-46.

## Apps

**assumption-surfacer** · A `messages` binding on `llmDialog` gives
`[PLAN-61] unknown dialog option`. Structured verbs and clear work. Keep
normalization, per-turn replacement and caps, verdicts, correction queueing,
sidebar and Markdown, resend, genuine turn counts and clearing. A correction
counts as delivered only when its message lands. EFFECT-38–39, EFFECT-41,
EFFECT-43.

**[Smart Rubric](../apps/smart-rubric/extraction.ts)** · The scale and empty
tests cover `assert_system_prompt_lists_scale`. Quick Add snapshots the ordered
scales at Analyze, requests the original model and decodes the raw Sunny Loft
proposal with mixed string and numeric values and a confidence enum. Tests
include invalid confidence, timeout, dismissal, recovery, clear and
unchanged-text retry. A per-session attempt number in model-visible context
distinguishes a fresh submission after dismissal from a reread (EFFECT-24–27).
Mocks queue by sink. Tests inspect prompt inputs and outputs separately.

The other 45 steps remain open. In the fitting function,
`typeof s.value === "number"` on `string | number` gives
`[Type error] invalid unary operator`, `String(s.value)` gives
`[Type error] invalid scalar conversion` and `s.score.toFixed(1)` gives
`[PLAN-61] unsupported method toFixed on Number`. Binding the derived
`reply.result` into the state of the no-argument accept verb gives
`[PLAN-61] unknown handler state field`. Taking an arbitrary proposal from the
caller would change what the verb authorizes. Retain fitted preview, acceptance,
scoring, ranges, ties, pins, editing and Markdown. LANG-56, LANG-100, LANG-106,
LANG-111–112, EFFECT-41.

**Three apps need a request per row.** A block-bodied map with a local
`generateObject` gives
`[PLAN-61] declare demand at the top level of the pattern` for all three.
Reading `.pending` directly from the call in a returned map gives
`[PLAN-61] use a derived request in the pattern body`. A fixed number of
top-level calls cannot track an editable collection. LANG-65–66, EFFECT-25,
EFFECT-28, T-EFFECT-9.

- **story-weaver** · `main` (17), `story-weaver` (26), `story-logic` (7). Each
  spindle needs options and a summary. Reading `generation.messages` separately
  gives `[Type error] unknown field messages`. Keep prompt matching after
  reordering, attempts, instructions, branches, respins, confirmation before pin
  loss and Markdown. The parent hash also hits
  `[PLAN-61] unsupported string method charCodeAt` and
  `[Type error] invalid operands for <<: Number and Number`. LANG-75, T-LANG-3.
- **codenames-helper** · `generateText({prompt:[{type:"image",image:s.q}]})`
  gives `[Type error] Array is not assignable to Optional`. Generation expects a
  string. Keep photo reading, board and keycard validation, team clues, reveals,
  undo and Markdown. EFFECT-41.
- **shopping-list** · Core (28), aisles (5), store (2), view (3). Preserve
  independent requests keyed by layout, item and seed, separate Bread and Tea
  failures, the Other fallback, correction without changing identity, Quick view
  and the fresh store mapper.

**self-improving-classifier** · The 57 TSX steps span current item (5), entry
(5), examples (5), reclassify (3), review (9), rules (5), stored undo (3),
suggestions (5), undo-dismiss (4), undo (5) and the main suite (8). The logic
suite has 65 cases. `new RegExp(s.title, "i")` gives
`[Unresolved type] unsupported constructor RegExp`. Dynamic field names in
`Record<string,string>` give
`[Unresolved type] unsupported type Record; write a concrete type`. Keep safe
rule validation, rejection of invalid or dangerous expressions, scoring, busy
state, confirmation, correction, reclassification, suggestion filtering and all
undo paths. LANG-70, LANG-100, T-LANG-3.

## Additional screening and verification

Other candidates share these limits. Image analysis and store mapping need
`cf-image-input` (`[Type error] unregistered component`). Web-read POST requires
`fetchJson` options (`[PLAN-61] unsupported fetchJson option options`). A meal
ordering tie breaker gives
`[Unresolved type] unsupported member localeCompare for String`. A dietary
analyzer rendering a mapped list from a response with a captured empty array
gives `[PLAN-35] use a constant scalar capture`. These probes count toward no
original assertions.

At both seeds 0 and 42, all 78 row test files passed (221 cases per seed).
`deno task check-row-patterns` verified 74 entries and 120 plans. A temporary
launcher accepted only the task's compiler invocation and forwarded the
arguments to the prebuilt binary. No Rust build, live service or browser ran.
