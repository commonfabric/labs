# Wave 68d — Notes and FabriFile

Base `158b9eb264`. **None of the seven application entries is ready.** One of 19
original test modules has a passing row counterpart. The other 18 remain
blocked. All 13 source modules have outstanding requirements, including the live
lookup half of the address helper. No test or behavior has been approved for
removal.

The deliverable is [address formatting](notes/reference-address.ts) and its
[native tests](notes/reference-address.test.tsx). The four original assertions
map to `complete`, `local`, `crossSpace` and `incomplete`. Two additional cases
check the destination scheme, repeated escapes, inherited space and default
scope. **6 passed, 0 failed** with seed 0. The formatter returns Markdown text.
It has no lookup, navigation or access authority.

## File and test map

Paths are relative to `patterns/system/`. Counts are passed/failed for retained
`cf-row test` cases, listed once per test file. A dash marks a source file. 0/0
means no runnable counterpart. The diagnostic sections below give the exact
probe messages for the requirements named here. Compiler errors and discarded
experiments are separate from those counts.

### Notes

| File                               | Status          | Pass/fail | Requirement and finding                                                                                                                                         |
| ---------------------------------- | --------------- | --------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `notes/note.tsx`                   | blocked         | —         | DATA-81, DATA-84 through DATA-87, LANG-94–95, LIFE-80. Version and range reads fail. LANG-109 rejects `$references`. LANG-65 lacks translation.                 |
| `notes/note.test.tsx`              | blocked         | 0/0       | LANG-109, ADDR-20. Editor reference binding, creation, parent identity, hidden children, registry, wiki-links and projection write-back must work together.     |
| `notes/note-tools.test.tsx`        | blocked         | 0/0       | LANG-65, T-LANG-3, LIFE-78. Missing line split and model responses, including the French error. A malformed numeric edit cannot be sent as a typed string.      |
| `notes/note-view.test.tsx`         | blocked         | 0/0       | LANG-109, LANG-113, LIFE-81. Requires discovered shelves, containment marks, title key events, summary cutoffs, unresolved definitions and backlinks.           |
| `notes/note-md.tsx`                | blocked         | —         | LANG-10, ADDR-20, T-LANG-3. Live mention addresses, wiki-link replacement and source navigation are unavailable.                                                |
| `notes/note-md.test.tsx`           | blocked         | 0/0       | ADDR-20, LIFE-81. Requires late reference resolution, both mention forms, checkbox edits, backlink chips, hidden and non-mentionable flags and Edit navigation. |
| `notes/notebook.tsx`               | blocked         | —         | LANG-59, LANG-88, LANG-113. Needs live Note instances, self and parent references, registry writes and navigation.                                              |
| `notes/notebook.test.tsx`          | blocked         | 0/0       | LANG-88, LIFE-42. Creation, registration, bulk operations, modal state and duplication require real child instances.                                            |
| `notes/notebook-actions.test.tsx`  | blocked         | 0/0       | LIFE-78, LIFE-81, LANG-55. Cannot seed the fixture shelf or exercise shift ranges, add, move, drops, prompts and backlink controls.                             |
| `notes/notebook-drop.test.tsx`     | blocked         | 0/0       | LIFE-81, LIFE-83. Needs a row-bound drop with a source reference, checking order, membership, selection and hiding.                                             |
| `notes/notebook-open.test.tsx`     | blocked         | 0/0       | LANG-55, LANG-59. Opening the actual chip must reparent just the selected note or notebook and update its return chip.                                          |
| `notes/daily-journal.tsx`          | blocked         | —         | LANG-47, LANG-55, EFFECT-37, EFFECT-41. Calendar, local day, Note registration and typed weekly model turn are missing.                                         |
| `notes/daily-journal.test.tsx`     | blocked         | 0/0       | LIFE-81, EFFECT-37, T-EFFECT-11. Requires calendar marks, deduplicated entries, templates, settings, refresh, rollup and suggestion context.                    |
| `notes/voice-note.tsx`             | blocked         | —         | LANG-55, LANG-109. No hold-to-record control with waveform, 120-second limit and automatic transcription.                                                       |
| `notes/voice-note.test.tsx`        | blocked         | 0/0       | LIFE-81, LIFE-83. The completion event, rendered duration and row delete require the actual recorder and list.                                                  |
| `notes/schemas.tsx`                | blocked         | —         | LANG-10, LANG-22, LANG-113, PLAN-14. Wished recursive mention references need a linked relation. Parent absence must use `undefined` under LANG-96–98.          |
| `notes/note-test-fixtures.tsx`     | blocked         | —         | LANG-113, LIFE-78. Shelf and named piece compile separately. Binding a live instance into the shelf fails. The backlink fixture needs that graph.               |
| `notes/reference-address.ts`       | blocked         | —         | LANG-10, ADDR-10, ADDR-20. `linkAddress` passes. `referenceAddresses` needs actual resolved links and the enclosing space.                                      |
| `notes/reference-address.test.tsx` | rebuilt-passing | 6/0       | All four original results, plus `computed` and `unscoped`. No lookup required.                                                                                  |
| `notes/reference-block.ts`         | blocked         | —         | T-LANG-3, PLAN-61. Splitting the body into lines fails. The parser must preserve malformed prose, trailing blanks and definition order.                         |

### FabriFile

| File                                   | Status  | Pass/fail | Requirement and finding                                                                                                                                 |
| -------------------------------------- | ------- | --------- | ------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `fabrifile/names.ts`                   | blocked | —         | LANG-75, T-LANG-3, PLAN-61. NFC and code point access fail. Names must fit 255 UTF-8 bytes after collision numbering.                                   |
| `fabrifile/names.test.ts`              | blocked | 0/0       | T-LANG-3, LIFE-78. All 15 cases remain open, including lone surrogates, nonstrings, decomposed characters and suffix truncation.                        |
| `fabrifile/schemas.tsx`                | blocked | —         | LANG-58, LANG-111, PLAN-14. Cannot expose the same bound verbs in the nested files view group.                                                          |
| `fabrifile/store.tsx`                  | blocked | —         | EFFECT-1, EFFECT-6, EFFECT-18, LANG-30, LANG-34. No atomic local blob lookup and renaming or trusted owner check.                                       |
| `fabrifile/ensure-file-store.test.tsx` | blocked | 0/0       | LANG-88, LIFE-42. Requires the real store in the record's space, stable identity across repeated ensures and an unbound no-op.                          |
| `fabrifile/store.test.tsx`             | blocked | 0/0       | EFFECT-50–51, LANG-114. Needs real missing bytes, foreign space and entry checks, conflict outcomes, replay, profile reasons, removal and view notices. |
| `fabrifile/store-access.test.tsx`      | blocked | 0/0       | LANG-30 through LANG-34, LIFE-41. Owner and author rights, member refusals and a reader's inability to write outcomes depend on the store.              |
| `fabrifile/store-profile.test.tsx`     | blocked | 0/0       | LANG-113–114. Must obtain the real no-profile result via the root's store and report `not-permitted` with the exact reason.                             |
| `fabrifile/store-imports.test.ts`      | blocked | 0/0       | LANG-108, LIFE-83. The three filesystem checks require a source graph walk, including a rendering positive control.                                     |
| `fabrifile/view.tsx`                   | blocked | —         | LANG-55, EFFECT-50–51, LIFE-41. Upload, preview and download components unavailable. Rights must come from the store when present.                      |
| `fabrifile/view-access.test.tsx`       | blocked | 0/0       | LIFE-41, LIFE-81. Requires owner, member and reader controls, including a rename-only override for the owner.                                           |
| `fabrifile/view.test.tsx`              | blocked | 0/0       | LANG-55, LIFE-81. Requires the actual preview blob, download name and target, then bound remove and rename events in order.                             |

## Verification

- `deno task check-row-patterns` verified eight entries, including one new plan
  for `notes/reference-address.ts`.
- `cf-row test patterns-row/system/notes/reference-address.test.tsx` passed all
  six cases. The plain evaluation comparison below uses the same source.
- Repository formatting, lint, `check`, `cfcheck`, `check-host-boundary`,
  `check-pattern-tiers` and `check-baselines-append-only` passed. The `test-gap`
  dry run against `158b9eb264` selected zero additional tests.
- Application parity stays open under LIFE-39 through LIFE-44. No browser or
  deployment checks ran.

## Native evidence

The checks used the prebuilt `cf-row` and `commonfabric-compiler` in the
compiled-row-v2 checkout. Temporary probes ran under the owned directory and
were removed. Messages below omit only the executable and file position.
Requirement IDs name the applicable contract. A missing component or service
does not necessarily have its own numbered requirement.

### Shared text and comments

A temporary Note editor compiled and passed `check-row-patterns`. It used
`PerSpace<Default<Text, "">>`, a `cf-code-editor` bound by `$value`, native
presence, per-session selections and drafts, `anchorsOf`, versioned
`content.range(from, to, version)`, stored comment ranges and highlights.
Posting and deletion used the signed issuer. Its three native cases gave **1
pass, 2 failures**. The signed author check, reader refusal, reply cleanup and
stale reply check passed. The two failures block the editor.

1. After `applyChanges`, a second writer read the edited string. Reading
   `version` gave `value: stated 1, read 0`. This violates DATA-81 and LANG-94.
   The same failure occurs with the reference application alone.
2. After selecting offsets 8–12 in `Tea and cake` at the reported version and
   posting a comment, the second writer's first read of
   `comments.map((row) => ({ from: row.range?.from, to: row.range?.to }))`
   failed with `delivery refused: InvalidInput`. The test could not reach its
   assertion of 13–17 after prepending `Menu` and a newline. A projection
   slicing the selected text inside the map also hit
   `[PLAN-7] invalid executable: Invalid(InvalidReferenceKind)`.

The reference application's own two tests pass. To reproduce the independent
version failure, place this test beside a copy of its unchanged `main.tsx` and
run `cf-row test main.test.ts` with seed 0.

```ts
import { test } from "@commonfabric/pattern-language/test";
import SharedNote from "./main.tsx";

export const editVersion = test("advances the shared version", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const note = SharedNote({});
  return [
    ada.sees(note.version, 0),
    ada.sends(note.setContent, { content: "Tea and cake" }),
    ben.sees(note.content, "Tea and cake"),
    ben.sees(note.version, 1),
  ];
});
```

Investigate LIFE-80 and STORE-79 in
`runtime/core/workloads/src/pattern_test/execution.rs`. The commit path
constructs a row overlay with deletes and upserts. The version discrepancy is
proven for this test runner. Browser presence and server behavior remain
unverified.

### Components, tools and references

- LANG-55, LANG-109, PLAN-5. A JSX element for each of `cf-voice-input`,
  `cf-calendar`, `cf-chip`, `cf-modal`, `cf-table`, `cf-file-input`,
  `cf-blob-link` and `cf-image` gives `[Type error] unregistered component`. A
  `cf-code-editor` accepts the shared text binding but reports
  `[Type error] invalid attribute $references`,
  `[Type error] invalid attribute $mentioned`,
  `[Type error] invalid attribute $mentionable` and
  `[Type error] invalid attribute onbacklink-create` in separate probes.
- LANG-65–66, EFFECT-37, EFFECT-41. Direct authoring imports give
  `[Unresolved type] no authoring export generateText`,
  `[Unresolved type] no authoring export patternTool` and
  `[Unresolved type] no authoring export llmDialog`. The dialog helpers in
  `base/pattern-language` are for plain evaluation. No model responses were
  embedded in production logic. LANG-47 supplies a UTC day. Local calendar
  semantics still require a source of local time.
- LANG-10, LANG-59. Reading an instance's address and scheme gives
  `[Type error] unknown field getAsNormalizedFullLink` and
  `[Type error] unknown field sourceURI`. Imports give
  `[Unresolved type] no authoring export cellFromUrl`,
  `[Unresolved type] no authoring export SELF` and
  `[Unresolved type] no authoring export navigateTo`. Module 24 explicitly lists
  pattern navigation as unserved. ADDR-20 forbids resolving the cell forms
  tested here as row addresses. LANG-10 rules out reconstructing references from
  these strings.
- LANG-113–115, PLAN-14, LIFE-78. Returning a wished
  `Wish<Piece[], "space", "mentionable">` with recursive backlinks gives
  `[PLAN-14] row reference requires a linked relation and durable field IDs`.
  With a shelf typed using `Members<Note>`, applying `Shelf({ notes: [piece] })`
  with a separately applied piece in a test gives
  `unsupported or ill-typed pure test expression`. LIFE-83 offers fills and
  presses. It has no arbitrary custom event dispatch for payloads such as a row
  drop carrying a live source. The drop zone itself is registered.
- T-LANG-3, PLAN-61. Native compilation of `body.split("\n")` and
  `body.matchAll(/a/g)` reports `[PLAN-61] unsupported string method split` and
  `[PLAN-61] unsupported string method matchAll`. A regex replacement callback
  for wiki-links gives `[Type error] Function is not assignable to String`.
- LANG-108. The formatter import gives
  `[Unresolved type] no authoring export renderCellReference`. The row helper
  implements only display formatting for normalized inputs. An optional literal
  union for scope hit `invalid executable: Invalid(ResultType)`. The formatter
  checks the three allowed scope strings explicitly. A plain evaluator
  comparison using `runPlainProbe` matched
  `runtime/runner/src/cell-reference.ts` on 1,440 combinations of identifiers,
  scopes, paths, context and destination spaces, including invalid spaces. This
  comparison is separate from the six native tests.

### File storage and access

- LANG-75, T-LANG-3. `name.normalize("NFC")` and `name.codePointAt(0)` give
  `[PLAN-61] unsupported string method normalize` and
  `[PLAN-61] unsupported string method codePointAt`. Skipping NFC or measuring
  UTF-16 length would change accepted names.
- LANG-58 requires top-level verbs. The files view group hits
  `[Unresolved type] no authoring export VIEWS`. Returning a nested
  `files: { add: s.add }` for a verb taking a name gives
  `[PLAN-14] unsupported value type Verb(Record({"name": Field { ty: String, attributes: [], readonly: false, default: false }}))`.
- EFFECT-1, EFFECT-6, EFFECT-18. The probes give
  `[Unresolved type] no authoring export nameBlob`,
  `[Unresolved type] no authoring export spaceOf` and
  `[Unresolved type] no authoring export eventKey`. Module 24 explicitly
  identifies client upload as lacking a requirement. EFFECT-50–51 cover storing
  and fetching responses. They do not specify renaming existing bytes in the
  store's space with the request's outcome.
- LANG-30 through LANG-34, LIFE-41. `ctx.role` in a view gives
  `[Type error] unknown field role`. Imports give
  `[Unresolved type] no authoring export spaceAccess`,
  `[Unresolved type] no authoring export principalOf` and
  `[Unresolved type] no authoring export profileOwnerOf`. The required decision
  is write access plus owner or attested adder for a change. Only add can write
  the authored adder. Rename retains that attribution. Per-session offers must
  respect stricter store rights. A reader may write no outcome, while a denied
  writer receives a recorded refusal. No caller-provided role, identity or blob
  claim was substituted.
- LANG-108, LIFE-83. The original import test under `cf-row test` exits 2 at
  `store-imports.test.ts:13:30` with
  `` external module `@commonfabric/test-support/test` ``. The native test
  vocabulary cannot walk files. The exact module set, absence of JSX and
  positive rendering control remain required.
