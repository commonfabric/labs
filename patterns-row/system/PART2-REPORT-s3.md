# Wave 68c · System utilities B and Home tests

At `158b9eb264`, **0 of 8 utility ports and 0 of 3 Home test ports are
complete**. All nine directories are blocked. The original 15 test files and the
three Home modules are unchanged. No assertion or behavior is marked dropped.
The readiness criteria are
[LANG-78](../../docs/specs/compiled-row-runtime/02-pattern-language.md#the-language-survey)
and
[LIFE-39–44](../../docs/specs/compiled-row-runtime/13-lifecycle-and-migration.md).

## Native results

I ran temporary compiler probes with the prebuilt
`compiled-row-v2/runtime/core/target/debug/cf-row test --json` at seed 0, one
path per invocation. The table gives one blocking diagnostic for each path. All
15 reported `CompileFailed` (exit 2, `tests: []`, zero steps run). These were
reduced reproductions of required operations. The Common Fabric and Default App
probes repeat one import per group. The three Home probes all test owner
binding. I removed the failing sources under Plan Rule 5.

| Directory          | Status                   | Probe files (each ends in `.test.tsx`)                                       | `cf-row test` result per file                                                              | Requirements at the blocker                               |
| ------------------ | ------------------------ | ---------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------ | --------------------------------------------------------- |
| quick-capture      | Blocked                  | quick-capture                                                                | 2 · `main.tsx:1:1` · `Unresolved type` · `no authoring export llmDialog`                   | EFFECT-37–44, EFFECT-46, LIFE-83                          |
| space-overview     | Blocked                  | space-overview                                                               | 2 · `main.tsx:1:1` · `Unresolved type` · `no authoring export llmDialog`                   | EFFECT-37, EFFECT-41, EFFECT-46, LIFE-81, LIFE-83         |
| suggestion         | Blocked                  | suggestion                                                                   | 2 · `main.tsx:1:1` · `Unresolved type` · `no authoring export llmDialog`                   | EFFECT-37–44, EFFECT-46, LIFE-81, LIFE-83                 |
| suggestion-history | Blocked                  | suggestion-history                                                           | 2 · `main.tsx:1:1` · `PLAN-61` · `project the member from its instance input`              | LANG-62, LANG-84, LANG-113–115, DATA-92, LIFE-78          |
| summary-index      | Blocked                  | summary-index                                                                | 2 · `main.tsx:1:1` · `PLAN-61` · `project the member from its instance input`              | LANG-59, LANG-62, LANG-113–115, DATA-70, LIFE-78, LIFE-81 |
| common-fabric      | Blocked                  | common-fabric, pattern-index-default                                         | 2 each · `main.tsx:1:1` · `Unresolved type` · `no authoring export fetchText`              | LANG-65–66, LANG-70, LANG-86–88, EFFECT-19–24, LIFE-83    |
| chatbot            | Blocked                  | chatbot                                                                      | 2 · `main.tsx:1:1` · `Unresolved type` · `no authoring export llmDialog`                   | LANG-65, EFFECT-19–24, EFFECT-37–42, LIFE-83              |
| default-app        | Blocked by specification | default-app, default-app-members, default-app-participants, default-app-view | 2 each · `main.tsx:1:1` · `Unresolved type` · `no authoring export spaceMembers`           | SPACE-16, SPACE-21, LANG-34, LANG-81, LIFE-41–42          |
| home               | Blocked                  | home, home-refusal-notice, home-shared-space-catalog                         | 2 each · test file at `6:22` · `LIFE-78` · `unsupported or ill-typed pure test expression` | LANG-81, LIFE-78–81, LIFE-83, LIFE-41–43                  |

## What blocks parity

### Dialogs and effects

The
[dialog contract](../../docs/specs/compiled-row-runtime/10-effects-and-agents.md#dialogs-and-agents)
needs a rule that issues a turn, a labeled response, and execution of tools
under the dialog's authority. A minimal authoring import of `llmDialog` fails
before the compiler checks the first call. Importing the
[plain evaluation helper](../../base/pattern-language/src/dialog/mod.ts) instead
gives this diagnostic under the module restrictions of LANG-108.

```text
main.tsx:2:27 [PLAN-3] external module `@commonfabric/pattern-language/dialog`
```

The compiler also reports `no authoring export generateObject` and
`no authoring export fetch` at `main.tsx:1:1`.

The [test declarations](../../base/pattern-language/src/test.ts) have no step
for supplying model or network responses. Keeping the fixture arrays as exported
constants gives `LIFE-78` · `expected a call` at `2:25` for `llmMocks` and
`2:27` for `fetchMocks`. LIFE-81 excludes host element behavior such as
automatic startup. A fixed assistant reply would bypass the effect and its
failure path.

- **Quick Capture** needs live note and notebook registration, the capture verb,
  inline clipboard expansion, two failed turns counted in the transcript, and
  Clear restoring the empty view.
- **Space Overview** needs one analysis request on start, an initially empty
  transcript, structured themes and suggestions, and the Connections section
  present only for the connected example.
- **Suggestion** needs both picker cases and the no-candidate dialog. The latter
  checks initially hidden controls, startup, refinement, answers and question
  options. An absent question or unconfirmed selection uses `undefined` under
  LANG-96–98.
- **Chatbot** needs the fetched models in order, inline paste, independent
  dialog and title failures, the fallback title, pending state and Clear.
- **Common Fabric** needs both the favorite-selected and default index
  responses. The primary test also covers calculator errors and bases, list
  append and malformed storage, sandbox output, profile update and execution of
  the fetched doubler with input 21 and output 42. The compiler reports
  `no authoring export fetchProgram` and `no authoring export compileAndRun` at
  `extra.tsx:1:1`. A statically imported doubler would skip the source fetch,
  validation and installation required by that test.

### Live piece references and wishes

The [member projection](../../runtime/core/compiler/src/lower/data.rs) fails
when a member comes from the collection. The following Summary Index reduction
reproduces the table diagnostic with either `Members<Piece>` or
`InstanceRef<Piece>[]` as the wished value.

```text
import { pattern, type PatternState, isReady, type Wish, type Members }
  from "@commonfabric/pattern-language";
interface Piece { name?: string; summary?: string }
type Input = { mentionable: Wish<Members<Piece>, "space", "mentionable"> };
export default pattern((s: PatternState<Input>) => ({
  entries: isReady(s.mentionable)
    ? s.mentionable.filter((p) => (p.summary ?? "").trim() !== "")
      .map((p) => ({piece:p, name:p.name ?? "", summary:p.summary ?? ""}))
    : [],
}));
```

- **Summary Index** must preserve the piece link, original order, exclusion of
  blank and missing summaries, live filter counts and rows, and independent
  blank, summary, name and no-match queries. With a separate reference on each
  projected row, the test cannot bind `piece: {name: "Recipe"}` as an instance.
  It reports `summary-index.test.tsx:5:44` · `LIFE-78` ·
  `unsupported or ill-typed pure test expression`. A copied name has no instance
  identity.
- **Suggestion History** needs the viewer's tagged favorite, skips malformed
  entries and keeps each live preview and link. Search includes user text,
  joined text parts and timestamps, ignores assistant text and nontext content,
  and returns everything for whitespace. Looking up the favorite by
  `userTags.includes("suggestions")` then reading `source.cell.entries` on its
  instance reference gives the table diagnostic. With a direct
  `Wish<Entry[], "home", "suggestions">`, even a list rendered behind
  `isReady(s.history) && s.history.filter(...).map(...)` gives `main.tsx:1:1` ·
  `PLAN-61` · `Handle refusal before reading a wished collection`. Binding a
  literal as the result instance independently fails at
  `suggestion-history.test.tsx:5:45` with the same LIFE-78 error.

[DATA-92](../../docs/specs/compiled-row-runtime/05-data-model.md) requires a
named root export for a wish. Home keeps favorites private and exports neither
favorites nor a selected history. Resolving the tag needs a provider that
preserves the viewer's access. Likewise the space needs a mentionable provider.
A production plan must distinguish refusal, unavailability and an empty result
(LANG-114). The reduction above isolates the compiler error only.

A separate Summary Index probe isolated the filter gesture from reference
binding. It used a local empty collection, a text field and a sibling
`pieces.filter(...).map(...)` list. It compiled. At seed 0 the
[test control walker](../../runtime/core/workloads/src/pattern_test/controls.rs)
failed the first step (LIFE-81, exit 1, `TestFailed`, 0 passed, 1 failed).

```text
summary-index.test.tsx:7:5
owner.fills(field("Search summaries"), " EGGS ")
nested view needs a separate projection
```

### Membership and visibility

[SPACE-16 and SPACE-21](../../docs/specs/compiled-row-runtime/21-spaces-and-membership.md)
reserve the full membership view for owners and prohibit a stored plan from
reading that list. In `default-app-members`, Bob is a writer who never joins the
roster and still sees Alice and himself in DID order with their actual roles.
Dave appears on the roster without access and sees no member list. The unclaimed
profile counts toward nobody. LANG-81 also prevents converting principals to
text for sorting. Treating roster claims as grants would change who appears and
leak authority information.

This needs a membership contract decision before porting the root. The other
three suites still require identity-based registration, deduplication and
removal, menu and backdrop behavior, note drops and visibility, plus labeled
participant joins with missing, unresolved and duplicate profiles.

### Home

The [Home input](home/model.ts) requires an opaque owner principal. This minimal
application fails in all three files before any step runs.

```text
import { test } from "@commonfabric/pattern-language/test";
import { Home } from "./main.tsx";

export const start = test("Home starts empty", (t) => {
  const owner = t.owner("Ada");
  const home = Home({owner});
  return [owner.sees(home.spaces, [])];
});
```

The other owner bindings produce these LIFE-78 diagnostics.

```text
Home({})             6:21 missing field `owner`
Home({owner: ada})   6:29 unsupported or ill-typed pure test expression
Home({owner: "Ada"}) 6:29 expected Principal, received Literal("Ada")
```

The [runner](../../runtime/core/workloads/src/pattern_test/setup.rs) creates
actors separately from constant creation inputs. It needs a typed way to bind
the generated principal and the initial directory row.

Even with that binding, [Home](home/main.tsx) has three contract gaps.

- **home** checks profile, queue, chat and runner state, favorite removal,
  journal append, DID and legacy-label operations, empty notices and the trusted
  inbox replacement action. The root only projects spaces with membership IDs.
  Several actions are private to the view and the [notice](home/cards.tsx)
  directs the owner to a trusted screen.
- **home-refusal-notice** needs a stranger-created inbox, link identity, reason,
  UTC time and inspection of the explanation's confidentiality label. The card
  receives code, formatted time and an ownership flag. LIFE-83 provides no label
  inspection step. Hidden controls alone cannot establish the label assertion.
- **home-shared-space-catalog** checks normalized routes, durable receipts,
  replay, stale actions, unsupported and exhausted revisions, removal and
  reinsertion, and deletion checks. The model uses numeric revisions and
  increments on retitle where the source requires an unchanged revision. The
  root exposes no catalog or receipts view and no deletion-mark verb.

## Verification

- The workspace type check, lint and formatting checks passed. A focused
  `deno task cfcheck` passed on the nine original entries.
- The prebuilt runner passed the repository's `pattern-test/main.test.ts`
  control at seed 0, one test. This contributes zero ports.
- `deno task check-row-patterns` with the shared target verified the seven
  existing entries, 19 plans including five for Home.
- `deno task check-host-boundary` checked 549 files in 14 source trees.
  `deno task check-pattern-tiers` found 61 marked among 471 sources. Both
  passed, as did the baseline check against the stated base.
- A fresh loopback deployment with prebuilt assets served all four manifest
  files with matching SHA-256 hashes. `cf-row home setup` returned `committed`,
  then `found` for the same instance. The Chrome `row-assets.test.ts` suite
  remains unrun because it builds Rust fixtures.
