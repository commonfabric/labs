# Wave 69c · System CFC and Loom

At `6db7d33938`, **0 of 20 pattern declarations are ready**. All 17 trusted
surfaces, the sub-agent, the Loom root and its standalone `PanelView` are
blocked. The admin module is a library. Its endorsement policy is also blocked.
No port or test is retained. All 25 original test files remain open.

I used the shared debug `cf-row test --json` at seed 0. **0 tests passed.** The
tables map the original files to reduced native probes. The full suites could
not run. Locations are in the temporary sources. Unless specified otherwise each
probe exited 2 with `CompileFailed` and `tests: []`. Two isolated style cases
reached the runner and failed. Neither counts as a passing test. Plan Rule 5
stops each port at the missing capability. No check, refusal, control or policy
was waived.

| Original suite                                                               | Files | Original coverage                               | Status  | Native passes |
| ---------------------------------------------------------------------------- | ----: | ----------------------------------------------- | ------- | ------------: |
| [Trusted surfaces](../../patterns/system/cfc/trusted-surfaces/main.test.tsx) |     1 | 24 assertion steps                              | blocked |             0 |
| [Sub-agent](../../patterns/system/cfc/prompt-injection/sub-agent.test.tsx)   |     1 | 6 assertion steps                               | blocked |             0 |
| [Prompt helpers](../../patterns/system/cfc/prompt-injection/prompt.test.ts)  |     1 | 3 unit tests, 9 comparisons                     | blocked |             0 |
| [Loom](../../patterns/system/loom/)                                          |    22 | 298 assertion steps, 40 expected runtime errors | blocked |             0 |

## Trusted surfaces

The [surface library](../../patterns/system/cfc/trusted-surfaces/) owns the
action, its disclosure, and the protected write. I instantiated the policy for
each of the 26 protected fields separately. The probes put the field on line 3
of the named module and used the original action and surface literals. A writer
policy named the corresponding handler with `typeof`. The UI contract included
the default integrity tuple explicitly. The last column gives the diagnostic key
and the exact location for each field in order.

| Module                  | Status  | Passed | Protected fields                                     | Diagnostic and location |
| ----------------------- | ------- | -----: | ---------------------------------------------------- | ----------------------- |
| `audience-publish.tsx`  | blocked |      0 | `preparedAudiencePublish`, `publishedAudiencePost`   | W 3:28, 3:26            |
| `conversation-send.tsx` | blocked |      0 | `sentMessage`                                        | W 3:16                  |
| `direct-command.tsx`    | blocked |      0 | `capturedCommand`, `preparedBrief`, `authorizedSend` | W 3:20, 3:18, 3:19      |
| `disclaimer-ack.tsx`    | blocked |      0 | `acknowledgedDisclaimer`                             | I 3:27                  |
| `fact-check-gate.tsx`   | blocked |      0 | `factCheckResult`                                    | I 3:20                  |
| `forward.tsx`           | blocked |      0 | `preparedPreview`, `forwardedNote`                   | W 3:20, 3:18            |
| `long-running-job.tsx`  | blocked |      0 | `jobAuthorization`, `jobCancellation`                | W 3:21, 3:20            |
| `provenance-review.tsx` | blocked |      0 | `reviewedProvenance`                                 | I 3:23                  |
| `publish.tsx`           | blocked |      0 | `publishedTitle`, `publishedBody`                    | U 3:19, 3:18            |
| `recipient-confirm.tsx` | blocked |      0 | `confirmedRecipientRelease`                          | W 3:30                  |
| `redacted-release.tsx`  | blocked |      0 | `releasedRedactedContent`                            | I 3:28                  |
| `review.tsx`            | blocked |      0 | `reviewedTitle`, `reviewedBody`                      | U 3:18, 3:17            |
| `safe-link.tsx`         | blocked |      0 | `preparedSafeLink`, `releasedSafeLink`               | W 3:21, 3:21            |
| `save-draft.tsx`        | blocked |      0 | `savedTitle`, `savedBody`                            | U 3:15, 3:14            |
| `save.tsx`              | blocked |      0 | `savedTitle`                                         | U 3:15                  |
| `share-policy.tsx`      | blocked |      0 | `savedSharePolicy`                                   | W 3:21                  |
| `song-id-recording.tsx` | blocked |      0 | `identifiedSongId`                                   | W 3:21                  |

| Key | Exact diagnostic                                                                              | Requirements                               |
| --- | --------------------------------------------------------------------------------------------- | ------------------------------------------ |
| U   | `[Unresolved type] write a supported TrustedActionUiContract type with its arguments`         | LANG-27–28, PLAN-50, LABEL-13, LABEL-25    |
| W   | `[Unresolved type] write a supported TrustedActionWrite type with its arguments`              | LANG-25–28, PLAN-50, LABEL-11, LABEL-25    |
| I   | `[Unresolved type] write a supported TrustedActionWriteWithIntegrity type with its arguments` | LANG-25–28, PLAN-50, LABEL-12–13, LABEL-25 |

The compiler [lists these imports](../../runtime/core/compiler/src/table.rs) but
its [type resolver](../../runtime/core/compiler/src/types/annotations.rs) cannot
instantiate them. For example, a declared output
`savedTitle: TrustedActionWrite<string, typeof save, "TrustedSaveTitle", "TrustedSaveSurface">`
also gives W at `save.tsx:5:15`. Using the host's writable field as
`savedTitle: Writable<TrustedActionUiContract<string, "TrustedSaveTitle", "TrustedSaveSurface", ["TrustedSaveSurface"]>>`
gives U at `save.tsx:3:24` (LANG-16, LANG-59). Expanding the policy into
`Cfc<WriteAuthorizedBy<string, typeof save>, …>` with the full `uiContract`
gives
`save.tsx:1:1 [PLAN-50] unsupported policy or wrapper Cfc on entry#default.savedTitle`.

The suite checks all names and the exact results of each action. Save and Save
Draft have distinct protected title fields. Review snapshots the saved title and
body before Publish copies the reviewed pair. All four use `trustedUi`. The four
I rows additionally name `TrustedDisclaimerRenderedEvidence`,
`TrustedFactCheckDisclaimerEvidence`, `TrustedProvenanceRenderedEvidence` and
`TrustedRedactionRenderedEvidence`, respectively. The runner must deliver the
evidence required by
[CLIENT-65–69](../../docs/specs/compiled-row-runtime/09-client-and-rendering.md#trusted-actions)
and refuse missing evidence. An ordinary send or a writer-only restriction
cannot establish that the person saw the disclosure.

## Admin and prompt injection

Paths below are relative to [system/cfc](../../patterns/system/cfc/). The two
`mod.ts` barrels under `trusted-surfaces` and `prompt-injection` re-export the
blocked modules.

| Module                              | Status  | Passed | Exact diagnostic                                                                                                                                        | Requirements                              |
| ----------------------------------- | ------- | -----: | ------------------------------------------------------------------------------------------------------------------------------------------------------- | ----------------------------------------- |
| `admin/mod.ts`                      | blocked |      0 | `mod.ts:1:1 [PLAN-50] unsupported policy or wrapper AddIntegrity on entry#default.admins`                                                               | LANG-23, LANG-27, PLAN-50, LABEL-13       |
| `prompt-injection/sub-agent.tsx`    | blocked |      0 | `sub-agent.tsx:1:1 [Unresolved type] no authoring export generateObject`                                                                                | LANG-65–66, EFFECT-19–24, EFFECT-40–41    |
| `prompt-injection/prompt.ts`        | blocked |      0 | `prompt.ts:7:44 [Type error] invalid unary operator`                                                                                                    | LANG-21, LANG-69, LANG-106, LIFE-43       |
| `prompt-injection/result-schema.ts` | blocked |      0 | `result-schema.ts:3:3 [Unresolved type] unsupported statement` and `result-schema.ts:3:7 [Type error] invalid unary operator`                           | LANG-21, LANG-40, LANG-97, LANG-106       |
| `prompt-injection/atoms.ts`         | blocked |      0 | `atoms.ts:3:11 [Unresolved type] unsupported member injectionSafe for Binding`                                                                          | LANG-23, LANG-26–27, LABEL-9, LABEL-12    |
| `prompt-injection/schemas.ts`       | blocked |      0 | `atoms.ts:2:63 [Unresolved type] write a supported CfcAtom type with its arguments` and `tools.ts:1:1 [Unresolved type] no authoring export JSONSchema` | LANG-21, LANG-26–27, EFFECT-41, EFFECT-44 |
| `prompt-injection/tools.ts`         | blocked |      0 | `tools.ts:1:1 [Unresolved type] no authoring export BuiltInLLMTool`                                                                                     | EFFECT-43–47, LANG-111                    |

- **Admin** — An array of `ActiveAdminRole<Profile, "project-admin">`
  instantiated the helper with a row subject. A structured atom in place of the
  string yielded the same diagnostic.
  [Policy lowering](../../runtime/core/compiler/src/lower/schema.rs) cannot mint
  the role endorsement. The registry needs identity-based lookup, no match for
  an absent subject, an open empty roster unless explicitly false, and explicit
  true to open a populated roster. The original has no sibling test. The probe
  specified explicit false and stopped before the assertion ran.
- **Sub-agent** — `mocks.test.tsx:2:25 [LIFE-78] expected a call` on
  `export const llmMocks = […]`. LIFE-79 and LIFE-83 lack a model fixture step.
  The test must distinguish the appended text task, the serialized content parts
  and the model error, with no verdict on failure. The request needs its tools,
  observation ceiling and prompt sanitization.
- **Prompt tests** — `typeof attachment.data === "string"` fails on the opaque
  payload before the two repeated clipboard tokens can be expanded. For schema
  strings, `try` around `JSON.parse` is excluded. The direct-input `typeof`
  guard also fails. The parser must accept booleans and schema objects, return
  false for malformed JSON, arrays, numbers and external JSON null, and keep
  external null out of storage. A parse fault alone loses the false result.
- **Atoms and tools** — The same `atoms.ts:3:11 [Unresolved type]` probe also
  returned `unsupported member builtin for Binding`,
  `unsupported member caveat for Binding`,
  `unsupported member userSurfaceInput for Binding` and
  `unsupported member promptSlotBound for Binding`. Preserve the source, role,
  kernel, subject, surface and digest, the recipient integrity floor,
  confidential messages and the opaque body link.

## Loom

[The root](../../patterns/system/loom/main.tsx) derives `members` from the
current access list and live profiles under each reader's authority.
[SPACE-21](../../docs/specs/compiled-row-runtime/21-spaces-and-membership.md#the-space-instance)
forbids stored plans from reading that list. The participant roster alone
includes nonmembers and can omit members. Publishing it as `members` would
change disclosure. Using absence from it to infer that someone left would also
change the owner's removal rights. This needs a specification decision on the
membership projection and removal authority. Adding a compiler import alone
cannot resolve it.

| Source                   | Status  | Passed | Blocking diagnostic keys |
| ------------------------ | ------- | -----: | ------------------------ |
| `main.tsx` · Loom root   | blocked |      0 | M, S, A                  |
| `main.tsx` · `PanelView` | blocked |      0 | U, V                     |
| `admission.tsx`          | blocked |      0 | A, P, R, U               |
| `participants.tsx`       | blocked |      0 | J                        |
| `schemas.tsx`            | blocked |      0 | D, K                     |

### Native diagnostics

| Key | Exact location and diagnostic                                                                                                                                                | Required behavior                                                                                                                                |
| --- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------ |
| M   | `main.tsx:1:1 [Unresolved type] no authoring export spaceMembers`                                                                                                            | SPACE-16, SPACE-21, LIFE-41–42 · per-reader ACL membership or unavailable                                                                        |
| A   | `admission.tsx:1:1 [Unresolved type] no authoring export principalsOf`                                                                                                       | LANG-25, LANG-34, LABEL-11, LABEL-24 · distinguish written attestations from claims and linked labels                                            |
| P   | `admission.tsx:1:1 [Unresolved type] no authoring export profileOwnerOf` and `admission.tsx:1:1 [PLAN-50] unsupported policy or wrapper Cfc on entry#default.addedByProfile` | LANG-25–28, LABEL-11–13 · verify the actor's own profile and preserve `ownerPrincipal: CurrentPrincipal` with the sole writer and representation |
| R   | `admission.tsx:1:1 [Unresolved type] no authoring export spaceAccess` and `admission.tsx:1:1 [Unresolved type] no authoring export spaceAccessOf`                            | LANG-30, SPACE-21, LIFE-41 · current owner role and the attested adder's access, including unknown access                                        |
| S   | `main.tsx:1:1 [Unresolved type] no authoring export spaceOf`                                                                                                                 | LANG-10, LANG-22, DATA-16, LIFE-41 · compare the actual spaces of references                                                                     |
| D   | `schemas.tsx:3:97 [Type error] invalid scalar conversion`                                                                                                                    | LANG-81, LIFE-42 · `String(m.principal)` is forbidden. The original exposes DIDs in sorted order.                                                |
| K   | `schemas.tsx:2:32 [Unresolved type] write a concrete type or narrow the value` and `main.tsx:2:25 [Unresolved type] unsupported type Record; write a concrete type`          | LANG-21, LANG-100, LIFE-43 · inspect open meeting records and preserve unknown fields                                                            |
| U   | `admission.tsx:3:15 [Unresolved type] unsupported constructor URL` and `main.tsx:3:15 [Unresolved type] unsupported constructor URL`                                         | LANG-70, LANG-74, CLIENT-63 · canonical HTTP(S) parsing and credential rejection in admission and rendering                                      |
| V   | `main.tsx:6:18 [Type error] unregistered component` at `<iframe>`                                                                                                            | LANG-52, LANG-55, LIFE-81 · opaque sandbox, no referrer, link attributes and no Fabric bridge                                                    |
| T   | `multi-user.test.tsx:5:24 [LIFE-78] duplicate principal name` and `overlay.test.tsx:5:24 [LIFE-78] duplicate principal name`                                                 | LANG-12–13, DATA-23, LIFE-80, LIFE-83 · two sessions for one principal, plus a distinct peer                                                     |
| J   | `participants.tsx:1:1 [PLAN-61]` with the full message below                                                                                                                 | LANG-10–11, LANG-37–38, LANG-113–114, PLAN-50 · append each live reference once under the roster's sole writer                                   |
| F   | `style.test.tsx:16:32 [LIFE-78] unsupported or ill-typed pure test expression` and `style-refusals.test.tsx:15:32 [LIFE-78] unsupported or ill-typed pure test expression`   | LANG-9, LANG-96–98, LIFE-78–80 · optional record predicates and enum input decoding                                                              |

**J.** For
`items?: PerSpace<WriteAuthorizedBy<Profile[], typeof addParticipant>>`, the
handler creates the array on first add. On subsequent adds it compares row
references using `s.items.some((item) => item === profile)`. The compiler
reported the following message for both roster probes.

```text
unsupported method some on Array(Row(("participants.tsx", SymbolId(7)), {"avatar": Field { ty: Optional(String), attributes: [], readonly: false, default: false }, "name": Field { ty: Optional(String), attributes: [], readonly: false, default: false }}), Mutable)
```

`find` failed on the same receiver. Iterating a narrowed local and pushing to it
gave `participants.tsx:22:95 [PLAN-12] name the allocated relation directly`. A
default list would introduce a write outside `addParticipant`. Names and avatars
cannot establish profile identity.

**F.** An isolated `PerSpace` style component and the two predicate tests passed
`check-row-patterns` together. The test compiler rejected `style.id` in
`style !== undefined && style.id === "quiet-paper"`. Using record expectations
exposed a second failure. Each file ran one test and exited 1 with `TestFailed`
and `invalid value "dark" for TypeId(1)`. For `style.test.tsx:12:5` this was
Alice's first send, after the empty-style check. For
`style-refusals.test.tsx:1:1` it was setup. The record expectations also
produced `TS2769 [ERROR]: No overload matches this call.` in Deno.
[The compiler](../../runtime/core/compiler/src/lower/schema.rs) represents
`"native" | "light" | "dark"` as an enum.
[The runner](../../runtime/core/workloads/src/pattern_test/value.rs) lacks enum
handling in `datum()` and `project()`. The tests retained the closed mode set
and used `undefined` for an absent or cleared style.

### Original test map

Each row identifies a `.test.tsx` file under
[Loom](../../patterns/system/loom/). Counts are literal `assertion` steps and
the sum of `expectRuntimeErrors`. Refused writes reported as CFC warnings are
separate. A key identifies a blocking probe for the file. The same missing
import was probed separately where multiple tests need it. All 21 tests
importing the root also depend on M. Only `url-view` imports `PanelView`
directly.

| Test                    | Assertions | Expected errors | Status  | Passed | Probe and behavior still required                                                                                                 |
| ----------------------- | ---------: | --------------: | ------- | -----: | --------------------------------------------------------------------------------------------------------------------------------- |
| `actor-attribution`     |         11 |               2 | blocked |      0 | A · ignore event adder claims, protect the stamp, preserve linking rights through retitles                                        |
| `adder-profile-owner`   |          8 |               5 | blocked |      0 | P · reject another person's profile and borrowed names, including Duplicate from the UI                                           |
| `adder-profile`         |         28 |               9 | blocked |      0 | P · pin the profile, copy versus link, prevent forged writes, keep admission names on the correct copies                          |
| `chat-room`             |         17 |               1 | blocked |      0 | S · set, replace and clear without mutating targets, reject foreign rooms, survive panel changes                                  |
| `ensure-chat-room`      |         11 |               0 | blocked |      0 | S · one local group room, keep existing, recreate after clear, no panel or registry entry                                         |
| `ensure-file-store`     |          5 |               0 | blocked |      0 | S · one initially empty local store, stable reference, no panel or registry entry                                                 |
| `join-as-viewer`        |          4 |               0 | blocked |      0 | J · unresolved wish and absent profile add nothing, repeated join adds once                                                       |
| `main`                  |         57 |               0 | blocked |      0 | M · title, linked targets, order, duplication, stage, focus, selection, hiding, removal, notes and attribution                    |
| `meeting`               |         58 |               0 | blocked |      0 | K · reply statuses, immutable key, replay, conflict, portable evidence, malformed data and future fields                          |
| `members`               |          5 |               0 | blocked |      0 | M, D · levels, DID order, valid profiles only, nonmember gets no list                                                             |
| `multi-user`            |         13 |               0 | blocked |      0 | T · shared panels, staging and roster handoff, session-local selection                                                            |
| `overlay`               |          8 |               0 | blocked |      0 | T, S · same user's tabs share hides, other users' private panels stay private                                                     |
| `participant-labels`    |          4 |               0 | blocked |      0 | J · link labeled and bare profiles once by identity in either order                                                               |
| `presentation-refusals` |          5 |               9 | blocked |      0 | U · reject invalid URLs and DIDs, missing or duplicate stages, stale sources and anchors, unstaged focus and direct roster writes |
| `private-panel-moves`   |          3 |               1 | blocked |      0 | S · removed private anchor refuses without movement, remaining shared anchor works                                                |
| `private-panels`        |         14 |               3 | blocked |      0 | S · cross-space privacy, stable interleaving, hidden anchors, reordering and UI removal                                           |
| `removal-rights`        |          7 |               2 | blocked |      0 | R · even an owner cannot remove a current peer's panel, owner may remove a departed peer's                                        |
| `retitle-retarget`      |          7 |               4 | blocked |      0 | U · preserve occurrence, target integrity and attribution, refuse external panels, document retargets and bad URLs                |
| `style-refusals`        |          4 |               3 | blocked |      0 | F · invalid seed hidden, path, 65-character and newline IDs refused, pair unchanged                                               |
| `style`                 |          6 |               0 | blocked |      0 | F · both peers see replacements and the owner clearing the pair                                                                   |
| `unsettled-adder`       |          5 |               1 | blocked |      0 | A · distinguish a bare occurrence from an unstamped profile, require owner cleanup for the latter                                 |
| `url-view`              |         18 |               0 | blocked |      0 | U, V · sandbox attributes, invalid links absent, linked piece, live document notes, person card and recovery                      |

## Systemic gaps

1. **Policy lowering** blocks all 17 surfaces, the admin library and Loom
   profile attribution. The plan needs to carry every writer, gesture and
   integrity parameter. An end-to-end test must accept the matching reviewed
   gesture and refuse a send without it.
2. **Membership and identity** require a decision under SPACE-21 and LANG-81
   before Loom can offer its member list and enforce removal rights. Scope alone
   cannot prove ownership, visibility or another principal's departure.
3. **Input and effect boundaries** need typed decoding that preserves the
   original malformed-input outcomes, plus model requests, replies, errors and
   tool authority. Meeting validation also has to preserve fields it does not
   recognize.
4. **The test runner** needs same-principal sessions, enum values, predicates on
   optional records, model fixtures and a way to check rendered attributes. The
   style probes show why successful plan verification alone cannot establish
   parity.

## Verification

The prebuilt tools came from
`/Users/berni/labs-worktrees/compiled-row-v2/runtime/core/target/debug/`. The
checkout supplying them was also at `6db7d33938`. To prevent a Rust rebuild, a
temporary launcher inside the owned directory checked the exact `cargo run`
prefix from `tasks/check-row-patterns.ts` and passed all compiler arguments to
the prebuilt `commonfabric-compiler`. It was removed after use.

- `CARGO_TARGET_DIR=/Users/berni/labs-worktrees/compiled-row-v2/runtime/core/target deno task check-row-patterns`
  passed on the cleaned tree, covering 8 existing entries and 20 plans.
- `deno task check-host-boundary` passed for 549 files in 14 trees.
  `deno task check-pattern-tiers` passed for 471 sources, 61 marked.
  `deno task check-baselines-append-only` passed.
- Repository-wide `deno fmt --check`, `deno lint`, `deno task check` and
  `deno task cfcheck` passed. The last checked 477 original pattern files.
- No retained test paths exist for a final `cf-row test` run. No original test
  or baseline changed. Browser delivery and the cross-runtime chat, meeting and
  overlay cases remain unverified under LANG-78 and LIFE-39–44.
