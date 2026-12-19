# Chat extensions

These are
[L.10](../../../../docs/history/plans/compiled-row-runtime/language-lane.md#l10-the-chat-extensions-written-in-the-language)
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
| chat            | Ordered space collections of occurrences, installations, statements and owned instances. Session offset, private needle and session draft visibility, per-user private hide, per-session expand, shared feature. Typed integrity on the event and listing  | Viewer and issuer checks, throws, reference equality, includes, some, push, at, remove, dynamic call with bound handler, verb send, optional set. Slice, min/max, stable sort, filter, map, substring search, UTC day arithmetic and count. Per-row sub-pattern, availability guards, member mount or fallback, disclosure, input, buttons and trusted install control. |
| text            | Participant-confidential stored summary and activity                                                                                                                                                                                                       | Direct projection without a view.                                                                                                                                                                                                                                                                                                                                       |
| poll            | Choice rows, confidential ballots extending Statement, readers, voters, creator-certified writable pin with default                                                                                                                                        | Issuer lookup, membership, refusal, push or change a choice, monotonic event time. Per-choice filter/count, stable descending sort, optional runner-up, tie and empty cases, template string, viewer-gated buttons in option order.                                                                                                                                     |
| planner         | Two instance-owned writable pins, choices and rosters, defaulted collection of plans with live body references, post-only destination                                                                                                                      | Membership and duplicate checks, conditional issuer-only rosters, event time, direct creation of Poll, retained instance mounts and repeated post sends.                                                                                                                                                                                                                |
| task            | Participant title, completion, activity and writable pin. Nested record with optional due date and confidential assignee note                                                                                                                              | Participant checks, field assignment, max with event time, completion and rescheduling verbs, viewer-gated instructions and completion button.                                                                                                                                                                                                                          |
| task-list       | Instance references over the open-work minimum, session enum with a default                                                                                                                                                                                | Filter by completion, strict conditional stable sorts, explicit missing-last comparator in either direction, string comparison, order buttons and date-only detail.                                                                                                                                                                                                     |
| offer-help      | Reaction inputs plus live team, optional session draft, published author and words, optional acceptor, space wish for names                                                                                                                                | Trim and guard, publish send, team membership at display and acceptance, first acceptance only. Principal lookup, fallback names, input, Offer and Accept controls.                                                                                                                                                                                                     |
| co-sign         | Reaction inputs, defaulted principal array, space wish for names                                                                                                                                                                                           | Empty fallback, includes, array spread, issuer append and publish on first signature. Name lookup and Sign control.                                                                                                                                                                                                                                                     |
| installer       | Team and install-only destination references                                                                                                                                                                                                               | Imported pattern value, partial input binding, installation send and button.                                                                                                                                                                                                                                                                                            |
| note            | Reader-confidential Text and comment rows, principal, TextRange, session selection and draft for readers                                                                                                                                                   | Split first line, version, versioned range, pending-edit check, comment push, issuer checks, UTC date from event time, applyChanges insertion. Editor binding, mapped highlights, selection input, comment and stamp controls.                                                                                                                                          |
| quote           | Reaction inputs, optional session words and persistent TextRange                                                                                                                                                                                           | Guard missing or unavailable text, indexOf, length, range against the read version, publish, clear draft, slice current text between moving endpoints.                                                                                                                                                                                                                  |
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
reopening the store. Run from `runtime/core` with
`cargo test -p commonfabric-core-workloads --test chat-extensions -- --nocapture`.
The
[participant scenarios](../../../../runtime/core/workloads/chat-extensions/scenarios.rs)
use the native
[composition host](../../../../runtime/core/server/src/exec_core/composition/mod.rs)
and the
[window scenarios](../../../../runtime/core/workloads/chat-extensions/scenarios/windows.rs)
exercise projections and the store index. The host keeps reaction and body rows
in memory. The catalog, captured handles, overrides and occurrence index have
separate store checks. The normal browser dispatch path still needs integration.

### S2 and S5 deletion check

[DATA-84](../../../../docs/specs/compiled-row-runtime/05-data-model.md#shared-text)
moves an anchor inside a deletion to its start. The first anchor precedes “a
blanket”. Deleting that suffix leaves `"please bring along "` highlighted,
including the trailing space. Deleting the highlighted prefix next collapses
both anchors at its start. The comment survives both operations. This two-step
check awaits
[S2 prose alignment](../../../../docs/specs/compiled-row-runtime/16-chat-extensions-workload.md#s2-a-comment-stays-on-its-words)
and also applies to S5. Exercise one, two and three readers.

### Session drafts and publication

DATA-67 scopes a field to a session or principal. A separate policy sets its
audience. Chat's `openHere`, the OfferHelp draft and Quote search words use the
space policy and session scope. Keep the personal label on the search filter and
per-user hide flag. Note's selection is derived from reader-protected text. Its
session draft and selection carry the Note's reader policy, as do the resulting
comment and range.

These drafts are intended for publication at their declared audience. A session
selects the draft that the handler reads. It gives no confidentiality guarantee.
Refuse any flow from personal data to a broader audience, including through
control flow, without an authorized release.

- [x] Check cancellation and reopening for OfferHelp and Quote. Only the opener
      sees the input and Cancel. Check the received frames of another
      participant and another session of the opener for a unique draft string.
- [x] In the native workload, submit a Note comment after a concurrent edit,
      reject another session of the same principal, and follow the range through
      edits and deletion. Count the OfferHelp send against a test destination
      independently of Chat.
- [ ] Deliver an editable snapshot to the conditional Note editor in a browser.
      Verify selection, submission, input clearing, highlights and exclusion of
      nonreaders through the signed server. A nonreader's direct subscription to
      the controlled editor is refused. Check separately that Chat renders
      “Unavailable” for the message (S5).
- [ ] Commit the reaction's writes and its captured publication callback
      together. Check the owner, issuer, session and single use in the same
      transaction. Verify OfferHelp and Quote from a second browser. Preserve
      the source audience on a Quote range. Refuse publication if the target
      would disclose restricted text.
- [ ] Specify explicit release of personal data through a trusted action after
      cutover. See the
      [cutover plan](../../../../docs/plans/compiled-row-cutover.md#security-parity-and-performance).

### Server checks

- [x] Resolve trusted role inputs against each instance and policy position
      through `resolve_readers`. Exercise a protected Whisper send and hide its
      occurrence and position from a third participant. Key projections by
      lineage, instance and principal.
- [ ] Carry the same provider policy through ordinary dispatch, persistent
      windows, aggregates and noninterference comparisons. Test issuer evidence
      without fixture grants.
- [x] Resolve configured handle inputs by exported name. Persist the instance
      and captured verb together. Restore their endpoints and labels after
      reopening, check wrong issuer, session, replay and removal, and exercise
      repeated posts and sparse redirects separately.
- [ ] Restore mixed scalar and handle bindings with omitted optional inputs in
      the general application path. Commit statement, provider state, capture
      and last-owner cleanup together through publish and cancel events.
- [x] Resolve member projections, absent optional outputs, read-only text and
      explicit setter grants. Check Task and Poll pins and admit Feature on
      certified text only. The fixture registers writable exports separately
      because the lock contains internal writers for ordinary scalar inputs too.
      It supplies a participant audience for the Poll flag, which has an
      integrity requirement and no confidentiality annotation.
- [ ] Persist provider grants and recheck public and personal pins through the
      two Planner instances. Connect availability to mounted views.
- [x] Partition scoped fields on read and write. Verify user and session flags,
      draft visibility and disconnect cleanup separately.
- [x] Resolve the trusted action and verify its signed session, event, target
      and ingress. Reject substitutions, replay and adoption of a draft.
- [ ] Commit a reviewed installation with its durable nonce. Compare Dan's
      access under both values of `release_by_gesture` on a published reaction.
- [x] Resolve both latest-20 listing queries with private omission audits.
      Exercise `skip_for_integrity` off and on, strict RestrictedPoll refusal,
      the two due sorts without loading notes and the strict note sort.
- [x] Compare the latest 50 identities and summaries in interleaved windows of
      1,000 and 10,000 messages. Check stored order, Whisper visibility, the
      indexed top 50 for Ada and strict refusal for Cy. Record index maintenance
      separately from reads.
- [ ] Evaluate each kind once per window, update only the changed kind, and
      measure weekly counts, scrolling, delivery and view rebuilds at both
      sizes. A group of per-instance queries still costs multiple evaluations.
- [x] Route `region_editors` through versioned text admission. Check pending
      selection, two-step collapse, a UTC stamp, presence clearance and
      read-only Quote access to the current version.
- [ ] Verify shared publication, cross-instance movement of published Quote
      anchors, presence lifetime, private observation equivalence and durable
      rows and bytes per edit.

### M8 browser handoff

Exercise each participant in a separate browser through the proxy. Delay Bea's
connection, drive actual selections, and compare text, highlights, presence,
notices and network traffic after reconnect. Check scrolling, mounted views,
fallback, unavailable items, live Sticker delivery and trusted adoption
controls. Record rows, plans and bytes delivered independently of store reads.
The native test has no browser delivery counters.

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
