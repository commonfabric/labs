# Wave 70d · Launch Path Part 2 · Apps batch B

At base `d30817680b` **0 of 19 whole apps pass, 19 are blocked and 0 failing
ports remain**. The 52 sibling TSX suites contain 726 calls to `assert()`. All
52 remain required. Six additional TypeScript suites contain 113 `it()` cases.
One of those suites has a complete counterpart, a read-only formatter in Deep
Research. **One retained test file, 4 passed, 0 failed.** Probe outcomes are
separate from those totals. No app gets credit for a helper (LANG-78, LIFE-39
through LIFE-44).

## Retained module

[Research sections](deep-research/research-result.ts) separates a complete model
answer from the fields available for display. Its input is a research record
with an optional result. Missing data uses `undefined` (LANG-96–98). The
projection introduces no verbs, wishes or model calls. It renders only the
supplied fields. It gives no access to a dialog or an external source.

[Native tests](deep-research/research-result.test.tsx) correspond to
[the original suite](../../patterns/apps/deep-research/research-result.test.ts).
Each expectation compares all seven strings.

- `absent` covers the unanswered question, including all empty headings.
- `complete` covers medium confidence, both findings in order with their
  individual source lines, blank-line separators and the ordered source list.
- `emptyLists` covers a summary with empty lists and missing confidence.
- `partial` additionally checks high and low confidence, an empty summary,
  findings without a sources list and a sources list without findings.

The full model schema retains the three confidence literals. Using the same enum
on the partial display input with `result.confidence ?? ""` gives
`probe.tsx:1:1 [PLAN-7] invalid executable: Invalid(ResultType)` (LANG-100,
LANG-104). The display input accepts a string and checks all three literals
before rendering. An invalid string produced `query refused: Refused` in a
negative probe. The partial display type must never be used as the model's
result schema (LANG-21, EFFECT-41).

## How to read the blockers

Each app below is blocked, with **0 whole-app tests run**. Each linked file
gives the original test count in parentheses, using assertion sites for TSX and
cases for TS. Repeated steps using one assertion count once. All behaviors
remain required. The diagnostics identify the first barriers to a faithful port.
Later behavior is unverified.

The temporary `probe.tsx` and `probe.test.tsx` files were siblings inside each
owned app directory. Locations refer to reduced sources. Run
`cf-row test --json <app>/probe.test.tsx` on such a pair to distinguish compile
errors (exit 2, bracketed rule) from setup, read and activation failures (exit
1). Requirement IDs refer to the
[language](../../docs/specs/compiled-row-runtime/02-pattern-language.md),
[data model](../../docs/specs/compiled-row-runtime/05-data-model.md),
[labels](../../docs/specs/compiled-row-runtime/08-labels-and-policy.md),
[effects](../../docs/specs/compiled-row-runtime/10-effects-and-agents.md) and
[test contract](../../docs/specs/compiled-row-runtime/13-lifecycle-and-migration.md).

### Model calls

Twelve apps need one of four calls. Named imports from
`@commonfabric/pattern-language` in a minimal pattern yielded these exact
diagnostics. The app sections name the relevant import.

```text
probe.tsx:1:1 [Unresolved type] no authoring export llmDialog
probe.tsx:1:1 [Unresolved type] no authoring export patternTool
probe.tsx:1:1 [Unresolved type] no authoring export agent
probe.tsx:1:1 [Unresolved type] no authoring export BuiltInAgentState
probe.tsx:1:1 [Unresolved type] no authoring export generateText
probe.tsx:1:1 [Unresolved type] no authoring export generateObject
probe.tsx:1:27 [PLAN-3] external module `@commonfabric/pattern-language/dialog`
probe.test.tsx:1:25 [LIFE-78] expected a call
```

The final two lines cover the dialog submodule and a test fixture, respectively.
The fixture is `export const llmMocks = [{error:"Unavailable"}]`. LIFE-79 and
LIFE-83 provide no step to deliver the fixture responses. The dialog submodule
provides plain evaluation helpers. Authoring requires typed requests and
responses, consumer demand, pending and error states, the sink's ceiling and the
result's integrity (LANG-65–66, EFFECT-1–6, EFFECT-19–25). Dialogs and agents
additionally need authenticated tool execution and turn budgets (EFFECT-37–47).
Returning fixture data from the pattern would skip those checks.

### Live instance fixtures

For Annotation and Annotation Manager, a guarded
`Wish<Members<Note>, "home", "annotation">` with
`isReady(s.notes) ? s.notes.map(...) : []` compiled, including the
`cf-cell-link` binding. Reading the empty view without a provider returned
`probe.test.tsx:6:11 query refused: InvalidInput`. A wish names an export. The
offering root must supply the actual candidates, including the manager's space
and home sources (DATA-91–92, LANG-113–115).

- Passing a previously created instance in `Subject({notes:[first]})` gave
  `probe.test.tsx:6:34 [LIFE-78] unsupported or ill-typed pure test expression`.
  A direct `Members` input in the Base fixture failed identically.
- Applying a note pattern inside a parent and binding `[first]` to the wished
  collection gave
  `probe.tsx:12:31 [Type error] Array is not assignable to Collection`. With
  `InstanceRef<Note>[]`, projecting the child result gave
  `probe.tsx:13:17 [PLAN-35] use a constant scalar capture`.
- The required records must remain live through selection, removal and updates.
  Snapshots would lose identity and write-through (LANG-59, LANG-62, LANG-85,
  LANG-93, LIFE-78–81).

## Original tests and remaining work

### agent

[agent.test.tsx](../../patterns/apps/agent/agent.test.tsx) (30).

The optional log verb compiles. Passing a live fixture instance with a log verb
as `activityLog: log` gives
`probe.test.tsx:6:53 [LIFE-78] unsupported or ill-typed pure test expression`.
The test must go from no log to a favorited Activity Log and observe start,
completion and error events. Keep directive and newline edits, learned state,
enabled state, timestamps and the visible status colors.
`owner.sees(subject[UI], ...)` gives
`probe.test.tsx:6:22 [LIFE-78] expected an instance export`. On a labeled
`cf-input` with `oncf-keydown`, `owner.presses(field("Name"))` gives
`probe.test.tsx:6:11 no activation binding`. Key, Enter and blur are distinct
steps. LIFE-81/83 excludes style inspection and offers no key or blur step
(LANG-56, LANG-111, DATA-91–92).

### annotation

[annotation.test.tsx](../../patterns/apps/annotation/annotation.test.tsx) (26).

The [live instance fixtures](#live-instance-fixtures) must supply both
mentionable targets and annotations. For `target?: InstanceRef<Piece>`,
`mentioned: s.target === undefined ? [] : [s.target]` gives
`probe.tsx:1:1 [PLAN-61] expected a record or array` (LANG-17, LANG-62). Keep
the backlink, case-insensitive filtering, search reset, two distinct blockers,
exclusion of existing blockers, removal and title rules. `selected` on a native
option gives `probe.tsx:3:38 [Type error] invalid attribute selected`
(LANG-109). A controlled select with a bound change handler **did** accept
`fills(control("combobox","Kind"),"wish")`. That leaves the live references and
the empty change event unverified.

### annotation-manager

[annotation-manager.test.tsx](../../patterns/apps/annotation-manager/annotation-manager.test.tsx)
(10).

In addition to the [live instance fixtures](#live-instance-fixtures), a Resolve
button writing `note.status.set("resolved")` through a member's
`Writable<string>` gives
`probe.tsx:1:1 [PLAN-14] unsupported value type Writable(String)` (LANG-85,
LABEL-45–47). The original checks the annotation itself after Resolve, Dismiss
and Reopen. Keep tab order and counts, all four states, row-specific controls,
target links, icons and empty messages. Reading the active tab's style with
`owner.sees(subject[UI], ...)` gives
`probe.test.tsx:6:22 [LIFE-78] expected an instance export` (LIFE-81).

### assumption-surfacer

[assumption-surfacer.test.tsx](../../patterns/apps/assumption-surfacer/assumption-surfacer.test.tsx)
(31).

[Model calls](#model-calls) · `llmDialog`, `llmMocks` (EFFECT-37–44). Keep
tool-call parsing and replacement, normalization, verdicts, sidebar actions,
Markdown, queued corrections during a pending turn, real user turn counts,
resend and clear. A verdict counts as told only when its message lands.

### base

[contacts-list.test.tsx](../../patterns/apps/base/contacts-list.test.tsx) (12),
[contacts.test.tsx](../../patterns/apps/base/contacts.test.tsx) (11),
[family-member-same-as.test.tsx](../../patterns/apps/base/family-member-same-as.test.tsx)
(9), [family-member.test.tsx](../../patterns/apps/base/family-member.test.tsx)
(14), [person-lists.test.tsx](../../patterns/apps/base/person-lists.test.tsx)
(12),
[person-same-as.test.tsx](../../patterns/apps/base/person-same-as.test.tsx) (8),
[person.test.tsx](../../patterns/apps/base/person.test.tsx) (10).

Person and Family Member both select live siblings with `cf-autocomplete`. The
picker gives `probe.tsx:3:9 [Type error] unregistered component` (LANG-55,
LANG-109). A `cf-tags` change binding consuming `detail.tags` gives
`probe.tsx:1:1 [PLAN-7] invalid executable: Invalid(InvalidEventBinding)`
(LANG-56). See also [live instance fixtures](#live-instance-fixtures). Keep self
filtering, empty selection, partial names, clear without losing subtype fields,
birthday and section edits, addresses, profiles and family details. Contacts
must create both record types and keep selection and group indices consistent
through removal and navigation.

### book-recommendations

[main.test.tsx](../../patterns/apps/book-recommendations/main.test.tsx) (10),
[scope.test.tsx](../../patterns/apps/book-recommendations/scope.test.tsx) (2),
[seeded-live-demo.test.tsx](../../patterns/apps/book-recommendations/seeded-live-demo.test.tsx)
(1).

[Model calls](#model-calls) · `agent`, `BuiltInAgentState` (EFFECT-39–42). Keep
exactly five picks, the live read-only source and `basedOn` links, pending, zero
and absent usage, error and completion. The demo requires five seeded books and
three authors. Alice and Bob must each retain only their own shelf and book
identity after both writes (LANG-12–13, LANG-59).

### deep-research

[deep-research.test.tsx](../../patterns/apps/deep-research/deep-research.test.tsx)
(6),
[research-result.test.ts](../../patterns/apps/deep-research/research-result.test.ts)
(3).

[Model calls](#model-calls) · `llmDialog`, `patternTool`, `llmMocks`
(EFFECT-37–47). Autostart and a refined follow-up initiate separate failed first
turns. Preserve user messages, hidden and visible refine input, the result-free
view, search and page-reading tools. Only the
[formatter suite](#retained-module) passes.

### file-share

[main.test.tsx](../../patterns/apps/file-share/main.test.tsx) (12).

The actual multi-upload control `cf-file-input` gives
`probe.tsx:3:9 [Type error] unregistered component`.
`<input type="file" multiple />` gives
`probe.tsx:3:28 [Type error] invalid attribute multiple`. The download anchor
gives `probe.tsx:3:12 [Type error] invalid attribute download` (LANG-55–56,
LANG-109). Keep the per-user profile claim and wish, profile-gated control and
handler, live uploader reference, descriptor order, URLs, size text, empty
upload and removal of exactly the bound row (LANG-12–13, LANG-34, LANG-93,
LIFE-41).

### food-recipe

[food-recipe.test.tsx](../../patterns/apps/food-recipe/food-recipe.test.tsx)
(20), [main.test.tsx](../../patterns/apps/food-recipe/main.test.tsx) (24),
[prepared-food.test.tsx](../../patterns/apps/food-recipe/prepared-food.test.tsx)
(10),
[recipe-analyzer.test.tsx](../../patterns/apps/food-recipe/recipe-analyzer.test.tsx)
(7),
[recipe-logic.test.ts](../../patterns/apps/food-recipe/recipe-logic.test.ts)
(18), [viewer.test.tsx](../../patterns/apps/food-recipe/viewer.test.tsx) (11).

[Model calls](#model-calls) · `generateObject` for extraction, timing and
dietary analysis (EFFECT-19–25). Preserve scaling, ordered photos, review,
apply, group and step moves, stale analysis, failure and retry.

- Prepared Food requires normalized dietary tags, serving and prep bounds, the
  declaration warning and Markdown. The same tag binding as Base gives
  `probe.tsx:1:1 [PLAN-7] invalid executable: Invalid(InvalidEventBinding)`.
  Importing `FS` gives `probe.tsx:1:1 [Unresolved type] no authoring export FS`.
- Cooking View requires live recipe edits, progress through moves and deletion,
  group and step checkboxes and reset. On a labeled `cf-checkbox` bound to
  `oncf-change`, pressing gives `probe.test.tsx:6:11 no activation binding`.
  Filling with `true` leaves `probe.test.tsx:6:65 received false` followed by
  `value: stated true, read false` (LANG-56, LIFE-81/83).
- Recipe logic requires the ordered [image parts](#image-analysis) and
  whitespace-preserving word diffs. `split(/(\s+)/)` gives
  `probe.tsx:3:8 [PLAN-61] use a string separator for split`. The
  `Array.from({length:size+1}, ...)` matrix gives
  `probe.tsx:3:28 [Type error] expected an iterable` (T-LANG-3).

### image-analysis

[content-parts.test.ts](../../patterns/apps/image-analysis/content-parts.test.ts)
(4),
[image-analysis.test.tsx](../../patterns/apps/image-analysis/image-analysis.test.tsx)
(8).

[Model calls](#model-calls) · `generateText` (LANG-65–66). `cf-image-input`
gives `probe.tsx:3:9 [Type error] unregistered component` (LANG-55–56). Both
upload and removal must prefer `allImages`, then `allFiles`, `images`, `files`
and finally an empty list. The test's empty question and sourceless images must
cause no model request.

The separate prompt builder requires tagged parts, question first, data before
URL, preserving order and skipping unusable images. A local `Part[]` built by
`push` gives `probe.tsx:13:16 [Type error] write in a derived value`.
Concatenating two typed part arrays gives
`probe.tsx:1:1 [PLAN-61] unsupported array method concat`. Spreading them gives
`probe.tsx:1:1 [PLAN-61] expected an array element`. Even a one-part tagged list
expectation gives
`probe.test.tsx:6:37 [LIFE-78] unsupported or ill-typed pure test expression`
(LANG-45–46, LANG-100, T-LANG-3).

### meal-orchestrator

[meal-logic.test.tsx](../../patterns/apps/meal-orchestrator/meal-logic.test.tsx)
(19),
[meal-orchestrator-controls.test.tsx](../../patterns/apps/meal-orchestrator/meal-orchestrator-controls.test.tsx)
(18),
[meal-orchestrator.test.tsx](../../patterns/apps/meal-orchestrator/meal-orchestrator.test.tsx)
(16).

[Model calls](#model-calls) · `generateObject` for menu suggestions and link
analysis, plus real recipe and prepared-food children (EFFECT-19–25). Keep dish
search, guest and oven edits, dietary unknowns, review, cancel, apply,
conflicts, timeline and Markdown. The separate meal-logic suite requires
backtracking where greedy placement fails. A module helper with a local
placement stack using `push` and `pop` gives
`probe.tsx:9:16 [Type error] write in a derived value` (LANG-45–46, LANG-116).
The tie-breaker `localeCompare` gives
`probe.tsx:3:8 [Unresolved type] unsupported member localeCompare for String`
(LANG-75, T-LANG-3).

### person-workbench

[main.test.tsx](../../patterns/apps/person-workbench/main.test.tsx) (37).

The [session start](#session-start) blocker applies to each workstream. Preserve
the no-card and stranger refusals, safe links, stale selections, unknown
workstream rejection, orphan detach, recent bucket, kickoff text, desktop
confirmation and pending/withdrawn states. The button and verb must enforce the
same start guard (LANG-30, LIFE-41).

### recommend-a-book

[invitation.test.tsx](../../patterns/apps/recommend-a-book/invitation.test.tsx)
(11), [library.test.tsx](../../patterns/apps/recommend-a-book/library.test.tsx)
(7), [privacy.test.tsx](../../patterns/apps/recommend-a-book/privacy.test.tsx)
(2),
[shared-invitation.test.tsx](../../patterns/apps/recommend-a-book/shared-invitation.test.tsx)
(8), [views.test.tsx](../../patterns/apps/recommend-a-book/views.test.tsx) (28).

[Model calls](#model-calls) · `agent` for reader seeding and visitor suggestions
(EFFECT-39–46). For the creator attestation
`RepresentsCurrentUser<Cfc<WriteAuthorizedBy<{}, typeof retainOriginator>, {ownerPrincipal: CurrentPrincipal}>>`
the diagnostic is
`probe.tsx:1:1 [PLAN-50] ownerPrincipal on entry#default.originator requires an authenticated owner binding independent of the acting principal`.
`cf-owner-view` gives `probe.tsx:3:9 [Type error] unregistered component`
(LANG-25–27, LANG-34, LANG-55, LABEL-75). Keep two no-op retain calls, the
pending owner check, profile guard, manual shelf, creator-only publication and
inbox, visitor-private selection and history. Only reviewed title and author
cross the boundary. Reasons and private suggestions stay with the visitor.

### redactor

[main.test.tsx](../../patterns/apps/redactor/main.test.tsx) (8),
[redaction.test.ts](../../patterns/apps/redactor/redaction.test.ts) (16),
[redactor.test.tsx](../../patterns/apps/redactor/redactor.test.tsx) (21).

[Model calls](#model-calls) · `generateText` (EFFECT-2, EFFECT-6). Applying the
original `exchangeRule` declaration with its verified `TransformedBy` identity
gives `probe.tsx:2:37 [Unresolved type] expected a value export` (LANG-23–27).
Keep vault entries and draft confidential, permit reader display under the role
rule and release only `redactDraft` to the public prompt. Raw submission must
fail. Substitutions, detections and the restored reply stay protected.

The vault test needs the selected category's placeholder and chip, blank
rejection and row removal. `cf-chip` gives
`probe.tsx:3:9 [Type error] unregistered component` (LANG-55). Restoring whole
words with a dynamically constructed expression gives
`probe.tsx:3:23 [Unresolved type] unsupported constructor RegExp` (T-LANG-3).
Dynamic patterns and lookbehind are excluded. The pure suite also checks
accents, collision avoidance, leak detection and distinct stand-ins.

### self-improving-classifier

[classifier-current-item.test.tsx](../../patterns/apps/self-improving-classifier/classifier-current-item.test.tsx)
(5),
[classifier-entry.test.tsx](../../patterns/apps/self-improving-classifier/classifier-entry.test.tsx)
(5),
[classifier-examples.test.tsx](../../patterns/apps/self-improving-classifier/classifier-examples.test.tsx)
(5),
[classifier-logic.test.ts](../../patterns/apps/self-improving-classifier/classifier-logic.test.ts)
(65),
[classifier-reclassify.test.tsx](../../patterns/apps/self-improving-classifier/classifier-reclassify.test.tsx)
(3),
[classifier-review.test.tsx](../../patterns/apps/self-improving-classifier/classifier-review.test.tsx)
(9),
[classifier-rules.test.tsx](../../patterns/apps/self-improving-classifier/classifier-rules.test.tsx)
(5),
[classifier-stored-undo.test.tsx](../../patterns/apps/self-improving-classifier/classifier-stored-undo.test.tsx)
(3),
[classifier-suggestions.test.tsx](../../patterns/apps/self-improving-classifier/classifier-suggestions.test.tsx)
(5),
[classifier-undo-dismiss.test.tsx](../../patterns/apps/self-improving-classifier/classifier-undo-dismiss.test.tsx)
(4),
[classifier-undo.test.tsx](../../patterns/apps/self-improving-classifier/classifier-undo.test.tsx)
(5),
[self-improving-classifier.test.tsx](../../patterns/apps/self-improving-classifier/self-improving-classifier.test.tsx)
(8).

[Model calls](#model-calls) · `generateObject` for classification and rule
generation (LANG-65–66). Keep pending and busy behavior, review, examples,
reclassification, suggestion filtering, scoring, correction and all undo paths
including stored records. The separate logic suite needs safe user-supplied
rules, including the rejection of dangerous or invalid ones.
`new RegExp(s.name,"i")` gives
`probe.tsx:3:8 [Unresolved type] unsupported constructor RegExp`. The standard
library excludes nonconstant patterns (LANG-70, T-LANG-3).

### smart-rubric

[smart-rubric.test.tsx](../../patterns/apps/smart-rubric/smart-rubric.test.tsx)
(46).

[Model calls](#model-calls) · `generateObject`, `llmMocks` (EFFECT-19–25). Keep
Quick Add preview, fit checks, accept, error and clear, weighted numeric and
categorical scoring, range guards, stable ties, manual order, pin collisions and
shrinkage, dimension edits and the Markdown projection.

### store-mapper

[store-mapper-aisles.test.tsx](../../patterns/apps/store-mapper/store-mapper-aisles.test.tsx)
(18),
[store-mapper-departments.test.tsx](../../patterns/apps/store-mapper/store-mapper-departments.test.tsx)
(11),
[store-mapper-view.test.tsx](../../patterns/apps/store-mapper/store-mapper-view.test.tsx)
(12),
[store-mapper.test.tsx](../../patterns/apps/store-mapper/store-mapper.test.tsx)
(38).

[Model calls](#model-calls) · `generateObject` for aisle signs (LANG-65–66). The
aisles suite needs a failed real request path and separate rendered Merge, Add
and Add All actions. Keep photo visibility, gap detection, sorted aisles,
department moves, deduplication, corrections, entrance and wall layout and the
outline. A held aisle or department must survive edits and still target the same
row for removal or relocation (LANG-93).

### story-weaver

[main.test.tsx](../../patterns/apps/story-weaver/main.test.tsx) (17),
[story-logic.test.ts](../../patterns/apps/story-weaver/story-logic.test.ts) (7),
[story-weaver.test.tsx](../../patterns/apps/story-weaver/story-weaver.test.tsx)
(26).

[Model calls](#model-calls) · `generateObject` for synopsis ideas, options and
summaries (EFFECT-19–25). Preserve attempt numbers, branching, confirmation
before pin loss, instructions, respins and Markdown. The logic suite also needs
unchanged sibling identity and the parent hash used by `withPinned`.
`charCodeAt(0)` gives
`probe.tsx:3:8 [PLAN-61] unsupported string method charCodeAt`. The numeric
shift in the hash gives
`probe.tsx:3:17 [Type error] invalid operands for <<: Number and Number`
(LANG-75, T-LANG-3).

### topic-workbench

[main.test.tsx](../../patterns/apps/topic-workbench/main.test.tsx) (42).

The [session start](#session-start) blocker applies to topic sessions. Keep
harness availability, mode, topic text, inert unconfigured sources, distinct
connector keys, attach and detach by controls and verbs, refusal, pending and
withdrawal with and without a queue, repeated desktop confirmations and
attachments surviving a deleted session.

### Session start

Both workbenches import the connector command builder in
[workbench/start.ts](../../patterns/product/workbench/start.ts). A handler
reducing the UUID draw to `ctx.random() < 0.5` gives
`probe.tsx:4:12 [PLAN-4] call a resolved helper`. Encoding a typed
`JSON.stringify({source:s.name,action:"start"})` gives
`probe.tsx:4:12 [PLAN-35] use a constant scalar capture`. Keep the connector's
UUID shape, replayable randomness, owner and source checks, session-local picks,
exact command envelope, idempotence and withdrawal through the one
`WriteAuthorizedBy` handler. A caller-supplied identifier or an unprotected
queue changes the contract (LANG-25, LANG-30, LANG-33–34, LABEL-46–47,
T-LANG-3).

## Verification

The base is the task branch's starting commit. The tools at the requested shared
path changed during verification. These are the SHA-256 digests for the final
probes and tests.

```text
049b030dfde9ad1adbb9e1a1aab56866c2e9490bd9b4cefbb0674d5e31c14208  cf-row
dd8ca335341a8be5307675f2c0693fae9431f019e5490264aac829c074271865  commonfabric-compiler
```

Run from the checkout root with
`CARGO_TARGET_DIR=/Users/berni/labs-worktrees/compiled-row-v2/runtime/core/target`
exported.

- `deno task check-row-patterns` verified 11 entries and 23 plans including the
  one new entry. The task invokes Cargo. To avoid rebuilding Rust, a temporary
  launcher checked the exact `cargo run` prefix and forwarded every compiler
  argument to `$CARGO_TARGET_DIR/debug/commonfabric-compiler`. The launcher was
  removed after use.
- `$CARGO_TARGET_DIR/debug/cf-row test patterns-row/apps/deep-research/research-result.test.tsx`
  passed all four tests at seed 0. The result covers the formatter. Dialog
  execution remains blocked.
- In a separate comparison, the untouched counter passed 3/3 on the initial
  runner. The updated runner passed 1/3. The bounds and one-sided cases stopped
  at `main.test.tsx:1:1 setup` with `instantiate: Refused(Invalid)`. This also
  occurred for omitted top-level optional inputs in a formatter probe. The
  retained input binds the research record and exercises the absence of its
  result as well as absent fields within a result (LANG-17, LIFE-78–80).
