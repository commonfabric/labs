# Wave 73c · System modules after Waves 69–71

Base `fc32b89aa3`. **43 native cases pass at seed 0 across eight files.** This
includes 21 new cases and all 22 existing cases. Three new production entries
compile. Home has test additions only. No whole application reaches
[LIFE-39 through LIFE-44](../../docs/specs/compiled-row-runtime/13-lifecycle-and-migration.md)
and [LANG-78](../../docs/specs/compiled-row-runtime/02-pattern-language.md)
parity on this evidence. All unmatched source assertions remain open.

## Retained coverage

| Test                                                                      | Passed | What the cases establish                                                                                                           |
| ------------------------------------------------------------------------- | -----: | ---------------------------------------------------------------------------------------------------------------------------------- |
| [notes/reference-block](notes/reference-block.test.tsx)                   |      5 | Splitting and reattaching ordered definitions, duplicates, malformed prose, whitespace and empty files                             |
| [notes/note](notes/note.test.tsx)                                         |      4 | Shared versions, moving ranges, signed authorship, replies, deletion, resolution, independent sessions, titles and summary cutoffs |
| [home/home](home/home.test.tsx)                                           |      5 | Owner binding, empty state, same-label spaces, rename, legacy adoption, favorites and profile controls                             |
| [home/home-shared-space-catalog](home/home-shared-space-catalog.test.tsx) |      3 | Archive and restore across sessions, type filters, replay by receipt, stale removal, re-registration and owner checks              |
| [home/home-refusal-notice](home/home-refusal-notice.test.tsx)             |      1 | Owner-only controls with an adapter-supplied refusal                                                                               |
| [agent-run/status](agent-run/status.test.tsx)                             |      3 | Elapsed time, unavailable times and all seven run states                                                                           |
| [notes/reference-address](notes/reference-address.test.tsx)               |      6 | Existing reference formatting                                                                                                      |
| [social-space/short-did](social-space/short-did.test.tsx)                 |     16 | Existing DID formatting                                                                                                            |

### Notes

[Reference block](notes/reference-block.ts) recognizes the final nonblank
paragraph and removes exactly one separator only when the whole paragraph
parses. A `runPlainProbe` comparison with
[the source](../../patterns/system/notes/reference-block.ts) matched 735
combinations of prefixes, candidate lines, and suffixes. This covers the text
grammar independently of live reference resolution (LANG-75, T-LANG-3).

[Note](notes/note.tsx) implements the collaborative editor requested for this
wave. The anchor case observes versions 0, 1 and 2. The range for `cake` moves
from 8–12 to 13–17 after another writer inserts `Menu\n`. The displayed excerpt
still reads `cake`. A selection from version 1 posted after that edit also
rebases. Drafts and selections belong to the session. The signed issuer owns
deletion, including when the space owner is a different person. A reader can
read replies and cannot edit the text or resolve a thread (DATA-81, DATA-84–87,
LANG-12–13, LANG-33, LANG-94–95).

Rendering a nested list filtered by the outer row's ID gave
`use a constant scalar capture` (PLAN-35). A reader activating a session handler
to reveal replies got `refused policy (Reason { class: Policy, detail: None })`.
The view lists posted replies with their parent number and opening text so
reading them needs no write. The test checks visibility before and after
deletion. It sends the editor's versioned selection event through the bound
verb. Browser selection and presence remain unverified.

The original `note-tools` edit and `note-view` summary and title checks have
partial coverage. The title verb takes a record with a `title` field. The
original `note` reference and notebook graph, projection writes, visibility of
children, navigation, translation and malformed edit tests remain open. The
editor reports `invalid attribute $references` (LANG-109, ADDR-20). This entry
does not create children, resolve links or expose their contents.

### Home

The three files exercise the existing row Home. Membership and directory
fixtures are typed creation inputs. Tests use real button bindings and public
verbs. A visitor cannot rename, adopt, register or remove a space. Another
session of the owner sees durable changes with independent navigation.

The following original checks still need support.

- **Home** · The agent queue and runner, journal contents, chat manager, trusted
  replacement and several private lists lack public observations. Sending
  `read(home.pendingRuns)[0].run` to `recordSpace` gives
  `expected run to be a row read from this instance`. Reading a populated
  projection also gave the diagnostic below (LANG-10, LIFE-78–79).

  ```text
  unsupported export Record({"complete": Bool, "did": String, "instance": String, "invitationId": String, "kind": String, "membershipId": String, "needsSecret": Bool})
  ```

- **Refusal notice** · A card selected through the Home view reports
  `control not found; received [button "Spaces", button "Favorites", button "Profile", button "Self", button "Agent runs", button "Chats", button "Social spaces"]`.
  Importing `InboxNotice` directly gives `export the entry pattern as default`
  (PLAN-19). The fixture tests Home visibility only. It cannot prove the
  stranger's inbox identity, explanation label, reason or time (LIFE-81,
  LIFE-83).
- **Catalog** · The private catalog and receipts are observable only through
  controls. Normalized routes, deletion marks, unchanged revision on retitle and
  exhausted revisions remain open. Filling the search field gave
  `control not found; received [button "Spaces", button "Favorites", button "Profile", button "Self", button "Agent runs", button "Chats", button "Social spaces", button "All types ✓", button "Looms", button "Chats", button "Saved ✓", button "Archived", button "Deleted", button "Other states", button "Archive"]`
  (LIFE-81, LIFE-83). The type filter is tested separately.

## Removed prototypes and remaining requirements

Diagnostics below come from the prebuilt runner or compiler. Counts for
discarded probes are excluded from the table.

### FabriFile names

All 15 source case groups were attempted. The complete input for group 9,
`["", "\ud800", 7, undefined]`, stops compilation at the numeric literal with
`names.test.ts:45:21 expected String, received Number`. The source predicate
accepts `unknown`. Its `typeof name === "string"` check gives
`invalid unary operator` even with a string/number union. Converting an opaque
value gives `invalid scalar conversion` (LANG-69, LANG-100, LIFE-78).

Isolating the numeric input let the other 14 groups pass, including all UTF-8
widths, NFC, control characters, the byte ceiling, extension handling and
collision numbering. The remaining group still failed at the lone high surrogate
with `value: stated false, read true`. The native test literal arrived with
length 5 and first code point 65533, observed as
`value: stated 55296, read 65533`. Compare the test expression's
`s.value.to_string()` in
[expression.rs](../../runtime/core/compiler/src/pattern_test/expression.rs) with
the UTF-16 decoder in [frontend.rs](../../runtime/core/compiler/src/frontend.rs)
(LANG-75, T-LANG-3, LIFE-78). The empty and absent cases passed. No validator or
reduced test suite is retained.

### Profile Home and Profile Embed

- **Profile Home** · Byte assignment and length compile. The owner-protected
  field reports
  `[PLAN-50] ownerPrincipal on entry#default.picture requires an authenticated owner binding independent of the acting principal`.
  The legacy picture guard needs `profileOwnerOf`, which gives
  `no authoring export profileOwnerOf`. The visitor fixture's
  `new Uint8Array([137, 80, 78, 71])` gives
  `unsupported or ill-typed pure test expression`. No actor-supplied owner
  replaces verified provenance. The owner, visitor, elements and owner-gated
  tests remain open (LANG-9, LANG-25–27, LABEL-13, LABEL-92, LIFE-78–83).
- **Profile Embed** · The backward-compatible wished interface with optional
  verbs gives the diagnostic below. The hero badge reports
  `invalid attribute variant` and `cf-avatar-input` reports
  `unregistered component`. The empty-profile fallback, guarded name and picture
  updates, blob forwarding and clearable bio still require the live viewer's
  Profile Home (LANG-52, LANG-85, LANG-109, LANG-111, LANG-113–115).

  ```text
  [PLAN-14] unsupported value type Verb(Record({"bio": Field { ty: String, attributes: [], readonly: false, default: false }}))
  ```

### Wished collections

A guard permits list compilation in several cases. A real named provider and the
ability to bind live instances remain necessary (DATA-92, LANG-62, LANG-113–115,
XSPACE-39). Row Home keeps favorites private. No local copy or fallback array
substitutes for an unavailable provider.

- **Favorites Manager** · Keyed removal gives
  `unsupported member elementById for Collection`. Finding a row under
  `isReady(s.favorites)` and trying to remove it gives
  `[PLAN-61] guard a wished input`. The original checks also require clearing
  the keyed entity, matching legacy pieces by identity, preserving a missing
  selector and replacing user tags (LANG-10, LANG-46, LANG-51).
- **Mentionables Inspector** · The guarded `Members<Piece>` list and
  `cf-cell-link $cell={item}` compile. Reading the static name succeeds.
  Projecting the unbound view gives `projection refused: InvalidInput`. Binding
  an empty list gives `invalid value [] for TypeId(3)`, and a named object gives
  `unsupported or ill-typed pure test expression`. There is no original sibling
  test. A title check alone cannot establish clickable identity (LANG-10,
  LANG-55, LIFE-78, LIFE-81).
- **Summary Index** · The guarded nonblank summary projection and live chip
  compile. Seeding the Recipe member gives
  `unsupported or ill-typed pure test expression`. The search tool import gives
  `no authoring export patternTool`. Counts, order, blank and missing summaries,
  live filtering and independent name, summary and no-match queries remain open
  (LANG-59, LANG-65, LIFE-78, LIFE-81).
- **Suggestion History** · Filtering guarded favorites by
  `userTags.includes("suggestions")` and projecting `f.cell.entries` gives
  `[PLAN-61] project the member from its instance input`. The test needs
  malformed-entry filtering, live previews and links, user-only text parts,
  timestamp matches and whitespace handling (LANG-62, LANG-65, LIFE-78).

### Agent Run

[Status](agent-run/status.ts) implements the independent age and terminal
helpers. The age case includes the original 2- and 3-minute readings at two
clock values. It does not simulate an external clock write. Twenty plain checks
cover lifecycle states and finite and nonfinite clocks. The helper uses IEEE 754
subtraction for finiteness because `Number.isFinite` gave
`use a constant scalar capture` (PLAN-35). A separate UTC probe parsed the
source ISO time and preserved the first cancellation timestamp across a
five-second wait and a repeated request (LANG-33, T-LANG-3).

The full view still needs `costUsd.toFixed(6)`, which gives
`[PLAN-61] unsupported method toFixed on Number`. Assigning the cancellation
field on the record from `run.get()` gives `expected a stored row reference`.
Binding a literal as the writable record gives
`unsupported or ill-typed pure test expression` (LANG-16, LANG-59, LANG-107,
LIFE-78). The original live runner, zero cost, withheld estimate, terminal no-op
and cancellation checks remain open. No replacement record or extra writer is
retained.

## Verification

The branch starts at the requested base. The shared debug executables came from
`/Users/berni/labs-worktrees/compiled-row-v2/runtime/core/target/debug/`. The
row task's temporary launcher forwarded the exact compiler arguments from
`cargo run` to the prebuilt `commonfabric-compiler` with the requested
`CARGO_TARGET_DIR`. No Rust build ran here. The task checked all 30 entries and
43 plans, including the existing locks. The native runner covered every system
test file. No browser or deployment checks ran.
