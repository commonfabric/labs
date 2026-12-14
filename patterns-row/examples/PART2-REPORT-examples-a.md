# Wave 72a · Examples 1–36

Base `c9774a38cb`. **5 directories pass native tests, 31 are blocked.** The five
entries have **11 passing cases in five files**, including four rewritten
siblings and one new editor test. Of 51 original sibling `*.test.tsx` files, 47
remain open. Four directories had no sibling. The category-wide suite, plain
`*.test.ts` files and browser integrations are outside these counts.

## Coverage

The source column links to each original directory. Test names omit `.test.tsx`.
A blocked row lists a required operation and the exact message from a reduced
prebuilt `cf-row test` probe at seed 0. It covers the whole directory, even when
only one operation was needed to establish the blocker. These probes were
removed. Compiler failures exit 2. A missing control or failed setup exits 1.
Requirement IDs identify the contract to investigate.

| #  | Source                                                                                            | Original siblings                                                                                                                                              | Result                                                                                   | Coverage or blocker                                                                                                                                                                                                                                                                                                      |
| -- | ------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| 1  | [arbitrary-wish-example](../../patterns/examples/arbitrary-wish-example/)                         | —                                                                                                                                                              | Blocked                                                                                  | LANG-113, DATA-92. `no authoring export wish`. A named home or space input cannot express a changing query over home, current space and an arbitrary DID.                                                                                                                                                                |
| 2  | [array-in-cell-with-remove-editable](../../patterns/examples/array-in-cell-with-remove-editable/) | `array-in-cell-with-remove-editable`                                                                                                                           | [Native](array-in-cell-with-remove-editable/array-in-cell-with-remove-editable.test.tsx) | 3 pass. `groceries`, `duplicates`, `drafts`.                                                                                                                                                                                                                                                                             |
| 3  | [aside](../../patterns/examples/aside/)                                                           | `aside`                                                                                                                                                        | Blocked                                                                                  | LANG-52, LANG-55. `<cf-autolayout tabNames={["Main","Second"]}/>` gives `unregistered component`. Needs two mobile tabs, full desktop panels, left and right sidebar slots, header, footer and four buttons.                                                                                                             |
| 4  | [cf-chart-demo](../../patterns/examples/cf-chart-demo/)                                           | —                                                                                                                                                              | Blocked                                                                                  | LANG-52, LANG-55. `<cf-chart height={200}/>` and `<cf-line-mark $data={[1,2]}/>` each give `unregistered component`. Needs real chart marks, axes and grid, layered area and line, bars, dots and sparkline.                                                                                                             |
| 5  | [cf-checkbox-cell](../../patterns/examples/cf-checkbox-cell/)                                     | `cf-checkbox-cell`                                                                                                                                             | [Native](cf-checkbox-cell/cf-checkbox-cell.test.tsx)                                     | 1 pass. `features`.                                                                                                                                                                                                                                                                                                      |
| 6  | [cf-code-editor-cell](../../patterns/examples/cf-code-editor-cell/)                               | —                                                                                                                                                              | [Native](cf-code-editor-cell/cf-code-editor-cell.test.tsx)                               | 1 pass. New `preview` test.                                                                                                                                                                                                                                                                                              |
| 7  | [cf-picker](../../patterns/examples/cf-picker/)                                                   | `cf-picker`                                                                                                                                                    | Blocked                                                                                  | LANG-54, LANG-55. `<cf-picker/>` gives `unregistered component`. The same three instances and index must drive both picker and preview. Keep the Note and both bounded navigation controls.                                                                                                                              |
| 8  | [cf-render](../../patterns/examples/cf-render/)                                                   | `cf-render`                                                                                                                                                    | Blocked                                                                                  | LANG-54, LIFE-81. `{counter}` after binding the parent value gives `[PLAN-35] use a constant scalar capture`. With the JSX child alone the parent press fails with `control not found; received []`.                                                                                                                     |
| 9  | [cf-render-subpath](../../patterns/examples/cf-render-subpath/)                                   | —                                                                                                                                                              | Blocked                                                                                  | LANG-52, LANG-108. `no authoring export TILE_UI`. Needs a present main view, a missing sidebar and an independently addressable tile.                                                                                                                                                                                    |
| 10 | [cf-tags](../../patterns/examples/cf-tags/)                                                       | `cf-tags`                                                                                                                                                      | Blocked                                                                                  | LANG-56, LIFE-81. `<cf-tags tags={s.tags} oncf-change={update(s)}/>` gives `[PLAN-7] invalid executable: Invalid(InvalidEventBinding)` for both `{tags:string[]}` and `{detail:{tags:string[]}}`. Requires changing and clearing the actual editor.                                                                      |
| 11 | [cfc-agent-prompt-injection-demo](../../patterns/examples/cfc-agent-prompt-injection-demo/)       | `cfc-agent-prompt-injection-demo`, `model-turns`                                                                                                               | Blocked                                                                                  | EFFECT-41, EFFECT-43, EFFECT-44. `no authoring export llmDialog`. The subpath gives `` external module `@commonfabric/pattern-language/dialog` ``. Preserve model turns, opaque results, tool authority and observation ceilings.                                                                                        |
| 12 | [cfc-authorized-save](../../patterns/examples/cfc-authorized-save/)                               | `cfc-authorized-save`, `untrusted-save`                                                                                                                        | Blocked                                                                                  | PLAN-50, LABEL-25. Gesture evidence for `savedTitle`. A direct send and the host shortcut must both fail before a reviewed click succeeds.                                                                                                                                                                               |
| 13 | [cfc-authorship-chat](../../patterns/examples/cfc-authorship-chat/)                               | `cfc-authorship-chat`                                                                                                                                          | Blocked                                                                                  | LANG-25, LANG-55, PLAN-50. `` invalid or unsupported Cfc declaration `integrity` `` and `unsupported policy or wrapper Integrity on entry#default.verifiedMessage`. `<cf-cfc-authorship>` gives `unregistered component`. Verify the persisted signer against each claim, including the forged and unsigned messages.    |
| 14 | [cfc-exchange-rules](../../patterns/examples/cfc-exchange-rules/)                                 | `blessed-computation`, `blessed-object`, `custody-answer-room`, `custody-projector`, `derived-release`, `direct-release`, `imported-policy`, `witnessed-chain` | Blocked                                                                                  | PLAN-50, LABEL-13. `exchangeRule({appliesTo:THIS_POLICY,…})` gives `expected a value export`. Preserve conditions, witnesses and custody across all eight suites.                                                                                                                                                        |
| 15 | [cfc-group-chat-demo](../../patterns/examples/cfc-group-chat-demo/)                               | `main`, `multi-user`                                                                                                                                           | Blocked                                                                                  | PLAN-50, LABEL-25. Gesture evidence for `profile`. A string admin claim also gives `AddIntegrity requires a structured current-principal claim`. Keep the provenance, roster, multi-user controls and refusal paths.                                                                                                     |
| 16 | [cfc-input-cell-demo](../../patterns/examples/cfc-input-cell-demo/)                               | `briefing`, `seed`                                                                                                                                             | Blocked                                                                                  | LANG-23, PLAN-50. `Confidential<string, readonly ["demo-secret"]>` gives `unresolved Confidential policy on entry#default.secret`. Only the briefing should inherit the secret label. Keep the city and climate independent.                                                                                             |
| 17 | [cfc-render-policy-demo](../../patterns/examples/cfc-render-policy-demo/)                         | `cfc-render-policy-demo`                                                                                                                                       | Blocked                                                                                  | LANG-55, LABEL-25. Gesture evidence for `revealSensitive`. `<cf-cfc-render-boundary>` gives `unregistered component`. Keep direct rendering blocked and support reviewed reveal and conceal.                                                                                                                             |
| 18 | [cfc-row-label-mailbox](../../patterns/examples/cfc-row-label-mailbox/)                           | `cfc-row-label-mailbox`                                                                                                                                        | Blocked                                                                                  | LABEL-36–40, PLAN-50. SQLite and row policy probes below. Preserve sender, recipients, owner, DMARC, alias handling, skim, count refusal and insert gate.                                                                                                                                                                |
| 19 | [cfc-row-label-records](../../patterns/examples/cfc-row-label-records/)                           | `cfc-row-label-records`                                                                                                                                        | Blocked                                                                                  | LABEL-36–40, PLAN-50. SQLite and row policy probes below. The diagnosis ceiling must admit both rows while the extra PII label refuses SSNs.                                                                                                                                                                             |
| 20 | [cfc-spec-gallery](../../patterns/examples/cfc-spec-gallery/)                                     | `cfc-spec-gallery`                                                                                                                                             | Blocked                                                                                  | PLAN-50, LABEL-25. Gesture evidence for `forwardedNote`. Keep the reviewed preview, research and link release flows.                                                                                                                                                                                                     |
| 21 | [cfc-staged-publish](../../patterns/examples/cfc-staged-publish/)                                 | `cfc-staged-publish`, `untrusted-stages`                                                                                                                       | Blocked                                                                                  | PLAN-50, LABEL-25. Gesture evidence for `savedTitle`, `reviewedTitle` and `publishedTitle` separately. Each stage owns its snapshot and depends on the preceding stage.                                                                                                                                                  |
| 22 | [cfc-trusted-component-examples](../../patterns/examples/cfc-trusted-component-examples/)         | `cfc-trusted-component-examples`, `confirmation-release-examples`, `disclaimer-examples`, `process-examples`, `send-publish-examples`                          | Blocked                                                                                  | PLAN-50, LABEL-25. Gesture evidence for `sentMessage`. Preserve the confirmation, disclaimer, process, send and publish surfaces.                                                                                                                                                                                        |
| 23 | [cfc-trusted-surfaces](../../patterns/examples/cfc-trusted-surfaces/)                             | `cfc-trusted-surfaces`                                                                                                                                         | Blocked                                                                                  | LANG-108, PLAN-50. `` outside bundle `../../system/cfc/trusted-surfaces/mod.ts` ``. The required barrel also needs gesture evidence for `savedTitle`. An index page alone would lose the re-exports.                                                                                                                     |
| 24 | [clock](../../patterns/examples/clock/)                                                           | `clock`                                                                                                                                                        | Blocked                                                                                  | LANG-47, T-VIEW-20. `no authoring export wish`, `unknown field time` and `unknown field timeBucket` for the context. `new Date(ctx.utcDay*86400000)` gives `unsupported constructor Date`. A UTC day cannot drive a one-second local clock.                                                                              |
| 25 | [compiler](../../patterns/examples/compiler/)                                                     | `compiler`                                                                                                                                                     | Blocked                                                                                  | LANG-108, PLAN-5. `no authoring export compileAndRun`. Preserve live compile errors, corrections and navigation to the resulting piece.                                                                                                                                                                                  |
| 26 | [counter](../../patterns/examples/counter/)                                                       | `counter`                                                                                                                                                      | [Native](counter/counter.test.tsx)                                                       | 3 pass. `sequence`, `buttons`, `teens`.                                                                                                                                                                                                                                                                                  |
| 27 | [do-list](../../patterns/examples/do-list/)                                                       | `do-list`                                                                                                                                                      | Blocked                                                                                  | LANG-56, LIFE-81, EFFECT-43. The `sourceCell` attachment drop gives `[PLAN-7] invalid executable: Invalid(InvalidEventBinding)`. The embedded Suggestion needs `llmDialog`, which gives `no authoring export llmDialog`.                                                                                                 |
| 28 | [drag-drop-demo](../../patterns/examples/drag-drop-demo/)                                         | `drag-drop-demo`                                                                                                                                               | Blocked                                                                                  | LANG-56, LIFE-81. Dragging the item row through `$cell` into the zone gives `[PLAN-7] invalid executable: Invalid(InvalidEventBinding)`. Drop Beta by reference and remove it while keeping the available items.                                                                                                         |
| 29 | [fair-share](../../patterns/examples/fair-share/)                                                 | `ledger`, `main`                                                                                                                                               | Blocked                                                                                  | LANG-91, LABEL-92, LIFE-78. Byte fixtures and profile evidence below. Keep shared ledger arithmetic, cascades, per-user selection, drafts and identity through picture backfill.                                                                                                                                         |
| 30 | [fetch-json](../../patterns/examples/fetch-json/)                                                 | `fetch-delay`, `fetch-json`, `fetch-mock`                                                                                                                      | Blocked                                                                                  | LANG-65, LANG-66. `no authoring export fetchJson` and `no authoring export fetch`. Need real fetch state, delayed mocks, clearing a stale result and updating the link.                                                                                                                                                  |
| 31 | [fetch-program-test](../../patterns/examples/fetch-program-test/)                                 | `fetch-program-test`                                                                                                                                           | Blocked                                                                                  | LANG-65, LANG-108. `no authoring export fetchProgram` and `no authoring export compileAndRun`. Distinguish success, compile failure and missing program.                                                                                                                                                                 |
| 32 | [form-demo](../../patterns/examples/form-demo/)                                                   | `form-demo`                                                                                                                                                    | [Native](form-demo/form-demo.test.tsx)                                                   | 3 pass. `directory`, `form`, `sessions`.                                                                                                                                                                                                                                                                                 |
| 33 | [group-chat-lobby](../../patterns/examples/group-chat-lobby/)                                     | `group-chat-lobby`                                                                                                                                             | Blocked                                                                                  | LANG-113–115, LANG-88. Comparing `user.profile===profile` from a home wish gives `[PLAN-61] use a numeric or boolean comparison`. An instance reference gives `[PLAN-61] project the member from its instance input`. Also `no authoring export navigateTo`. Preserve renaming, same-name users, reset and room handoff. |
| 34 | [group-chat-room](../../patterns/examples/group-chat-room/)                                       | `group-chat-room`                                                                                                                                              | Blocked                                                                                  | LANG-55, EFFECT-50–51. `<cf-image-input>` gives `unregistered component`. A file input with an image-array event gives `[PLAN-7] invalid executable: Invalid(InvalidEventBinding)`. Keep actual file preview, discard and send, swapped views, reactions and session expiry.                                             |
| 35 | [iframe-cursor-canvas](../../patterns/examples/iframe-cursor-canvas/)                             | `main`                                                                                                                                                         | Blocked                                                                                  | CLIENT-74, LANG-109. `no authoring export dataFile` and `invalid attribute $context`. The real guest requires read-only input, per-user output, shared state and volatile cursors.                                                                                                                                       |
| 36 | [iframe-donut-menu](../../patterns/examples/iframe-donut-menu/)                                   | `main`                                                                                                                                                         | Blocked                                                                                  | CLIENT-74, LANG-109. `dataFile.urls` gives `no authoring export dataFile`. Also `invalid attribute assets` and `no authoring export FS`. Keep shipped pictures, shared favorite and Markdown output. Absence maps to `undefined` under LANG-96–98.                                                                       |

## What the passing tests cover

The [runner](../../runtime/core/workloads/src/pattern_test/controls.rs) checks
the active projection for a unique role and accessible name. A `fills` step on a
node without an input or change binding verifies that match and stages the
supplied value without dispatching an event. The tests use that behavior for
positive presence and text assertions. No handler reads these staged values.
Real edits use the bound controls. Property checks in plain evaluation
supplement the native assertions.

- **Editable list** follows the Groceries sequence in order, including both
  append paths, renaming milk, removing eggs and retaining bread. The original
  combined row and event arrow gives
  `[PLAN-61] use a parameterless event arrow`. Edit selects a row for the
  current session before the input changes it. Removing a row invalidates
  pending positions. Additional cases cover duplicates, stale edits, reader
  refusal and simultaneous drafts.
- **Checkbox** starts both examples with the original values, checks the
  rendered statuses and toggles the tracked control in both directions. The row
  control uses `checked` and click activation. The handler shows its most recent
  change in a session-local log in place of a console message. The second writer
  checks the shared state and absence of the first writer's log.
- **Code editor** binds `cf-code-editor` to shared `Text`. The new test uses the
  writer's `setContent` verb, checks the preview and an independent editor, and
  verifies refusal for a reader. A literal in native test setup gives
  `expected Opaque, received Literal("const x = 1;")`. Native editing here
  exercises `applyChanges`. Cursor stability requires browser coverage.
- **Counter** retains the two initial values, the entire signed sequence and
  both button presses on the third instance. Assertions check the rendered
  ordinal and name. Extra cases check 11–13 and refusal for a reader.
- **Form** checks the original two cards, roles, badge colors, blank creation,
  cancel, dismiss, edit, duplicate removal and empty state. The named
  `EditPerson` and default directory share one implementation. The second
  instance submits Linus, edits Ada and discards another edit. A third case
  checks session isolation and committed changes. The dialog uses a native form.
  The visible submit button requires both fields. The synthetic blank submission
  dispatches the form event directly, as in the original test.

Native list setup requires row references. Literal seeds gave
`invalid value {"text":"milk"} for TypeId(2)` and
`invalid value {"email":"ada@example.com","name":"Ada","role":"admin"} for TypeId(2)`.
The tests create those rows through `addItem` or the form before checking the
same initial contents. Separate `runPlainProbe` checks used the literal seeds
and the actual five entry sources. They checked list input values through the
complete sequence, badge colors, prefilled form fields and button type, seeded
Markdown binding and language, checkbox properties and both counter callbacks.

## Shared diagnostics

### Reviewed actions

Each gesture evidence entry above names the field substituted for `FIELD` in
this diagnostic from
[policy lowering](../../runtime/core/compiler/src/lower/schema.rs). The
declaring type is accepted. The compiler requires evidence before issuing an
executable (PLAN-50, LABEL-25, CLIENT-65–66).

```text
main.tsx:1:1 uiContract on entry#default.FIELD requires verified gesture evidence bound to the action, surface and disclosure
```

For example,
`TrustedActionUiContract<string,"TrustedSaveTitle","TrustedSaveSurface",["TrustedSaveSurface"]>`
on `savedTitle` gives that refusal. `TrustedActionWrite` and an explicit `Cfc`
wrapper on the authorized write also fail. Passing a markup attribute gives
`invalid attribute data-ui-pattern`. For authorship chat, attempting to mint
Alice's fixed claim gives
`AddIntegrity requires a structured current-principal claim`.

### SQL labels

Both mailbox and records give `no authoring export cfSqlite` and
`no authoring export sqliteDatabase`. Collection versions using a data-dependent
User subject give `unresolved Confidential policy on entry#default.emails.body`
and `unresolved Confidential policy on entry#default.records.diagnosis`. The
extra column restriction gives
`unresolved Confidential policy on entry#default.records.ssn` for both `["pii"]`
and a structured Resource. A hard-coded refusal would lose the empty-table case
and the label composition test.

### Controls and attachments

For `cf-render`, mounting only `<Counter value={s.value}/>` and pressing
`button("inc to 1")` from the parent reproduces the missing control. The
[control walk](../../runtime/core/workloads/src/pattern_test/controls.rs) visits
list projections but skips applications and member views. A direct
`<cf-render $cell={Counter({value:s.value})}/>` gives
`[PLAN-61] use an unscoped library input`.

Both drop examples also failed with `no activation binding` when pressing a drop
zone in isolation. A `drops` step gives
`[LIFE-78] invalid test step or outcome`. LIFE-81 and LIFE-83 require a way to
exercise the actual drop with its source identity.

### Fair Share

A join event with `picture: new Uint8Array([1,1])` gives
`[LIFE-78] unsupported or ill-typed pure test expression`. Constructing it in a
handler gives `unsupported constructor Uint8Array`. The byte fixture is
necessary to distinguish existing images, blobs and avatar text. The live
profile also needs integrity checks. Imports give
`no authoring export profileOwnerOf` and
`no authoring export writtenPrincipalOf`. A current-principal `hasIntegrity`
probe gives `[PLAN-61] unsupported authoring call`. The avatar probe gives
`invalid attribute bytes`.

## Verification

The requested prebuilt `cf-row` and `commonfabric-compiler` came from
`/Users/berni/labs-worktrees/compiled-row-v2/runtime/core/target/debug`. The row
checker invokes Cargo. To avoid rebuilding Rust, a temporary launcher inside the
owned counter directory checked the exact
`cargo run --quiet --locked -p commonfabric-core-compiler --bin commonfabric-compiler --`
prefix, forwarded all compiler arguments to that binary and was removed.
`check-row-patterns` verified 16 entries and 28 plans, including all five new
entries. The host boundary and pattern tier gates passed. The workspace type
check, legacy pattern check and append-only baseline gate also passed. The
test-gap dry run selected no additional tests against the base.

These results establish local native coverage. Browser delivery, focus, styling
and deployment remain unverified under LIFE-39–44 and T-LANG-16.
