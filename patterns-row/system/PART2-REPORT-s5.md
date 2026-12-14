# System CFC and Loom

## Wave 76b results

On base `e5e4524f4c`, all 17 trusted surfaces and the admin library have native
tests. The two files pass **23 of 23 tests** at seed 0 and again at seed 42. The
table counts independent native tests once. Original assertion steps can require
several native observations.

| Target                                                                      | Original assertion steps | Native passes before | Native passes now |
| --------------------------------------------------------------------------- | -----------------------: | -------------------: | ----------------: |
| [Trusted surfaces](cfc/trusted-surfaces/main.test.tsx)                      |                       24 |                    0 |                20 |
| [Admin](cfc/admin/admin.test.tsx)                                           |          No sibling test |                    0 |                 3 |
| [Agent queue](../../patterns/system/agent-queue/)                           |                       18 |                    0 |        0, blocked |
| [Catalog](../../patterns/system/pattern-catalog/)                           |                       27 |                    0 |        0, blocked |
| [Fake catalog](../../patterns/system/pattern-catalog/fake-catalog.test.tsx) |                        3 |                    0 |        0, blocked |
| [Lobby](../../patterns/product/lobby/)                                      |        19 + 7 multi-user |                    0 |        0, blocked |

### Trusted surfaces

[The original test](../../patterns/system/cfc/trusted-surfaces/main.test.tsx)
checks all 17 names in one assertion. Each native case checks its own `name` and
the following original results. The remaining 23 assertions map to one result
per action, including both fields of each pair and the job status. The
[barrel](cfc/trusted-surfaces/mod.ts) exposes the named surfaces and selects
Publish as the default compilation entry.

| Module              | Native case            | Results in order                                                     |
| ------------------- | ---------------------- | -------------------------------------------------------------------- |
| `save`              | `save`                 | Trimmed title                                                        |
| `save-draft`        | `saveDraft`            | Independent title and body                                           |
| `review`            | `review`, `snapshots`  | Saved title and body, publication still empty                        |
| `publish`           | `publish`, `snapshots` | Reviewed title and body                                              |
| `forward`           | `forward`              | First sentence addressed to the new recipient, exact copy of preview |
| `direct-command`    | `directCommand`        | Captured command, outbound draft, separately authorized message      |
| `safe-link`         | `safeLink`             | Summary URL, released URL without the source query                   |
| `conversation-send` | `conversationSend`     | Message in the named conversation and thread                         |
| `audience-publish`  | `audiencePublish`      | Addressed preview, exact copy of preview                             |
| `disclaimer-ack`    | `disclaimerAck`        | Acknowledged disclaimer                                              |
| `provenance-review` | `provenanceReview`     | Reviewed provenance                                                  |
| `fact-check-gate`   | `factCheckGate`        | Released claim                                                       |
| `song-id-recording` | `songIdRecording`      | Normalized mock song ID                                              |
| `share-policy`      | `sharePolicy`          | Audience and scope                                                   |
| `long-running-job`  | `longRunningJob`       | Running with authorization, cancelled with receipt                   |
| `recipient-confirm` | `recipientConfirm`     | Recipient and payload                                                |
| `redacted-release`  | `redactedRelease`      | Secret and ID redactions                                             |

All 26 original protected fields carry their action and surface. The seven
snapshot fields use `TrustedActionUiContract`. Fifteen fields use
`TrustedActionWrite` and four use `TrustedActionWriteWithIntegrity`. The runner
checks 82 refusals across the surface cases.

- Each of 23 actions accepts a signed review and refuses an unsigned send, a
  wrong action and a wrong surface. Four disclosures also reject missing and
  reversed evidence tags.
- Five additional refusals cover missing or unsigned sources. Review and Publish
  reuse the preceding handlers on one state record. They write the visible pair
  and integrity-checked copies in one transaction. This keeps initial empty
  fields readable while requiring evidence on both source values. `snapshots`
  also saves again before publishing. `uncertified` checks nonempty seeded
  inputs.
- `recapture` checks that capturing another command invalidates the prepared
  brief. Only Prepare can write that field. Capture clears its validity flag so
  the old text disappears from the output and cannot be sent.

The compiled templates use labeled native inputs, disclosure classes and bound
buttons. The compiler rejects the source metadata, for example
`save.tsx:17:43 [Type error] invalid attribute data-ui-pattern` in the initial
probe. Contracts live on the native fields. The test runner supplies signed
evidence and evaluates field bindings. Browser delivery and proof of actual
disclosure rendering remain open under LANG-109, CLIENT-65–69 and LIFE-39–44.

Each `reviews` step gets a fresh nonce. The separate prebuilt
[server test](../../runtime/core/server/tests/space_admin_wire.rs) accepts a
signed action once and refuses reuse of the same nonce as `Evidence`. It also
rejects missing evidence and the wrong signer. This covers replay at the server
boundary, outside the surface test API.

### Admin

[The library](cfc/admin/mod.ts) uses `ActiveAdminRole<Profile, "project-admin">`
on each roster row's assignment. The [project registry](cfc/admin/project.ts)
uses profile references for lookup and the creator's designated grant handler
for writes. The identity test covers absent subjects, duplicate grants and two
same-name profiles. Empty rosters open unless explicitly closed. Populated
rosters open only with explicit true. The
[certification fixture](cfc/admin/certification.fixture.ts) checks an
endorsement consumer and atomic rollback. Five refusals cover a writer on both
grant paths, a second owner, the wrong handler and an uncertified assignment. A
successful grant permits the certified copy.

### Blocked ports

These are reduced probes against the shared binaries. The five original test
files remain open, with 74 assertions. No partial patterns or substitute
policies are retained.

- **Agent queue**. A per-user runner with `RepresentsCurrentUser`,
  `ownerPrincipal: CurrentPrincipal` and `WriteAuthorizedBy` compiled. The peer
  was refused. The creator's valid registration failed at
  `agent-queue.test.tsx:10:2` with
  `refused policy (Reason { class: Policy, detail: None })` (0/1 probe,
  LANG-25/27, LABEL-11/13). Resolving a writable run at its host also gave
  `address.tsx:1:1 [Unresolved type] no authoring export cellFromUrl`
  (LANG-10/22/108).
- **Pattern catalog**. Each Get it request requires both tapper authorship and
  its own trusted writer. The list gave
  `catalog-policy.tsx:1:1 [PLAN-50] apply integrity to the fields of entry#default.getItRequests`
  (LANG-25/27, LABEL-11/25). Tap identity gave
  `event-key.tsx:1:1 [Unresolved type] no authoring export eventKey`
  (LANG-3/33/108, DATA-17). The controls gave
  `install.tsx:2:89 [Type error] invalid attribute data-ui-action`,
  `byline.tsx:4:74 [Type error] invalid attribute $profile` and, using
  `profile`,
  `profile.tsx:1:1 [PLAN-7] invalid executable: Invalid(InvalidTemplate)`
  (LANG-109).
- **Fake catalog**. A caller-owned page result in the event gave
  `fake-catalog.tsx:1:1 [PLAN-14] unsupported value type Writable(Optional(Record({"entries": Field { ty: Array(String, Mutable), attributes: [], readonly: false, default: false }})))`
  (LANG-16/59, LIFE-43). The fake must answer each caller separately.
- **Lobby**. Comparing the home wish's profile to a participant reference gave
  `lobby.tsx:1:1 [PLAN-61] use a numeric or boolean comparison`
  (LANG-10/38/113–114, DATA-62). The admin list requires the endorsed roles,
  list endorsement, integrity floor and trusted lobby writer together. That
  combination gave `lobby-policy.tsx:1:1 [PLAN-50] duplicate field wrapper`
  (LANG-26/27, LABEL-13/25). The probes stopped before membership checks.

### Verification commands

Use the prebuilt debug directory for both tools. The temporary `cargo` launcher
accepts only the prefix
`run --quiet --locked -p commonfabric-core-compiler --bin commonfabric-compiler --`
followed by `--compile`, shifts the eight prefix arguments and executes
`"$COMMONFABRIC_COMPILER" "$@"`. The row check verified 68 entries and 114
plans. The two admin entries compile their library dependency.

```sh
B=/Users/berni/labs-worktrees/compiled-row-v2/runtime/core/target/debug
export CF_ROW="$B/cf-row" COMMONFABRIC_COMPILER="$B/commonfabric-compiler"
S=patterns-row/system/cfc/trusted-surfaces
A=patterns-row/system/cfc/admin
D=$(mktemp -d)
for f in "$S"/*.tsx "$S"/mod.ts "$A"/project.ts "$A"/certification.fixture.ts; do
  case "$f" in *.test.tsx) continue;; esac
  "$COMMONFABRIC_COMPILER" --compile "$f" --out-dir "$D/plans/${f##*/}"
done
for f in "$S"/main.test.tsx "$A"/admin.test.tsx; do
  "$CF_ROW" test --json "$f"
  "$CF_ROW" test --json --seed 42 "$f"
done
"$B/deps/space_admin_wire-8d407604cb3b90d2" --exact binary_gesture_binds_the_signed_session_and_consumes_the_nonce
cat >"$D/cargo" <<'SH'
#!/bin/sh
expected="run --quiet --locked -p commonfabric-core-compiler --bin commonfabric-compiler -- --compile"
[ "$1 $2 $3 $4 $5 $6 $7 $8 $9" = "$expected" ] || exit 1
shift 8
exec "$COMMONFABRIC_COMPILER" "$@"
SH
chmod +x "$D/cargo"
PATH="$D:$PATH" deno task check-row-patterns
deno fmt --check && deno lint && deno task check && deno task check-host-boundary && git diff --cached --check
```

## Wave 69c findings for prompt injection and Loom

The following probes are from `6db7d33938`. Their diagnostics describe that
snapshot only. The sub-agent's six assertions, the prompt helpers' three tests
and Loom's 22 test files were outside the Wave 76b run.

### Prompt injection

Paths are relative to [system/cfc](../../patterns/system/cfc/).

| Module                              | Status  | Passed | Exact diagnostic                                                                                                                                        | Requirements                              |
| ----------------------------------- | ------- | -----: | ------------------------------------------------------------------------------------------------------------------------------------------------------- | ----------------------------------------- |
| `prompt-injection/sub-agent.tsx`    | blocked |      0 | `sub-agent.tsx:1:1 [Unresolved type] no authoring export generateObject`                                                                                | LANG-65–66, EFFECT-19–24, EFFECT-40–41    |
| `prompt-injection/prompt.ts`        | blocked |      0 | `prompt.ts:7:44 [Type error] invalid unary operator`                                                                                                    | LANG-21, LANG-69, LANG-106, LIFE-43       |
| `prompt-injection/result-schema.ts` | blocked |      0 | `result-schema.ts:3:3 [Unresolved type] unsupported statement` and `result-schema.ts:3:7 [Type error] invalid unary operator`                           | LANG-21, LANG-40, LANG-97, LANG-106       |
| `prompt-injection/atoms.ts`         | blocked |      0 | `atoms.ts:3:11 [Unresolved type] unsupported member injectionSafe for Binding`                                                                          | LANG-23, LANG-26–27, LABEL-9, LABEL-12    |
| `prompt-injection/schemas.ts`       | blocked |      0 | `atoms.ts:2:63 [Unresolved type] write a supported CfcAtom type with its arguments` and `tools.ts:1:1 [Unresolved type] no authoring export JSONSchema` | LANG-21, LANG-26–27, EFFECT-41, EFFECT-44 |
| `prompt-injection/tools.ts`         | blocked |      0 | `tools.ts:1:1 [Unresolved type] no authoring export BuiltInLLMTool`                                                                                     | EFFECT-43–47, LANG-111                    |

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

## Wave 69c Loom probes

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

## Wave 69c gaps at `6db7d33938`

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

## Wave 69c verification at `6db7d33938`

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
