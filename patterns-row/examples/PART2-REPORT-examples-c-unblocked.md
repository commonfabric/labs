# Wave 74b · Examples after Wave 71

**One new example passes all seven original assertion steps.** The
[Summary Index Tester](summary-index-tester/PARITY.md) adds three native cases
in two files. All **37 cases in 15 files across 14 directories** pass at each of
seeds 0 and 42. The counts include the two independently tested parts from
[Wave 72b](PART2-REPORT-examples-b.md).

The starting commit is `0d554acecf` on `compiled-row/v2`. Of the 71 directories
in [the original examples](../../patterns/examples/), 13 already have retained
work. The retry covers all other 58 directories from
[Wave 72a](PART2-REPORT-examples-a.md) and Wave 72b. The 57 open directories
below have no retained prototypes. Results for these directories are reduced
native probes at seed 0. The probes stop at a required operation that fails.
Compiler diagnostics exit 2. Setup, activation and assertion failures exit 1.

## What the setup fixes unlock

- **summary-index-tester** · An empty collection now binds. The rebuilt browser
  takes Groceries and Trip plan as writable rows and renders `cf-cell-link` with
  the actual row reference. The standalone view uses the linked piece from each
  offered entry. The original no-index case passes. Supplying a literal in place
  of an `InstanceRef` still gives
  `unsupported or ill-typed pure test expression`. Plain evaluation also
  verifies link identity across both views. See the
  [test map](summary-index-tester/PARITY.md) for the input shapes and limits.
- **scoped-group-chat** · Literal Garden and Library rows and an immediate
  native input with form submission work in the runner. Four prototype cases
  passed, including same-user sessions, two identically named rooms, first-room
  fallback, author alignment, reader refusal and stranger refusal.
  `check-row-patterns` rejected all three single-line inputs with TS2322,
  `Property 'onInput' does not exist`. A textarea changes Enter behavior. On
  `cf-input` with `timingStrategy="immediate"`, filling an `oncf-input` field
  gives `value: stated "Hello", read "Hi"`. Pressing the `oncf-submit` field
  gives `no activation binding`. A button alone cannot satisfy submit-on-enter.
  All three sibling files remain open. In the test runner a literal `PerUser`
  creation default of "Hello garden" also appeared for a second writer. A
  `PerSession` room-name seed of "Lobby" read as "". Personal data entered
  through controls stayed separate across users and shared only the name and
  draft across the user's sessions. See
  [snapshot setup](../../runtime/core/workloads/src/pattern_test/execution.rs)
  and LANG-12–13. These observations concern native test fixtures.
- **simple-list** · The original Milk and Eggs records decode with their done
  and indent flags. Pressing the rendered field bound to `oncf-keydown` gives
  `no activation binding`. Passing the key and modifier gives
  `expected 1 arguments`. Keep the shortcut, unmodified key, unrelated key and
  missing-detail checks.
- **fair-share** · The Hotel row with Ann and Bob in `sharedBy` passes.
  `new Uint8Array([1,1])` in setup gives
  `unsupported or ill-typed pure test expression`. The profile probes give
  `no authoring export profileOwnerOf` and `invalid attribute bytes` on
  `cf-avatar`. The ledger and profile backfill must work together.
- **shared-profile-demo** · Omitted inputs, Ada's created name and both Grace
  Hopper fallbacks pass with record wishes. A record on `cf-cell-link` gives
  `invalid attribute $cell`. Reading a guarded optional profile instance gives
  `project the member from its instance input`. The
  [integration](../../patterns/integration/shared-profile.test.ts) requires
  profile creation and a live link.
- **wish-note-example** · An unbound space wish for a note instance still gives
  `instantiate: Refused(Invalid)`. Making it optional gives
  `project the member from its instance input` on the content read. A literal
  note fails as an instance with
  `unsupported or ill-typed pure test expression`. Both the content and the
  mounted note are required.

## Other blockers reproduced

A separate setup probe for **cfc-authorship-chat**, **cfc-group-chat-demo**,
**cfc-row-label-records** and **group-chat-room** passed a principal as an input
and in a collection row with an enum, omitted an optional scalar, and verified
the viewer again in a second session. These probes establish setup only.
Principal equality cannot establish gesture evidence, authorship or label
composition.

### Authorization and labels

The trusted action probe used a `TrustedActionUiContract` on each named field.
The common diagnostic was
`uiContract on entry#default.FIELD requires verified gesture evidence bound to the action, surface and disclosure`
(PLAN-50, LABEL-25). The affected examples are **cfc-authorized-save** and
**cfc-trusted-surfaces** (`savedTitle`), **cfc-staged-publish**
(`reviewedTitle`), **cfc-group-chat-demo** (`profile`),
**cfc-render-policy-demo** (`revealSensitive`), **cfc-spec-gallery**
(`forwardedNote`) and **cfc-trusted-component-examples** (`sentMessage`). Direct
sends and unreviewed shortcuts must remain distinct from reviewed actions.

| Example                                      | Diagnostic and required behavior                                                                                                                                                                              |
| -------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| cfc-authorship-chat                          | The integrity declaration gives `invalid or unsupported Cfc declaration` for `integrity`. The component `cf-cfc-authorship` gives `unregistered component`. Preserve the verified, forged and unsigned cases. |
| cfc-row-label-mailbox, cfc-row-label-records | `no authoring export cfSqlite`. The records probe also gives `unresolved Confidential policy on entry#default.records.ssn`. Preserve the diagnosis ceiling, extra PII restriction and mailbox policy.         |
| cfc-input-cell-demo                          | `unresolved Confidential policy on entry#default.secret`. Only the briefing should inherit the secret.                                                                                                        |
| cfc-exchange-rules                           | `expected a value export` for `exchangeRule` with `THIS_POLICY`. Preserve witnesses and custody.                                                                                                              |

### Views and events

| Example                                                             | Diagnostic and required behavior                                                                                                                                                                               |
| ------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| nested-counter, cf-render                                           | `control not found; received []` on the nested increment. The [selector](../../runtime/core/workloads/src/pattern_test/controls.rs) skips child applications and member views. Keep the shared child bindings. |
| todo-list                                                           | `read a named scalar field` on mapping open items to child pieces. Returning view records gives `unsupported value type View`. The mention must remain editable.                                               |
| nested-mentionables                                                 | `unsupported value type View` on a returned record with its own view.                                                                                                                                          |
| do-list, drag-drop-demo                                             | `invalid executable: Invalid(InvalidEventBinding)` for a drop with a source row. Do-list also needs `llmDialog`. Keep source identity.                                                                         |
| cf-tags                                                             | `invalid executable: Invalid(InvalidEventBinding)` for the change event carrying a tag list.                                                                                                                   |
| math-note                                                           | `invalid attribute mode` and `invalid attribute math` on the Markdown editor. Text history alone cannot enable prose with TeX.                                                                                 |
| router                                                              | `unresolved name decodeURIComponent`, `unsupported constructor URLSearchParams` and `unsupported type Record; write a concrete type`. Preserve arbitrary keys and decoding.                                    |
| profile-group-chat, profile-roster-live-demo, shared-profile-roster | `invalid attribute $profile` on `cf-profile-badge`. Keep live profile identity and navigation.                                                                                                                 |
| reactive-now                                                        | `unknown field timeBucket` in the view context. The one-second updates require a live clock.                                                                                                                   |

The component probes below all gave `unregistered component`.

| Example         | Required component |
| --------------- | ------------------ |
| aside           | `cf-autolayout`    |
| cf-chart-demo   | `cf-chart`         |
| cf-picker       | `cf-picker`        |
| group-chat-room | `cf-image-input`   |
| link-preview    | `cf-link-preview`  |
| map-demo        | `cf-map`           |
| mobile-app-demo | `cf-toast`         |

### Missing authoring exports

Each import below gave `no authoring export NAME`. The two earlier reports
describe the remaining source assertions. In particular, phonetic-speller checks
that the alphabet file travels with the build, and ui-variants requires separate
views.

| Export               | Examples                                                                    |
| -------------------- | --------------------------------------------------------------------------- |
| `wish`               | arbitrary-wish-example, clock                                               |
| `TILE_UI`            | cf-render-subpath, ui-variants (also `CHIP_UI`)                             |
| `llmDialog`          | cfc-agent-prompt-injection-demo, do-list                                    |
| `compileAndRun`      | compiler, write-and-run                                                     |
| `fetchJson`          | fetch-json                                                                  |
| `fetchProgram`       | fetch-program-test                                                          |
| `navigateTo`         | group-chat-lobby, instantiate-pattern                                       |
| `dataFile`           | iframe-cursor-canvas, iframe-donut-menu, iframe-verb-list, phonetic-speller |
| `indexedCollections` | indexed-topics                                                              |
| `generateText`       | llm, profile-aware-writer, queue-test, suggestion-test                      |

## Verification

The prebuilt tools are in
`/Users/berni/labs-worktrees/compiled-row-v2/runtime/core/target/debug`. The
[row checker](../../tasks/check-row-patterns.ts) invokes `cargo run`. A
temporary launcher in the new example directory accepted only its exact compiler
prefix, forwarded the arguments to the supplied `commonfabric-compiler`, and was
removed. No Rust build ran.

- `check-row-patterns` verified **62 entries and 81 plans**.
- `cf-row test` passed **37/37** at each seed. The 13 protected directories
  account for 34 cases, the supplied index browser for two and the standalone
  tester for one.
- `check-host-boundary` passed for 552 files in 14 trees. `check-pattern-tiers`
  passed with 61 marked sources out of 471.

These are local checks. Browser delivery and deployment remain unverified.
