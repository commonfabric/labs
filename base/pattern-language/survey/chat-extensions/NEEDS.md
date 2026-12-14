# Chat extensions

These are
[L.10](../../../../docs/plans/compiled-row-runtime/language-lane.md#l10-the-chat-extensions-written-in-the-language)
source fixtures for
[Module 16](../../../../docs/specs/compiled-row-runtime/16-chat-extensions-workload.md).
The 20 entry points include the separate open-task projection of W5.
`interfaces.ts` supplies types. Only Planner and Installer import a concrete
provider. Chat imports the language and the shared contracts. The server run
against hand-written plans belongs to M5.14, the comparison against compiled
sources to M7.9 and browser behavior to M8.

## Constructs used

Every entry uses a named `pattern`, a typed `PatternState` and a record result.
Views use the authoring JSX runtime and `[UI]`. Event attributes bind a handler
applied to state or call a bound verb with one argument record. An omitted field
reads as `undefined`. Rows use identity and stored order. The following
inventory gives the additional constructs per module.

| Module          | State, references and policy                                                                                                                                                                                                                               | Reads, events and presentation                                                                                                                                                                                                                                                                                                                                          |
| --------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| interfaces      | Generic message minimum, optional UI, writable pin and shared text, required reaction UI, team, instance and pattern references, issuer statement, defaulted scoped flags, private user clause, participant and moderator policies, trusted adoption event | Verb contracts for posting, installation, adoption and one-shot publication. Adoption needs only the destination's install verb.                                                                                                                                                                                                                                        |
| chat            | Ordered space collections of occurrences, installations, statements and owned instances. Session offset, private needle and draft visibility, per-user private hide, per-session expand, shared feature. Typed integrity on the event and listing          | Viewer and issuer checks, throws, reference equality, includes, some, push, at, remove, dynamic call with bound handler, verb send, optional set. Slice, min/max, stable sort, filter, map, substring search, UTC day arithmetic and count. Per-row sub-pattern, availability guards, member mount or fallback, disclosure, input, buttons and trusted install control. |
| text            | Participant-confidential stored summary and activity                                                                                                                                                                                                       | Direct projection without a view.                                                                                                                                                                                                                                                                                                                                       |
| poll            | Choice rows, confidential ballots extending Statement, readers, voters, creator-certified writable pin with default                                                                                                                                        | Issuer lookup, membership, refusal, push or change a choice, monotonic event time. Per-choice filter/count, stable descending sort, optional runner-up, tie and empty cases, template string, viewer-gated buttons in option order.                                                                                                                                     |
| planner         | Two instance-owned writable pins, choices and rosters, defaulted collection of plans with live body references, post-only destination                                                                                                                      | Membership and duplicate checks, conditional issuer-only rosters, event time, direct creation of Poll, retained instance mounts and repeated post sends.                                                                                                                                                                                                                |
| task            | Participant title, completion, activity and writable pin. Nested record with optional due date and confidential assignee note                                                                                                                              | Participant checks, field assignment, max with event time, completion and rescheduling verbs, viewer-gated instructions and completion button.                                                                                                                                                                                                                          |
| task-list       | Instance references over the open-work minimum, session enum with a default                                                                                                                                                                                | Filter by completion, strict conditional stable sorts, explicit missing-last comparator in either direction, string comparison, order buttons and date-only detail.                                                                                                                                                                                                     |
| offer-help      | Reaction inputs plus live team, optional session-private draft, published author and words, optional acceptor, space wish for names                                                                                                                        | Trim and guard, publish send, team membership at display and acceptance, first acceptance only. Principal lookup, fallback names, input, Offer and Accept controls.                                                                                                                                                                                                     |
| co-sign         | Reaction inputs, defaulted principal array, space wish for names                                                                                                                                                                                           | Empty fallback, includes, array spread, issuer append and publish on first signature. Name lookup and Sign control.                                                                                                                                                                                                                                                     |
| installer       | Team and install-only destination references                                                                                                                                                                                                               | Imported pattern value, partial input binding, installation send and button.                                                                                                                                                                                                                                                                                            |
| note            | Reader-confidential Text and comment rows, principal, TextRange, session-private selection and draft                                                                                                                                                       | Split first line, version, versioned range, pending-edit check, comment push, issuer checks, UTC date from event time, applyChanges insertion. Editor binding, mapped highlights, selection input, comment and stamp controls.                                                                                                                                          |
| quote           | Reaction inputs, optional private session words and persistent TextRange                                                                                                                                                                                   | Guard missing or unavailable text, indexOf, length, range against the read version, publish, clear draft, slice current text between moving endpoints.                                                                                                                                                                                                                  |
| document        | Stored title, activity and editor principals                                                                                                                                                                                                               | Live projection, issuer membership check, refusal, rename and monotonic timestamp.                                                                                                                                                                                                                                                                                      |
| link            | Structural instance reference to title and activity                                                                                                                                                                                                        | Direct read of both source fields through a binding.                                                                                                                                                                                                                                                                                                                    |
| secret          | Sender and recipient, AnyOf clause on content and activity                                                                                                                                                                                                 | Computed first line and confidential activity, participant-visible occurrence.                                                                                                                                                                                                                                                                                          |
| restricted-poll | Independent choice and statement relations, named readers and voters, confidential choices, ballots and activity                                                                                                                                           | Same vote checks, update, tally, stable ranking and viewer-specific controls as Poll. Strict relation, no pin.                                                                                                                                                                                                                                                          |
| announcement    | Stored participant-readable summary with moderator integrity, protected activity                                                                                                                                                                           | Direct projection of the labeled fields.                                                                                                                                                                                                                                                                                                                                |
| image           | Participant-confidential caption, source and activity                                                                                                                                                                                                      | Caption projection, image with alternative text and visible caption.                                                                                                                                                                                                                                                                                                    |
| checklist       | Shared labeled collection of item rows, defaulted done flag, participants and activity                                                                                                                                                                     | Checked row toggle, event time, filter/count, template string and per-item buttons.                                                                                                                                                                                                                                                                                     |
| whisper         | Sender and recipient, AnyOf on input record, summary and activity, post-only destination                                                                                                                                                                   | Sender-side handler takes words, reads the bound recipient, creates the instance with issuer and time and posts it within the event.                                                                                                                                                                                                                                    |
| sticker         | Participant-confidential summary, glyph and activity                                                                                                                                                                                                       | Stored projection and accessible glyph view loaded independently.                                                                                                                                                                                                                                                                                                       |

## Verification

All 20 entries pass Deno checking alone and together. Each native compilation
emits a nonempty `root.plan` and `manifest.json` in a fresh directory.
`interfaces.ts` supplies shared types. The
[compiler tests](../../../../runtime/core/compiler/tests/chat_extensions.rs)
install linked plans in dependency order and verify each decoded root and hash
with its imports. The sizes below include only the root plans.

```sh
set -eu
(cd runtime/core && cargo build -p commonfabric-core-compiler)
src=base/pattern-language/survey/chat-extensions
out=$(mktemp -d)
deno check "$src"/*.ts "$src"/*.tsx
for file in "$src"/*.tsx; do
  deno check "$file"
  dir="$out/$(basename "$file" .tsx)"
  runtime/core/target/debug/commonfabric-compiler --compile "$file" --out-dir "$dir"
  test -s "$dir/root.plan" && test -s "$dir/manifest.json"
  wc -c "$dir/root.plan"
done
```

| Entry                 | Deno exit | Native exit | Verified root bytes |
| --------------------- | --------: | ----------: | ------------------: |
| `announcement.tsx`    |         0 |           0 |                 874 |
| `chat.tsx`            |         0 |           0 |               16255 |
| `checklist.tsx`       |         0 |           0 |                2782 |
| `co-sign.tsx`         |         0 |           0 |                2011 |
| `document.tsx`        |         0 |           0 |                1372 |
| `image.tsx`           |         0 |           0 |                1290 |
| `installer.tsx`       |         0 |           0 |                1194 |
| `link.tsx`            |         0 |           0 |                 726 |
| `note.tsx`            |         0 |           0 |                8741 |
| `offer-help.tsx`      |         0 |           0 |                5300 |
| `planner.tsx`         |         0 |           0 |                4026 |
| `poll.tsx`            |         0 |           0 |                6192 |
| `quote.tsx`           |         0 |           0 |                3188 |
| `restricted-poll.tsx` |         0 |           0 |                5771 |
| `secret.tsx`          |         0 |           0 |                 945 |
| `sticker.tsx`         |         0 |           0 |                1250 |
| `task-list.tsx`       |         0 |           0 |                6551 |
| `task.tsx`            |         0 |           0 |                4673 |
| `text.tsx`            |         0 |           0 |                 822 |
| `whisper.tsx`         |         0 |           0 |                 867 |

## Server and workload checklist for M5.14 and M7.9

The
[installation test](../../../../runtime/core/workloads/chat-extensions/tests.rs)
compiles Chat first and Sticker last, installs each entry through the server
catalog in one file-backed store, and verifies each root and its imports after
reopening the store. Its counts cover plan installation. T-VERIFY-5 also needs
the event and view checks below.

### Open decision on S2

[S2](../../../../docs/specs/compiled-row-runtime/16-chat-extensions-workload.md#s2-a-comment-stays-on-its-words)
selects “bring a blanket”, deletes “a blanket”, and requires an empty range at
the start of that deletion.
[DATA-84](../../../../docs/specs/compiled-row-runtime/05-data-model.md#shared-text)
moves an anchor inside a deletion to the start of the deletion. The first anchor
precedes the deleted suffix. Even without intervening insertions, the selection
`[0, 15)` maps to `[0, 6)` after deleting `[6, 15)`. It still covers “bring ”.
Insertions at the start or inside the surviving prefix also remain covered. S5
repeats this condition for the private Note.

The owner needs to decide whether S2 should check the surviving prefix and then
delete it to check collapse, or delete the entire highlighted span in one edit.
Both the deletion and the empty-range condition remain open.

### Server checks

M5.14 supplies the authenticated bindings, admission decisions, and durable
state in the server. M7.9 runs the same scenarios against these compiled plans.
Run with `release_by_gesture` and `skip_for_integrity` both disabled and both
enabled. Keep the following checks independent of compilation.

- [ ] Resolve each `UserRole` or structured User subject against the exact
      instance and current policy epoch in `server/src/exec_core.rs`. Pass
      trusted principal and roster inputs to `exec::cfc::resolve_readers`.
      Preserve each disjunction and refuse missing roles. Supply policy and
      integrity labels, including poll creator and moderator evidence. On
      Whisper creation label the event field before admission, bind its sender
      to the acting issuer, and enforce the same audience on existence and
      payload. Check that hidden occurrences never enter windows or counts.
- [ ] In the provider and dispatch paths under `server/src/exec_core/`, resolve
      contract input IDs by exported name against the installed plan's lock.
      Persist bound values with their labels, exact instance and verb contracts,
      and ownership. Restore them after restart. Materialize
      `Staged.bound_verbs` in the same commit as the reaction instance, with the
      captured statement and the handler's remaining state. Reject stale,
      cross-session and repeated publication. Collect the instance and back
      references on cancellation of its last owned occurrence. The store's
      `instances::Source` currently represents values, field links, and queries.
      Add authenticated instance and verb sources to the store and server before
      enabling these in `exec/src/pattern_refs/durable.rs`. Its binding checks
      reject these handles and optional value kinds. Preserve rejection of
      unauthenticated handles and check omitted optional fields on restoration.
      Run redirection, sparse overrides and repeated post checks independently
      (DATA-46 to DATA-49, DATA-80).
- [ ] Populate `World.member_values`, `member_unavailable` and `member_text`
      from the same authenticated snapshot. Keep absence, refusal, availability
      labels, and actual payloads separate. Map writable exports to
      `World.member_writers` only after validating the provider's writable
      binding. Supply its `Destination::Verb` policy, preserve the acting
      principal, and recheck both the writer and the destination at commit
      (LABEL-45 and LABEL-46). Verify public and personal Poll pins are
      distinct. Check Feature admission against the referenced summary before
      any effect.
- [ ] Materialize `field_scopes` into per-user and per-session partitions before
      setting `World.scoped_fields`. Route writeback to those partitions. Check
      hide, expansion, draft visibility and cleanup across two sessions for one
      principal and another principal in the same space.
- [ ] Resolve adoption through `ReviewTarget::resolve` and
      `Session::verify_review`. Bind the exact displayed reaction, configured
      reference, destination and reviewed event to the session, ingress and
      nonce. Populate `World.reviewed_events` from this transaction only. Check
      refusal on substitution and replay, and preserve origin confidentiality
      with release disabled (CORE-102 and LABEL-94).
- [ ] For the two `listing_reads`, compute visibility on the requested latest-20
      window. Supply `World.listing_omissions` only after checking the exact
      provider export with `ListingOmission::authorized` and recording the
      private audit. Require the integrity ruling for omission due to missing
      evidence. RestrictedPoll allows neither omission. Compare each listing,
      active order, weekly count and three task orders independently, including
      stable ties, missing dates last, and no note read on date sorts. Measure
      work at both W0 sizes.
- [ ] Route `region_editors` to their collaborative text bindings. Verify
      pending selection rejection, moving highlights, presence lifetime,
      versioned anchors, and Quote after concurrent changes. Apply source labels
      to offsets, versions, and edits. M8 checks actual selection events,
      scrolling, trusted controls and rendered results.

## Choices the scenario leaves open

- A planner has one ordinary and one creator-only poll. Ballot updates replace a
  previous choice. Repeating it is a no-op. Results name the leader and second
  tally, with separate empty and tied cases.
- The space's `people` wish supplies display names. An absent name displays
  “Participant”. All decisions use opaque principals. CoSign's first signature
  publishes. A later signature by the same person is a no-op.
- The weekly count uses today and the preceding six UTC dates. W bodies use
  seconds, advanced by at least one per handler change. Direct pin writes and
  sparse overrides have no activity hook. Note uses its edit count as required,
  which has no calendar interpretation. W0 excludes it. Search uses literal,
  case-sensitive containment. The separate TaskList receives live task
  references from the workload setup.
