# Wave 68b · System utilities A

At `158b9eb264`, **0 of 10 rebuilt, 10 blocked**. All 10 original sibling test
files remain open. They contain 111 assertion steps, counting repeated checks.
The inspector has no sibling test. The catalog has two.

I ran the shared debug `cf-row test` at seed 0 separately on reduced probes for
each pattern and on the catalog fake. All 11 stopped during compilation (exit
2). **0 tests ran and 0 passed.** I removed the probes. The commit contains only
this report. LIFE-39 through LIFE-44 and LANG-78 require whole-pattern parity.

## Results

The links point to the original tests or the inspector source. Counts in the
second column refer to their assertion steps. The pass column counts only native
counterparts. Locations below belong to the formatted probes, relative to their
directories. `commonfabric-compiler --compile` supplies the diagnostic class in
brackets.

| Pattern                |                                                                                                                          Original assertions | Status  | `cf-row test` passed | Required behavior and native diagnostic                                                                                                                                                                                                                                                                                            |
| ---------------------- | -------------------------------------------------------------------------------------------------------------------------------------------: | ------- | -------------------: | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| agent-queue            |                                                                                 [18](../../patterns/system/agent-queue/agent-queue.test.tsx) | blocked |                    0 | LANG-25, LANG-27, PLAN-50. Preserve the owner, represented principal and sole authorized writer of `agentRunner`. `main.tsx:1:1 [PLAN-50] unsupported policy or wrapper Cfc on entry#default.agentRunner`                                                                                                                          |
| agent-run              |                                                                                     [14](../../patterns/system/agent-run/agent-run.test.tsx) | blocked |                    0 | LANG-33, LANG-107, T-LANG-3. Request cancellation once with `new Date(ctx.time * 1000).toISOString()`. `main.tsx:26:27 [Unresolved type] unsupported constructor Date`. The age calculation at `Date.parse(submittedAt)` also gives `[Unresolved type] unresolved name Date`.                                                      |
| backlinks-index        |                                                                          [5](../../patterns/system/backlinks-index/backlinks-index.test.tsx) | blocked |                    0 | LANG-52, LANG-55, PLAN-5. Render one `cf-render` chip per visible piece. `main.tsx:46:13 [Type error] unregistered component`. The backlink's `cf-cell-link` gives `[Type error] invalid attribute $cell`.                                                                                                                         |
| favorites-manager      |                                                                      [5](../../patterns/system/favorites-manager/favorites-manager.test.tsx) | blocked |                    0 | LANG-113–114, XSPACE-39. Render the guarded Home `favorites` list. `main.tsx:1:1 [PLAN-61] Handle refusal before reading a wished collection`. LANG-52, PLAN-5. `cf-cell-link` gives `[Type error] invalid attribute $cell` and `cf-tags` gives `[Type error] unregistered component`.                                             |
| journal                |                                                                                          [6](../../patterns/system/journal/journal.test.tsx) | blocked |                    0 | LANG-47, LANG-107, LIFE-42. For entries at least a week old the test expects `new Date(timestamp).toLocaleDateString()`. `main.tsx:32:10 [Unresolved type] unsupported constructor Date`. The language's Dates row also excludes host locale reads.                                                                                |
| knowledge-graph        |                                                                         [15](../../patterns/system/knowledge-graph/knowledge-graph.test.tsx) | blocked |                    0 | EFFECT-37–42, LANG-70, PLAN-5. Build and Rebuild require a tool-using dialog. `main.tsx:1:1 [Unresolved type] no authoring export llmDialog`. Importing the plain evaluation helper gives `` [PLAN-3] external module `@commonfabric/pattern-language/dialog` ``.                                                                  |
| mentionables-inspector |                                                        [No sibling](../../patterns/system/mentionables-inspector/mentionables-inspector.tsx) | blocked |                    0 | LANG-53, LANG-113–114, XSPACE-39. List the guarded space export `mentionable`. `main.tsx:1:1 [PLAN-61] Handle refusal before reading a wished collection`. LANG-52, PLAN-5. The clickable `cf-cell-link` gives `[Type error] invalid attribute $cell`.                                                                             |
| omnibox-fab            |                                                                                 [16](../../patterns/system/omnibox-fab/omnibox-fab.test.tsx) | blocked |                    0 | LANG-52, LANG-56, PLAN-5. Bind `cf-fab` with toggle, Escape and backdrop events. `main.tsx:24:7 [Type error] unregistered component`. EFFECT-37–42. The chat also needs `llmDialog`, which gives `[Unresolved type] no authoring export llmDialog`.                                                                                |
| pattern-catalog        | [27](../../patterns/system/pattern-catalog/pattern-catalog.test.tsx) + [3 fake](../../patterns/system/pattern-catalog/fake-catalog.test.tsx) | blocked |                0 + 0 | LANG-25, LANG-27, PLAN-50, LABEL-25. Require the trusted Get it action and the tapper's authorship. `main.tsx:17:3 [Unresolved type] write a supported TrustedActionWrite type with its arguments`. The reviewed `cf-pattern-install` control gives `[Type error] unregistered component`. See the independent fake failure below. |
| piece-grid             |                                                                                    [2](../../patterns/system/piece-grid/piece-grid.test.tsx) | blocked |                    0 | LANG-52, LANG-55, PLAN-5, LIFE-42. Show a navigable tile and chip per non-self piece. `main.tsx:19:11 [Type error] unregistered component` at `<cf-render variant="tile" $cell={piece} />`. Two pieces must yield four renders.                                                                                                    |

## Shared blockers and reproduction notes

- **Wished lists.** Both the Home and space cases fail even with an explicit
  unavailable branch and a readiness guard. The same result with plain text
  isolates list lowering from link support. Replacing `isUnavailable` with
  `isRefused` gives `[PLAN-61] unsupported authoring call` (LANG-92).
  [List lowering](../../runtime/core/compiler/src/lower/view/list.rs) rejects a
  source with a wish before it scans the list. A refused list cannot be
  presented as an empty list. The reduced space case is below.

  ```tsx
  import {
    isReady,
    isUnavailable,
    pattern,
    type PatternState,
    UI,
    type Wish,
  } from "@commonfabric/pattern-language";
  interface Piece {
    name: string;
  }
  interface Input {
    mentionable: Wish<Piece[], "space", "mentionable">;
  }
  export default pattern((s: PatternState<Input>) => ({
    name: "Mentionable Inspector",
    [UI]: (
      <div>
        {isUnavailable(s.mentionable) && <p>Unavailable</p>}
        {isReady(s.mentionable) &&
          s.mentionable.map((item) => <span>{item.name}</span>)}
      </div>
    ),
  }));
  ```

- **Component and reference bindings.** The
  [compiler table](../../runtime/core/compiler/src/table.rs) lacks the render,
  tag editor, floating assistant and install controls above. It lists `cell` for
  `cf-cell-link`. The [JSX declaration](../../runtime/html/src/jsx.d.ts)
  declares `$cell`. Names alone cannot navigate to the original references
  (LANG-3, LANG-10, T-LANG-20).
- **Policy representation.** The queue requires
  `RepresentsCurrentUser<Cfc<WriteAuthorizedBy<T, typeof setAgentRunner>, { ownerPrincipal: CurrentPrincipal }>>`.
  The catalog requires
  `AuthoredByCurrentUser<TrustedActionWrite<Request, typeof requestGetIt, "PatternCatalogRequestGetIt", "PatternCatalogGetIt">>`.
  Both reduced patterns passed the workspace's row TypeScript check. Losing
  either policy would change who can write. User scope alone grants no such
  protection (LANG-13).
- **Time.** The agent view needs ISO input and output. The journal needs the
  viewer's locale for old entries. The queue embeds the agent view. A fixed date
  string or a UTC-only label would change the tested result.
- **Dialog effects.** The graph and assistant both exercise failed model
  replies. The [dialog helper](../../base/pattern-language/src/dialog/mod.ts)
  runs under plain evaluation. Neither its import nor a scripted assistant
  message provides a compiled dialog, its tool calls or its labels.
- **Test observations.** LIFE-79, LIFE-81 and LIFE-83 cover exports, sends and
  control activation. A separate native runner probe on an ordinary mapped list
  failed with `nested view needs a separate projection` on
  `owner.lacks(button("Empty grid", grid))`. Reading `grid[UI]` with `sees` gave
  `expected an instance export`. The
  [test API](../../base/pattern-language/src/test.ts) has no node-count,
  arbitrary text, property, model-mock or external cell mutation step. Checking
  a count computed from inputs would miss a missing rendered node.

## Open test obligations

All 111 assertions still need native counterparts under LIFE-39 and LANG-78. No
behavior has been waived.

- **Queue and run** require schema rejection messages, stale registration
  protection, claim refresh, live links across hosts, costs including zero and
  withheld estimates, age boundaries, terminal states and cancellation. Removing
  a finished entry must keep its record. Queue removal must avoid reading the
  foreign run into the write.
- **Backlinks and favorites** require identity-based recursive listing, opt-out,
  backlink updates visible on the target, trimmed filtering and exact rendered
  counts. Favorites must cover keyed entity clearing, legacy reference removal,
  a no-op for missing selectors and replacement of the user's tags. LANG-46 and
  LANG-51 prohibit writing the target from a derived list.
- **Journal** requires the live minute clock, reverse order, kind labels,
  subject, tags and clearing through the visible control. The test checks row
  text separately from the debug panel.
- **Graph and assistant** require actual Build and Rebuild turns, directional
  neighbors, search, resolved annotations, prompts, pins, drop events, the
  latest reply, dismissal, folding and wish navigation. LANG-113 permits a named
  export only. The assistant's runtime query and navigation also need a contract
  under [Surfaces](../../docs/specs/compiled-row-runtime/24-surfaces.md).
- **Catalog and fake** require caller-specific pages, standalone and parts
  filtering, anonymous and named bylines, remix truncation, publish changes,
  refusal of forged writes and clearing, trusted taps, retry rules, host and
  timestamp checks, availability and live retitling. The fake must follow a
  change from three entries to two and show zero when empty. Its page verb
  writes to the caller's field (LANG-16, LANG-59, LIFE-43). Reducing the event
  field to `result: Writable<{ entries: string[] } | undefined>` gives this
  diagnostic.

  ```text
  fake-catalog.tsx:1:1 [PLAN-14] unsupported value type Writable(Optional(Record({"entries": Field { ty: Array(String, Mutable), attributes: [], readonly: false, default: false }})))
  ```

## Verification

The prebuilt binaries came from `compiled-row-v2/runtime/core/target/debug` at
the same Git revision. The
[tasting fixture](../../runtime/core/compiler/tests/fixtures/pattern-test/main.test.ts)
passed (1 of 1) as a runner check. It contributes zero passes to this batch.

After probe removal, `deno task check-row-patterns` verified the seven existing
entries (19 plans) using the shared target. `check-host-boundary`,
`check-pattern-tiers` and `check-baselines-append-only 158b9eb264` passed. There
are no retained batch test files to run.
