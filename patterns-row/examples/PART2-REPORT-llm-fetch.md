# Native model and HTTP patterns · Wave 77b

**All 12 targets still have a blocker.** No new complete pattern or sibling
suite passes the original contract on `3572a17cb6`. The only retained native
suite in scope, [suggestion](suggestable/suggestion.test.tsx), passes **7/7 at
seed 0 and 7/7 at seed 42**, with zero failures. Its
[test map](suggestable/PARITY.md) covers six original helper cases and an
additional access case. It checks the empty prompt string. A separate probe
shows why that string alone cannot suppress generation.

The counts below cover the requested files. They count each original
`assertion:` step, including repeated checks, and each `it` case in the two app
logic suites. **350 assertion steps and 72 logic cases remain open.** No
original checks, policies or baselines changed. Compiler messages below come
from reduced probes run with the shared debug compiler. The requirement IDs
identify the relevant
[language](../../docs/specs/compiled-row-runtime/02-pattern-language.md),
[effects](../../docs/specs/compiled-row-runtime/10-effects-and-agents.md) and
[test](../../docs/specs/compiled-row-runtime/13-lifecycle-and-migration.md)
rules. Some original features, including named concurrency queues, have no
direct equivalent in those rules.

| Original target                                                                             | Open original checks | Native cases per seed | First missing behavior                                        |
| ------------------------------------------------------------------------------------------- | -------------------: | --------------------: | ------------------------------------------------------------- |
| [llm](../../patterns/examples/llm/)                                                         |                    7 |                     0 | Keep the first reply for a nonblank question                  |
| [fetch-json](../../patterns/examples/fetch-json/)                                           |                    9 |                     0 | Decode the GET body as typed data                             |
| [profile-aware-writer](../../patterns/examples/profile-aware-writer/)                       |                    5 |                     0 | Edit the wished profile and use it in generation              |
| [suggestable](../../patterns/examples/suggestable/)                                         |                   47 |    7 existing helpers | Suppress idle requests and pass context in all six generators |
| [queue-test](../../patterns/examples/queue-test/)                                           |                    4 |                     0 | Share a two-request concurrency limit                         |
| [cfc-agent-prompt-injection-demo](../../patterns/examples/cfc-agent-prompt-injection-demo/) |                   23 |                     0 | Enforce each dialog's observation ceiling                     |
| [assumption-surfacer](../../patterns/apps/assumption-surfacer/)                             |                   31 |                     0 | Preserve structured tool calls in editable history            |
| [smart-rubric](../../patterns/apps/smart-rubric/)                                           |                   46 |                     0 | Decode category labels and numeric scores                     |
| [story-weaver](../../patterns/apps/story-weaver/)                                           |                   50 |                     0 | Generate and validate replies per spindle                     |
| [codenames-helper](../../patterns/apps/codenames-helper/)                                   |                   40 |                     0 | Read each photo as an image                                   |
| [shopping-list](../../patterns/apps/shopping-list/)                                         |                   38 |                     0 | Categorize each item independently                            |
| [self-improving-classifier](../../patterns/apps/self-improving-classifier/)                 |                  122 |                     0 | Evaluate validated user and model rules                       |

## The first question loses its reply

**llm** needs the title and heading, an empty initial view, blank rejection,
trimmed submission, the displayed answer and a replacement question that fails
without leaving a response or loader. The
[original runtime](../../runtime/runner/src/builtins/llm.ts#L1524) clears idle
state before contacting the model. In the native test runner,
[demand](../../runtime/core/workloads/src/pattern_test/effects.rs#L191) checks
the view's inputs before evaluating the view. The
[request encoder](../../runtime/core/exec/src/outbox/native.rs#L119) accepts an
empty prompt. Hiding the loader and result leaves the dependency in the view.

With the two files below in one temporary directory, run
`"$CF_ROW" test --json --seed 0 idle.test.tsx` and repeat with `--seed 42`. Both
fail at the last step with `received ""` and `value: stated "4.", read ""`. An
extra queued reply before the real one makes the test pass, confirming the idle
request consumed a reply. Starting with the question already supplied also
works. Supplying an extra reply in the migrated suite would conceal the unwanted
request.

**main.tsx**

```tsx
import {
  generateText,
  handler,
  pattern,
  type PatternState,
} from "@commonfabric/pattern-language";
type Input = { question: string };
const ask = handler<{ text: string }, Input>((e, s) => {
  const q = e.text.trim();
  if (q !== "") s.question = q;
});
export default pattern((s: PatternState<Input>) => {
  const r = generateText({ prompt: s.question });
  return {
    ask: ask(s),
    pending: s.question !== "" && r.pending,
    answer: s.question === "" ? "" : r.result ?? "",
  };
});
```

**idle.test.tsx**

```tsx
import { mock, test, wait } from "@commonfabric/pattern-language/test";
import App from "./main.tsx";
export const idle = test("reserves the reply for the first question", (t) => {
  const a = t.owner("Ada");
  const p = App({ question: "" });
  return [
    mock("model", { ok: "4." }),
    a.sees(p.pending, false),
    a.sees(p.answer, ""),
    wait(1),
    a.sends(p.ask, { text: "  What is 2+2?  " }),
    a.sees(p.pending, true),
    wait(1),
    a.sees(p.pending, false),
    a.sees(p.answer, "4."),
  ];
});
```

Guarding the call itself with a ternary gives
`[PLAN-61] declare demand at the top level of the pattern` for both
`generateText` and `generateObject`. Moving generation into a handler gives
`[PLAN-61] declare a demand request in the pattern body`. Returning
`response: reply.result` directly gives `query refused: InvalidInput` when
reading the settled string. The original failure check requires an absent
response. Mounting a conditional answer component compiles, but the parent test
looking for “Thinking...” gets
`control not found; received [heading "Ask anything", textbox "Question", button "Ask", heading "Your Question:", note "What is 2+2?"]`.
The [selector](../../runtime/core/workloads/src/pattern_test/controls.rs#L91)
skips child applications. LANG-65–66, EFFECT-19–20, EFFECT-24–25, LIFE-79–81.

## Other examples

- **fetch-json** · `fetch-mock` (4), `fetch-delay` (1), `fetch-json` (4).
  Importing the original API gives
  `[Unresolved type] no authoring export fetchJson`.
  `fetch<{answer:number;label:string}>` gives
  `[Unresolved type] write the arguments and type arguments of fetch`. A typed
  `JSON.parse` of `fetchText`'s result gives
  `[PLAN-35] use a constant scalar capture`, including in a typed helper. Adding
  `delayMs: 50` to the HTTP mock gives `[LIFE-78] invalid test step or outcome`.
  Advancing the clock cannot specify a connector delay. Keep the decoded 42 and
  “mocked”, settled pending and error state, delayed 7, Rocket metadata, GitHub
  link, absent placeholders and stale-data removal after a non-GitHub URL.
  LANG-65–66, LANG-70, T-LANG-3, EFFECT-25, LIFE-83.
- **profile-aware-writer** · A guarded `Wish<string,"home","learnedSummary">` in
  the system prompt gives
  `[PLAN-7] invalid executable: Invalid(FunctionSignature)`. Binding an edit
  handler gives `[PLAN-45] unresolved field parameter`. The guarded
  `Wish<Writable<string>,"home","learnedSummary">` variant gives
  `[PLAN-61] guard a wished input`. Keep the profile editor, default title,
  initial and blank states, trimmed topic, personalized result and cleared
  loader. A copied profile would lose write-through. LANG-113–115, LANG-65,
  EFFECT-19, EFFECT-23.
- **suggestable** · `summary` (7), `diagram` (7), `svg-diagram` (7), `question`
  (10), `checklist` (7), `budget-planner` (9). All six require the idle behavior
  above. The open context type gives
  `[Unresolved type] unsupported type Record; write a concrete type`. Even a
  concrete context gives `[PLAN-61] unsupported generateText option context` or
  `[PLAN-61] unsupported generateObject option context`. Both `cf-question` and
  `cf-svg` give `[Type error] unregistered component`. Keep construction,
  generic names and headings, empty outputs and no loader, recording “Next
  weekend” via the view, editable checkboxes and amounts, rendered totals and
  the full remaining balances of 1000 and 250. LANG-52, LANG-55, LANG-65–66,
  LANG-100, EFFECT-19–20, EFFECT-41, LIFE-81.
- **queue-test** · `queue: "test-queue"` gives
  `[PLAN-61] unsupported generateText option queue`. Mapping over prompts also
  gives `[PLAN-61] declare demand at the top level of the pattern`. Keep five
  cards in prompt order, four completed answers, one waiting card after failure
  and no loaders. The rate budget counts misses per interval and cannot enforce
  at most two concurrent calls across the queue. LANG-65, EFFECT-28–29.
- **cfc-agent-prompt-injection-demo** · Main suite (15), `model-turns` (8).
  `observationMaxConfidentiality` gives `[PLAN-61] unknown dialog option`.
  Offering a read value as a tool gives
  `[PLAN-61] bind an exported verb for each tool`. A mail verb accepting
  recipient, subject and body gives the structured-tool diagnostic below.
  Preserve the model picker, separate run and clear controls, both six-message
  histories, raw briefing versus opaque `@link`, higher-clearance delegation,
  both distinct denials and zero emails. A fabricated redaction or a handler
  that always refuses would bypass the policy under test. EFFECT-40–41,
  EFFECT-43–44, EFFECT-46.

## Apps

**assumption-surfacer** · A `messages` binding on `llmDialog` gives
`[PLAN-61] unknown dialog option`. An exported tool taking
`{ assumptions: { label: string }[] }` gives
`[PLAN-61] tools require a verb with a string input and a unit result`. Keep
normalization, per-turn replacement and caps, verdicts, correction queueing,
sidebar and Markdown, resend, genuine turn counts and clearing. A correction
counts as delivered only when its message lands. EFFECT-38–39, EFFECT-41,
EFFECT-43.

**smart-rubric** · The Quick Add schema gives
`[Type error] EFFECT-41 requires plain JSON data without references`. Both a
reduced `{value: string | number}` result and the nested confidence enum with
numeric values reproduce it separately. Keep the typed preview, fit checks,
accept, error and clear, scoring, ranges, stable ties, pins after collisions or
removal, dimension editing and Markdown. LANG-100, EFFECT-41.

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
- **codenames-helper** · The image and text prompt gives
  `[Unresolved type] give each record a distinct literal tag`, including with
  literal tags. An image-only array gives
  `[Type error] Record is not assignable to Record`. The generation declaration
  requires a string prompt. Keep photo reading, board and keycard validation,
  team clues, reveals, undo and Markdown. EFFECT-41.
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

## Controls and verification

The shared `cf-row test --json` runner passed ten temporary control cases at
each seed. One covered nonempty text generation, replacement, failure and cache
reuse. Four covered typed question choices, decode refusal, checklist defaults
and budget totals. One covered both GET APIs, raw bodies, caching, timeout and
stale-result removal. Four ran the
[native fixtures](../../runtime/core/compiler/tests/execution/pattern_test.rs)
for dialog stop and budget, a verb tool, private prompt denial and a tool unable
to supply a person's review. These checks establish individual operations only.
All used offline mocks. No browser or live service ran.

The retained suite runs with
`"$CF_ROW" test --json --seed 0 patterns-row/examples/suggestable/suggestion.test.tsx`
and the same command with `--seed 42`. The highest-impact next checks are idle
suppression for the text and object APIs, context support for all six
suggestions and request identity across mapped rows for the three apps.
