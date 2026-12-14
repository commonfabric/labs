# Wave 68a · System profiles and spaces

Base `158b9eb264`. All nine directories are **blocked** under LANG-78 and
LIFE-39 through LIFE-44. One independent helper passes all 16 of its original
cases. Of 25 source test files (22 TSX and 3 TS), one has a complete counterpart
and 24 remain blocked. No test was dropped. A zero means the directory has no
retained test.

| Directory      | Status  | Files retained                       | `cf-row test` | Blocking requirement and native diagnostic                                                                                                                             |
| -------------- | ------- | ------------------------------------ | ------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| social-space   | blocked | `short-did.ts`, `short-did.test.tsx` | 16 passed     | SPACE-16, SPACE-21, LANG-81 · `Unresolved type` — `no authoring export spaceMembers`                                                                                   |
| profile-face   | blocked | None                                 | 0             | LANG-9, LANG-25, LANG-91 · `Unresolved type` — `unsupported member length for Bytes` and `no authoring export writtenPrincipalOf`                                      |
| profile-embed  | blocked | None                                 | 0             | LANG-85, LANG-111, LANG-113 · PLAN-14 rejects the wished profile's verb (full message below). LANG-9 · `Unresolved type` — `unsupported member length for Bytes`       |
| profile-picker | blocked | None                                 | 0             | SPACE-22, SPACE-23, LANG-92 · `Unresolved type` — `no authoring export spaceDeleted` and `no authoring export spaceOf`                                                 |
| profile-create | blocked | None                                 | 0             | SPACE-2, SPACE-4, SPACE-5, LANG-88 · `Unresolved type` — `unsupported member inSpace for PatternRef`                                                                   |
| profile-home   | blocked | None                                 | 0             | LANG-9, LANG-100 · PLAN-14 — `unsupported value type Bytes`. LIFE-78 also excludes the source inspection test.                                                         |
| self           | blocked | None                                 | 0             | LANG-9, LANG-100, LIFE-43 · `Unresolved type` — `unsupported type Record; write a concrete type`. LIFE-79, LIFE-81 exclude the required screen text check.             |
| private-inbox  | blocked | None                                 | 0             | LANG-32, LANG-81 · `Type error` — `invalid operands for !==: String and Principal`. SPACE-4, LANG-88 · `Unresolved type` — `unsupported member inSpace for PatternRef` |
| shared-space   | blocked | None                                 | 0             | LANG-33, LANG-34, LIFE-83 · `Unresolved type` — `no authoring export resultOwnerOf` and `no authoring export eventKey`. LIFE-78 — `duplicate principal name`           |

Diagnostics come from isolated `cf-row test --json` reproductions with the
prebuilt binary, seed 0. The reproductions were removed. Calls to absent
functions below illustrate missing operations. They are outside the current API.
The IDs identify the relevant rules, including deliberate exclusions. An absent
API has no separate requirement number in this revision.

## Source test map

Each name below is relative to the corresponding directory in
`patterns/system/`. Test names omit `.test.tsx` unless the suffix is shown.

### Membership and profile presentation

- **social-space** · `short-did` maps each assertion to a same-named exported
  test in [short-did.test.tsx](social-space/short-did.test.tsx). The helper
  accepts display text only. It has no handler or rendered control. The Unicode
  regular expression keeps the first two separators and the final four code
  points when the part exceeds 20. Plain evaluation of the helper and its entry
  matched the original on 1,974 inputs. The initial `rest.indexOf(":")` gave
  PLAN-61 `unsupported string method indexOf`. An early return for an absent DID
  followed by `did.replace(...)` gave PLAN-7
  `invalid executable: Invalid(OperandType)`. The tested expression uses
  `(did ?? "").replace(...)` (LANG-75, T-LANG-3).
- **social-space** · `member-set` needs the authoritative access list, including
  Carol without a roster entry, excluding Dave, ignoring the wildcard and
  borrowed names, deduplicating profiles, and removing Bob on revocation.
  SPACE-21 bars a plan from reading that list. Sorting members by DID also
  requires an order unavailable on opaque principals. `String(s.member)` gave
  `Type error` — `invalid scalar conversion`. The test step `owner.revoke(bob)`
  gave LIFE-78 `invalid test step or outcome` (SPACE-17, LIFE-79, LIFE-83).
- **profile-face** · `profile-face` creates two real profiles through
  `submitProfileCreation` and checks inline bytes and chosen blob precedence.
  Each candidate field must represent the verified owner before it wins,
  including the avatar fallback. `picture.length` fails on `Uint8Array`. The
  owner lookup also gave `Unresolved type` —
  `no authoring export profileOwnerOf`. A fixed integrity predicate alone does
  not identify the principal each field represents (LANG-25, LABEL-92).
- **profile-embed** · `profile-embed` needs the empty wish fallback and edits
  through a real Profile Home, including suppressed empty pictures and names and
  a clearable bio. For `profile?: Wish<Profile, "home", "profile">` with
  `setName: Verb<{ name: string }>`, a guarded call to
  `s.profile.setName({ name })` gave PLAN-14
  `unsupported value type Verb(Record({"name": Field { ty: String, attributes: [], readonly: false, default: false }}))`.
  The separate check for an empty picture also fails on the length of
  `event.detail.bytes`.
- **profile-picker** has no sibling test. The picker compares links by the
  profile's space, excludes Home, and checks deletion even for cached profiles.
  Deleted rows show only the space and no controls. A missing or refused read
  cannot prove deletion under SPACE-23. Confirmation belongs to one session.
  Updating the default or the most recently used profile requires a trusted
  picker action. It also embeds Profile Create.

### Creation and ownership

- **profile-create** · `profile-create` and `profile-create.suggestion` check
  prefill, trusted action attributes, submit wiring and picture selection.
  LIFE-81 and LIFE-83 provide control activation but no property inspection.
  `profile-create.default-profile` needs a writable slot pointing at real
  profiles. `profile-create.handlers` also checks distinct error strings.
  `.refused("with an empty name")` gave LIFE-78 `unknown refusal class`
  (LIFE-79). A class alone loses which guard fired.
- **profile-create** · `profile-create.retire` and
  `profile-create.deleted-profile` require one Home's lists, a fresh self-owned
  root for each trusted create with a wildcard writer grant, and retirement
  after actual space deletion. `s.profile.inSpace(...)` fails on a pattern
  reference. `resultOwnerOf` is absent and `owner.deleteSpace(subject)` gave
  LIFE-78 `invalid test step or outcome` (SPACE-17, SPACE-22, LIFE-83).
- **profile-home** · `profile-home` and `profile-home.visitor` need byte storage
  and owner-only picture changes, including the unchanged bytes after a
  visitor's refusal. Even assigning `picture: Uint8Array` from a handler event
  to an optional byte field fails plan emission. `profile-home.elements` checks
  visible captions and link targets, including an unsafe link rendered as text
  (LIFE-81). The source checks in `profile-home.owner-gated.test.ts` distinguish
  owner-only headless pinning from gesture-gated creation and check
  backward-compatible optional verbs. A `Deno.readTextFileSync(...)` expectation
  gave LIFE-78 `unsupported or ill-typed pure test expression`.

### Private data and the space catalog

- **self** · `self` checks arbitrary assessment detail, including
  `detail.openness`, in the private writable model. A fixed list of known scores
  narrows `detail?: Record<string, number | string>`. The test also requires
  visible meaning prompts and answers while the stored freeform answer stays off
  screen. `owner.sees(subject[UI], ...)` gave LIFE-78
  `expected an instance export` (LANG-52, LIFE-79, LIFE-81).
- **private-inbox** · `private-inbox` compares the supplied sender DID to the
  authenticated issuer before deduplication or notice replacement. Ignoring the
  claim would accept a mismatched sender. Its recipient cases also distinguish a
  person, a named profile and malformed input. Preserving all three needs an
  explicit representation under LANG-96 through LANG-98. The test at lines
  510–514 distinguishes an omitted recipient field from a stored `null`.
  Collapsing both to `undefined` loses that distinction. `private-inbox-request`
  needs separate inbox spaces, exact pointer equality and answers that follow
  each profile. Both need Home's separate inbox creation and owner-only offer
  visibility.
- **private-inbox** · `private-inbox-refusal-text.test.ts` enumerates the host's
  live refusal codes. `private-inbox.pointer-type.test.ts` checks the host
  schema and every pointer's limited type. Both value and type imports gave
  PLAN-3 — `` external module `@commonfabric/piece/ops` `` (LANG-108, LIFE-78).
  A copied list would miss new codes.
- **shared-space** · `shared-space-catalog` requires revision and replay
  semantics. Accessing `ctx.eventKey` gave `Type error` —
  `unknown field eventKey`. `shared-space-catalog-refusals` checks specific
  errors and unchanged data after malformed requests (LANG-40, LIFE-79). It also
  exercises a 272-digit revision generation, beyond the 64-bit `bigint` range in
  LANG-67. `shared-space-catalog.home-standing` and `shared-space-profiles`
  require the catalog, profile records and lists to belong to one Home, even
  with independently bound fields, and check live, retired and restored
  standing. A profile supplied by the caller cannot prove those facts.
- **shared-space** · `shared-space-interface` inspects visible text and revision
  attributes. `shared-space-collection.sessions` needs two sessions of one
  principal with separate filters and shared archive changes (LANG-12,
  T-LANG-11). Repeating `t.owner("Ada")` fails as above, and
  `const second = owner.session("second")` gave LIFE-78
  `declare principals and applied patterns with const`. Different actors would
  also pass with an incorrect per-user filter.

## Coordination priorities

1. **Space lifecycle and provenance.** Resolve the SPACE-21 and SPACE-23
   visibility constraints before designing access-list or deletion signals.
   Specify trusted creation, reference origin and same-Home checks for profiles,
   inboxes and the catalog. XSPACE-9 and XSPACE-10 cover delivery to existing
   spaces. SPACE-4 and SPACE-5 reserve creation for a client.
2. **Compiler support.** Cover byte fields, event payloads, emptiness checks and
   test literals together. Exercise a wished interface with a verb and the
   integrity needed for each field. These cases affect the creation,
   presentation and editing paths together.
3. **Test support.** Add same-principal sessions, membership and deletion steps,
   rendered text and attribute assertions, and exact refusal reasons. Decide how
   host schema and source assertions can remain enforced alongside LIFE-78
   tests. Keep the owner and visitor cases separate.
