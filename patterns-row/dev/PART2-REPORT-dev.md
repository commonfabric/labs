# Wave 72d · Dev fixtures

At base `992597ab7b8c`, 20 directories contain 82 sibling `*.test.tsx` files.
The row tree contains **20 entries and 20 matching suites with 23 native
cases**. Four directories have all sibling suites, four have some, and twelve
have none. Two of those twelve have only integration fixtures. The remaining
**62 suites** are blocked. This count excludes Deno support tests ending in
`.test.ts`.

## How to read the map

Each retained test has the same relative path under `patterns-row/dev/` as under
`patterns/dev/`. Names below omit `.test.tsx`. The entry has the same stem
ending in `.tsx` except for `MINIMAL-REPRO` and `multi-user`, which import
`main.tsx`. Each blocked group lists the diagnostic from a native attempt or a
minimal probe of the required construct. Shared blockers were probed once.
Locations are omitted. A compile blocker can prevent reaching later assertions.

The native tests run through `@commonfabric/pattern-language/test`. They
exercise plans, including control lookup, sends, writes and refusals. Plain
evaluation also ran against all 20 sources with `createPatternProgram` and
`runPlainProbe`, including checks of DOM properties, slot placement, list counts
and JS copies. Browser delivery and M11 parity remain open for every entry
(LIFE-39–44, T-LIFE-9). No authorization or gesture evidence is inferred from a
rendered label.

The binaries came from
`/Users/berni/labs-worktrees/compiled-row-v2/runtime/core/target/debug/`. The
row checker invokes Cargo internally. A temporary command-local launcher
accepted only the checker's locked compiler invocation and forwarded the
unchanged compiler arguments to the prebuilt `commonfabric-compiler`. The
checker itself was unchanged. No Rust build ran. All retained suites ran
together with the prebuilt `cf-row test`.

## Directories with all sibling suites

- **plain-array-callback-locals** · `main` checks seven span values at each
  index and the two joined strings before selection, after selection and after
  rename. The indices are nonnegative. The rewrite uses `.at(idx)`, a bounds
  guard and a typed helper. Optional calls gave
  `[PLAN-61] unsupported optional call` and dynamic subscripts gave
  `[PLAN-61] unsupported expression, use a scalar or a resolved helper`
  (LANG-45, LANG-53).
- **scope-bug-computed-vnode-blank** · `main` checks both background styles,
  active state, editable field, alternating branches and the fifth section. The
  shorthand led to `display refused: Refused`. Object styles use
  `backgroundColor` and string styles use `background-color` (LANG-52, LIFE-81).
- **scope-bug-ct1597-forward** · `MINIMAL-REPRO` checks the header slot and body
  with an empty name and a trimmed supplied name. A supplied PerUser literal
  seeds every viewer's initial slot. A reader sees the supplied value. See
  `test/inferred-result-scope` below for isolation after writes.
- **scope-bug-ct1597-reduce** · `main` covers host voting, ranking, toggles,
  removal, cleanup, empty names, guest restrictions, draft submission and a
  refused reader reset. The original PerSpace name, admin name and drafts
  describe one shared seat. Name checks only model the fixture's rules. Join,
  Add and Reset remain visible. Voting requires joining and Remove is
  admin-only. The verbs guard management writes independently of visibility. A
  missing first title displays the text `null` without storing null
  (LANG-96–98). The replay clock is converted to milliseconds. Option IDs
  combine the clock and a serial with collision checks because `ctx.random()`
  gave `call a resolved helper` (LANG-33). Form clicks carry no payload and use
  the same guarded logic as the public verbs. Binding optional payloads directly
  gave `invalid event arguments` or `missing field name` (LIFE-81).

## Directories with some sibling suites

### catalog · 1 of 7

- Retained `stories/cf-submit-input-story`. The registered submit control
  renders with its companion instructions. The host carries the ID
  (`[Type error] invalid attribute inputId`). A secondary JSX result gave
  `[PLAN-61] unsupported expression, use a scalar or a resolved helper`, so
  `controls` is the text also rendered in the aside (LANG-52, LANG-55, LIFE-81).
- Blocked `catalog`, `stories/catalog-stories-1`, `stories/catalog-stories-2`,
  `stories/cf-calendar-story`, `stories/cf-chat-story` and
  `stories/cf-toast-story`. The catalog needs its complete index and story
  controls. Probes for `cf-alert`, `cf-chart`, `cf-toast-provider`,
  `cf-calendar` and `cf-chat` gave `[Type error] unregistered component`
  (LANG-55).

### gideon-tests · 6 of 23

Retained suites

- `array-length-repro` checks direct, filtered, predicate and template results.
- `computed-array-repro` switches among live filtered lists, including repeated
  visits to Done and All. A session-local log records the activated row in place
  of console output. The selected tab is disabled because
  `[Type error] invalid attribute aria-selected` (LANG-52).
- `proxy-length-repro` checks direct and copied lengths of both outputs, the
  label and its length, and the count before and after adding. The plan iterates
  the same two outputs with `Array.from`. Literal spread gave
  `[PLAN-61] expected an array element`. In test predicates both spread and
  `Array.from` gave `unsupported or ill-typed pure test expression` (LANG-45,
  LIFE-83). Plain evaluation separately checked JS spread.
- `test-cross-piece-server` checks two calls, ISO timestamps, the empty message
  and list growth. Mapping primitive strings into JSX gave
  `[PLAN-7] invalid executable: Invalid(QueryOperatorType)` (LANG-53). The input
  log stores rows with a `text` field and the result projects strings. The
  original empty setup works. A prepopulated input would need rows. Discovery by
  a separate client remains blocked.
- `test-onclick-ifelse-simple-cell-working` and
  `test-onclick-toplevel-disabled-working` drive checkbox changes, conditional
  presence and disabled click guards.

Blocked suites

- `ct-1811-mapped-subpattern-derived-output` needs the primitive list through
  Wrapper and Child down to the leaf. The plan gave
  `[PLAN-7] invalid executable: Invalid(QueryOperatorType)` (LANG-53–54).
- `notebook-nest-bug/main` requires the actual notebook. The import gave
  `` [PLAN-3] outside bundle `../../../system/notes/notebook.tsx` `` (LANG-88,
  LANG-108).
- `test-30-fetchjson-dynamic-instantiation` gave
  `[Unresolved type] no authoring export fetchJson`.
  `test-generateobject-error-handling`, `test-llm-dumb-map-generateobject` and
  `test-reactive` gave `[Unresolved type] no authoring export generateObject`
  (LANG-65–66). These require real effect lifecycles.
- `test-33-computed-projection-writability` needs a write through a projected
  record. The write gave `[PLAN-14] expected a stored row reference` and the
  default gave `` [Type error] write a literal default or `[]` `` (LANG-14,
  LANG-36).
- `test-cell-equals-diagnostic` needs row introspection.
  `[Unresolved type] unsupported member getOwnPropertySymbols for Binding`
  (LANG-70, LANG-74).
- `test-cell-equals` needs an independent selected copy that stays unequal after
  a second click and removal. The optional copy gave
  `[PLAN-61] expected a record or array` (LANG-8, LANG-10, LANG-96).
- `test-checkbox-computed` needs transient edits to a computed checkbox.
  `[Type error] invalid attribute $checked` and
  `` [Type error] write a literal default or `[]` `` (LANG-14, LANG-46,
  LANG-56).
- `test-cross-piece-client` requires discovery and mode toggles. Instantiating
  without a supplied server for the home wish `#crossPieceTestServer` gave
  `instantiate: Refused(Invalid)` (LANG-113–115, LIFE-83).
- `test-handler-capture-key-equals` needs both mapped deletion handlers.
  Capturing the row gave `[PLAN-61] unknown handler state field` (LANG-111).
- `test-idempotent-side-effects` gave `[Type error] write in a derived value`
  (LANG-46). Moving the effect to an explicit event changes the test.
- `test-pattern-composition-shared-cells` and `test-reactivity-jsx-automatic`
  need populated defaults and nested reactive lists.
  `` [Type error] write a literal default or `[]` `` (LANG-14, LANG-53).
- `test-record-key-set-56` needs dynamic keys.
  `[Unresolved type] unsupported type Record; write a concrete type` (LANG-9).
- `wish-default` needs a writable `#pieceRegistry` with its fallback. Reading
  gave `[PLAN-61] handle refusal before reading a wished collection` and the
  readiness check gave `[PLAN-61] guard a wished input` (LANG-113–115).

### regression · 8 of 14

Retained suites

- `element-field-equals`, `element-identity-helper-read` and
  `member-identity-argument` pass actual row references through mapped buttons
  and check lookalikes. In the helper fixture two collections of the same row
  type gave `[PLAN-50] ambiguous collection for a row type`. Admission rows link
  the candidate and distinguish the two lists with `viaFallback` (LANG-10–11).
- `guard-capture-read` covers four guarded branches with a concrete record for
  the loosely typed input (LANG-69).
- `links-of-conditional` reads badges through a sliced row-reference list and
  checks both truthiness and the actual values. The legacy helper gave
  `[Unresolved type] no authoring export linksOf` (LANG-10–11).
- `primitive-array-item-read` uses `.at`, the first code unit, an optional
  string and an enum. Dynamic subscripts gave
  `[PLAN-61] unsupported expression, use a scalar or a resolved helper`
  (LANG-45).
- `spread-copy-read` iterates rows into fresh arrays with `Array.from` and sorts
  with `toSorted`. It checks names through the local and helper copies after the
  comparator reads IDs, then checks the original order beside a lookup. Literal
  spread gave `[PLAN-61] expected an array element` and mutating sort gave
  `[Type error] write in a derived value` (LANG-45–46, LANG-50). Native coverage
  here is for copying and field retention. Literal spread syntax remains open.
- `writable-as-readonly-cell` passes the live list to a child and helper, then
  checks that the handler caps it at three.

Blocked suites

- `array-callback-reads` needs record reductions in both directions without an
  initial accumulator. The reduction gave `[PLAN-61] expected a record or array`
  (LANG-45, LANG-48).
- `ct1639-equals-removal` requires a negative comparison with a plain literal.
  Passing it gave `[Type error] Record is not assignable to Row` and equality
  gave `[PLAN-61] mixed numeric operands` (LANG-8, LANG-10).
- `element-list-default-own-copy` gave `` missing field `tags` `` on native
  setup. Both inputs must omit the list to exercise independent defaults.
  Explicitly supplying empty arrays would mask the record decoding issue
  (LANG-14, LANG-19, LIFE-83).
- `payloadless-stream-forward-send` must forward the child's close verb.
  Returning `drawer.close` gave `[PLAN-18] expected a declared verb binding`
  (LANG-111–112).
- `primitive-array-copy-write` needs optional elements and mixed entries.
  `[Type error] stored array history requires a value for each element` and
  `[Unresolved type] write a string enum or tagged record union` (LANG-9,
  LANG-96–98). No null sentinel was introduced.
- `value-scoped-argument-link` requires a scoped library input. The first probe
  gave
  `` [Type error] field wrappers follow `Wish`, scope, `Writable`, policies, and `Default`. Write `PerUser<Writable<Run>>` ``.
  Correcting wrapper order gave `[PLAN-61] use an unscoped library input`
  (LANG-12, LANG-16, LANG-59).

### test · 1 of 14

- Retained `inferred-result-scope/multi-user`. Two writers see only their own
  updates across all five results. A second case verifies isolation after a
  common initial seed. The holder projects the note and exposes an explicit
  `setNote` verb for updates.
- `cfc-trusted-write/main` gave
  `[PLAN-50] uiContract on entry#default.pinned requires verified gesture evidence bound to the action, surface and disclosure`
  (LABEL-25, LIFE-41). `cfc-trusted-write/frozen` needs a malformed action that
  the typed plan rejects at compile time with
  `[Type error] String is not assignable to Record` (LANG-4, LANG-80).
- `writer-policy/main`, `writer-policy/multi-user`,
  `share-space-declassify/main`, `share-space-declassify/readers` and
  `share-space-declassify/sqlite` require the policy seal, actor check or
  authorized release of recent fixes. Binding `exchangeRule` to `THIS_POLICY`
  gave `[Unresolved type] expected a value export` (LABEL-13, PLAN-50). The
  SQLite case also gave `[Unresolved type] no authoring export cfSqlite`
  (LABEL-36–40).
- `input-self/main` gave `[Unresolved type] no authoring export SELF`.
  `static-key-reads/main` gave `[Unresolved type] no authoring export VIEWS` and
  the child read gave `[PLAN-35] use a constant scalar capture` (LANG-54,
  LANG-59, LANG-62).
- `non-idempotent/accumulator`, `non-idempotent/set-to-array`,
  `non-idempotent/shuffle` and `non-idempotent/timestamp` depend on effects
  during evaluation. The derived write probe gave
  `[Type error] write in a derived value` (LANG-46–47).
- Additional entries without sibling suites include `autosave-test` and
  `webhook-test` (`cf-file-download` and `cf-webhook` gave
  `[Type error] unregistered component`, LANG-55), `data-model-test`
  (`[Unresolved type] unresolved name eval`, LANG-70, LANG-96–98) and
  `silent-computed-crash` (a derived throw gave
  `[PLAN-61] unsupported statement, use const, if, a call or a state assignment`,
  LANG-45).

## Directories without a retained suite

- **cell-link** · `cell-link` needs a real Note instance for the registered link
  control. The row dependency is missing.
  `` [PLAN-3] outside bundle `../../system/notes/note.tsx` `` (LANG-54,
  LANG-108).
- **checks** · `computed-element-key-captures` needs dynamic record keys.
  `[Unresolved type] unsupported type Record; write a concrete type` (LANG-9).
  `kept-element-references` and `lift-kept-element-fields` require optional
  elements.
  `[Type error] stored array sources requires a value for each element` (LANG-9,
  LANG-96). The authorship control also gave
  `[Type error] unregistered component` for `cf-cfc-authorship` (LANG-55).
  `top-level-demos` and `untested-apps` need their full sets of actual entries.
  Initial imports gave
  `` [PLAN-3] outside bundle `../../apps/annotation-manager/main.tsx` `` and
  `` [PLAN-3] outside bundle `../../apps/activity-log/main.tsx` `` (LANG-108).
- **collaborative-note** · `main` requires a profile and collaborative prose
  editing. The editor gave `[Type error] invalid attribute participantName` and
  `[Type error] invalid attribute collaborative` (LANG-94–95, LANG-113–115).
- **default-app-ben** · `default-app-ben` needs navigation.
  `[Unresolved type] no authoring export navigateTo` (LANG-88, LANG-108).
- **experimental** · `chat-note` gave
  `[Unresolved type] no authoring export generateText`,
  `[Unresolved type] no authoring export navigateTo` and
  `[Unresolved type] no authoring export SELF` (LANG-65, LANG-88, LANG-108).
  `folksonomy`, `folksonomy-tags`, `folksonomy-aggregator` and
  `folksonomy-stress-test` depend on dynamic suggestion keys.
  `[Unresolved type] unsupported type Record; write a concrete type` (LANG-9,
  LANG-113).
- **factory-outputs** · `lot-watch/main`, `parking-coordinator/main` and
  `parking-coordinator/admin-authority` require the original entry and list
  endorsements, integrity checks and writer policy. The `lot-watch-admin` and
  `parking-admin` string atoms gave
  `[PLAN-50] AddIntegrity requires a structured current-principal claim`
  (LANG-25–26). This also blocks the combined lot and coordinator demo.
- **loom-chat-room-fixture** and **loom-overlay-fixture** · Integration only.
  Grant, READ downgrade, WRITE and revocation require actual owner authority and
  Loom dependencies. `[Unresolved type] no authoring export grantSpaceAccess`
  and `[Unresolved type] no authoring export revokeSpaceAccess` (SPACE-18,
  LIFE-41).
- **map-captured-object-spread** · `map-captured-object-spread` must capture the
  mapped ID and spread the record in its own handler. The capture gave
  `[PLAN-61] unknown handler state field` (LANG-42, LANG-111).
- **nested-map-ifelse-test** · `nested-map-ifelse-test` needs the populated
  default, four indexed lists, seven log entries and reset. Probes gave
  `` [Type error] write a literal default or `[]` `` and
  `[PLAN-61] a keyed JSX list has no index. Use a row field for display order or compute positions outside JSX`
  (LANG-14, LANG-53).
- **render-test** · `render-test` needs nested mapping and mutation.
  `item.subItems.map` gave `[PLAN-61] expected a list pipeline` and a nested
  push gave `[PLAN-61] write a state field` (LANG-37, LANG-53, LANG-93).
- **self-reference-test** · `self-reference-test` needs a genuine reference to
  itself. `[Unresolved type] no authoring export SELF` (LANG-62, LANG-88,
  LANG-96).
