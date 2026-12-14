# FabriChat room and manager audit

Wave 80b control audit at `c858b5e141`. This is a partial port. The original
`patterns/system/fabrichat/` remains authoritative for the full application.

**40 passes, zero failures in 15 native files.** Thirteen of 69 original test
files have partial counterparts (35 passing tests). The other 56 have none. Four
additional tests exercise six handlers imported from the existing row
`main.tsx`. One more checks the message badge. Zero whole original suites
qualify for sign-off under
[LIFE-39 through LIFE-44](../../docs/specs/compiled-row-runtime/13-lifecycle-and-migration.md).
No behavior is approved for removal. No original file or baseline changed.

The read models accept already visible records. They neither authorize a room
read nor replace a write path. In particular, the display strings used to join a
list of `ViewItem` values are local to that projection. A string confers no
authority. Thread selection and window requests use native row references.
Timestamps in these projections are numbers. They do not preserve arbitrary
nanosecond precision. The directory assumes already validated memberships with
their catalog entries and checks its owner against the viewer. It does not
perform the cross-space join.

## Existing row application

[MessageRow](fabrichat/rows.tsx) renders the original small circular
`cf-profile-badge` in the main conversation and thread. The row has a display
name only. It uses `fallbackName`, an accessible name and `noNavigate`, and
omits the badge for an empty byline. The
[control test](fabrichat/controls.test.tsx) checks the active template for the
viewer, a peer and an absent name. It does not run moderation, inspect pixels or
prove a live profile binding. The
[original](../../patterns/system/fabrichat/message-row.tsx) binds `$profile` to
the author. A name cannot supply that identity (LANG-81, LANG-109, LIFE-81–83).

`main.tsx` and `pieces.tsx` are unchanged. Compiling the base and current
application with the same shared compiler gives byte-identical plans for seven
of eight links. Only `rows.tsx#MessageRow` and the root plan change. The new
root plan hash is
`5a3fba191672338a18d53d04fb58e65f733b3a915391bcbd7d4261a1a8f2b706`.

### Address and room controls

The [original manager](../../patterns/system/fabrichat/manager.tsx) copies the
session profile owner's address. Importing `profileOwnerOf` gives
`[Unresolved type] no authoring export profileOwnerOf`. `String(viewer)` gives
`[Type error] invalid scalar conversion`. Never copy a display name, local key
or another participant's DID as the viewer's address. The `cf-copy-button` case
in `participant-chat` remains open (A below).

The original `cf-cell-link` targets an actual room in a membership or notice.
The [row directory](fabrichat/manager.tsx) projects local keys from validated
records. A temporary same-deployment room address on those inputs compiled with
the confidentiality and viewer checks retained. The owner could read the
projected rooms but requesting the link named `With did:key:z6MkBob` gave
`display refused: Refused` at seeds 0 and 42. The experiment was discarded.
Retain the real catalog join and display authorization for creation, direct
labels, retitling and notices (G, A and U below).

`main.test.tsx` drives `earlier`, `input`, `keepReply`, `clear`, `choose` and
`detach` through `RoomEditor` in `editor.tsx`. It checks exact text and
independent drafts, two sessions and a second writer, 30/60/90/100 paging and
removal of the control, a wrong-room refusal, and per-user card selection and
clearing. It uses both sends and real control activations. Native textarea fills
use the native value event. The original detail events are sent directly. These
four tests do not mount the full application.

- `FabriChat({})` gives `` [LIFE-78] missing field `attachments` ``.
  `FabriChat({ attachments: [] })` fails setup with
  `invalid value [] for TypeId(36)`. The required field is
  `Members<Attachment>`. Retain the actual mounted collection (LANG-84).
- A separate input restricted to `Pick<Chat, "members">` or
  `Pick<Chat, "offers">` gave `policy resolution: Refused` on first read.
  Binding `switchRoom` to its full state slice in isolation gave
  `editor.tsx:1:1 [PLAN-50] nested record policies require a separate column`.
  The tests do not strip these policies (LABEL-11, LABEL-13).
- A fill against the custom textarea in the editor probe returned
  `control not found; received [button "Show earlier messages", button "Clear"]`
  (LIFE-81). No full-app gesture, send, moderation or attachment-provider
  behavior is inferred from compilation.

## Reading the tables

Each first diagnostic is from the **unmodified original** in its own directory.
For source modules the command was `commonfabric-compiler --compile` with an
output directory. For tests it was `cf-row test --json`. These are import,
syntax and size failures before the original tests run. The blocker codes
identify the separate semantic and runner issues below. A missing old export by
itself does not prove the absence of a native alternative.

In the test table a short diagnostic gives the line and column in the named test
file followed by a code. Append the following exact text to that location. `D`
instead gives the full diagnostic in the dependency, including its location.

- V — `` [PLAN-3] outside bundle `../../tools/test-support/vnode-helpers.ts` ``
- C — `` [PLAN-3] outside bundle `../shared-space/shared-space-catalog.ts` ``
- L — `` [PLAN-3] outside bundle `../loom/participants.tsx` ``
- I — `` [PLAN-3] outside bundle `../private-inbox/private-inbox.tsx` ``
- F — `` [PLAN-3] outside bundle `../fabrifile/schemas.tsx` ``
- P —
  `` [PLAN-3] external module `@commonfabric/data-model/fabric-primitives` ``
- T — `` [PLAN-3] external module `@commonfabric/test-support/test` ``
- D — `room-records.tsx:1:1 [D16] source byte limit exceeded`

## Source modules

The pass column counts tests exercising the named slice and overlaps across
imports. The eleven room tests include the places case from `logic.test.ts`. The
two tally tests exercise the separate message-row projection. A blocked row has
no native implementation of that contract.

| Source                 | Status  | Pass | Scope and outstanding work                                                                                                                                        | Blockers  | First diagnostic                                                               |
| ---------------------- | ------- | ---: | ----------------------------------------------------------------------------------------------------------------------------------------------------------------- | --------- | ------------------------------------------------------------------------------ |
| `logic.ts`             | partial |   18 | Window math, excerpts, name marks and place predicates. Place aggregation lives in Room. Emoji validation, event replay and exact legacy value types remain open. | E K N     | `logic.ts:13:47 [Unresolved type] write a scalar, record or array type`        |
| `schemas.tsx`          | partial |   11 | Visible messages and window rows. Missing linked room, profile, reaction, file, receipt and labeled write contracts.                                              | X A B W   | `` schemas.tsx:23:32 [PLAN-3] outside bundle `../fabrifile/schemas.tsx` ``     |
| `room-records.tsx`     | partial |    3 | Session window changes in both window files. Missing shared writes, participants, rights, file store and reviewed changes.                                        | W A S X B | `room-records.tsx:1:1 [D16] source byte limit exceeded`                        |
| `placement.tsx`        | blocked |    0 | Per-viewer access, deletion, live room link and profile-dependent tallies.                                                                                        | S X A     | `` placement.tsx:20:8 [PLAN-3] external module `commonfabric` ``               |
| `message-row.tsx`      | partial |   13 | Ten room cases, two valid tallies and one badge case. Missing malformed storage, live profiles, byline actions and mutation policies.                             | R A W E B | `` message-row.tsx:20:32 [PLAN-3] outside bundle `../fabrifile/schemas.tsx` `` |
| `room.tsx`             | partial |   11 | Conversation, thread and window projections plus selection. Missing authenticated writes, full linked views, rights, moderation and file integration.             | W S A X B | `room.tsx:1:1 [D16] source byte limit exceeded`                                |
| `manager.tsx`          | partial |    5 | Saved and deleted listings, labels and ordering. Missing creation, validation, grants, offers, notices and live catalog updates.                                  | G S X A W | `manager.tsx:1:1 [D16] source byte limit exceeded`                             |
| `adapter.tsx`          | blocked |    0 | Must mount the actual reviewed room surface and re-export the live placement under viewer access.                                                                 | S X U W   | `` adapter.tsx:19:8 [PLAN-3] external module `commonfabric` ``                 |
| `room-test-fixture.ts` | blocked |    0 | Original shared cells, integrity-labeled profiles and gesture fixture require real linked storage and action evidence.                                            | X A W R   | `room-records.tsx:1:1 [D16] source byte limit exceeded`                        |

## Original test inventory

Pass counts are for the same-named native file only. Sites count literal
`assertion:` declarations in TSX or `it(` cases in TS. A site can contain
several comparisons or execute repeatedly. Sites are not a runtime total. For a
blocked file, zero original assertions are covered. For a partial file only the
named observations are checked. Unless stated otherwise all its setup writes,
exact refusals, UI checks and other assertions remain open. Initial records in
these tests are inputs to a projection, never evidence of a successful trusted
send, admission or catalog transition.

| Original file                             | Status  | Pass | Sites | Preserved observations or outstanding behavior                                                                                                                                 | Blockers | First diagnostic |
| ----------------------------------------- | ------- | ---: | ----: | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ | -------- | ---------------- |
| `accept.test.tsx`                         | blocked |    0 |    25 | Accept another creator’s labeled direct room and verify the linked catalog.                                                                                                    | G X A W  | 38:8 C           |
| `activity.test.tsx`                       | blocked |    0 |     5 | Propagate count and newest time to the manager after writes.                                                                                                                   | X W N    | 25:40 L          |
| `actor-ownership.test.tsx`                | blocked |    0 |     9 | Keep edit and delete rights with the actor across profile changes.                                                                                                             | A W      | D                |
| `add-member-offers.test.tsx`              | blocked |    0 |    21 | Admit a member and deliver or retry the manager’s offer.                                                                                                                       | G S A X  | 58:8 V           |
| `add-member.test.tsx`                     | blocked |    0 |     5 | Owner-only add control and admission refusals.                                                                                                                                 | G S U    | 22:8 V           |
| `attachments.test.tsx`                    | blocked |    0 |    10 | Store-entry links, limits, same-space checks and send refusals.                                                                                                                | B X W    | 39:8 V           |
| `catalog-validation.test.tsx`             | blocked |    0 |    17 | Reject invalid catalog fields, receipts and notice marks.                                                                                                                      | X A      | 18:48 C          |
| `composer-attach.test.tsx`                | blocked |    0 |    15 | Store, replay, remove and send file selections.                                                                                                                                | B K W    | 53:8 V           |
| `composer-replies.test.tsx`               | blocked |    0 |    13 | Validate selected quotes again after deletion or obliteration.                                                                                                                 | W X A    | 21:8 V           |
| `composer.test.tsx`                       | blocked |    0 |    17 | Send from both composers and verify quote and draft changes.                                                                                                                   | W U X    | 25:8 V           |
| `container-archive.test.tsx`              | partial |    2 |    13 | Saved, hidden, restored, absent container and forgotten visibility with revisions on separate inputs. No live catalog writes, rejoin, links or membership persistence.         | X S W    | 35:8 C           |
| `counterpart-profile.test.tsx`            | blocked |    0 |     8 | Resolve the linked counterpart profile during a direct start.                                                                                                                  | A X G    | 31:48 C          |
| `creation.test.tsx`                       | blocked |    0 |    29 | Create, find, forget and accept live rooms and retain refusals.                                                                                                                | G W X    | 37:8 V           |
| `deleted-rooms.test.tsx`                  | partial |    2 |     8 | Listing values of steps 1, 2, 4 and 6 on snapshots, including tie order and counterpart. No notices, deletion transition or lookup by original link.                           | S X G    | 26:48 C          |
| `direct-label.test.tsx`                   | partial |    1 |     2 | Both listing lengths, full long address and exact long and short labels as values. No reviewed starts or rendered cell-link props.                                             | G W U    | 19:8 V           |
| `direct-reoffer.test.tsx`                 | blocked |    0 |    14 | Deliver a queued notice after obtaining a profile.                                                                                                                             | G A X    | 44:8 I           |
| `direct.test.tsx`                         | blocked |    0 |     6 | Direct-room deletion and owner moderation defaults.                                                                                                                            | S W A    | D                |
| `display.test.tsx`                        | blocked |    0 |     7 | Static hidden attributes and prop-driven initial visibility.                                                                                                                   | U        | 16:8 V           |
| `file-store.test.tsx`                     | blocked |    0 |     8 | Create and retain the root’s linked file store.                                                                                                                                | B X G    | 16:38 F          |
| `join-on-write.test.tsx`                  | blocked |    0 |     9 | Join on write without disclosing private catalog data.                                                                                                                         | X W A    | 27:40 L          |
| `join.test.tsx`                           | blocked |    0 |     4 | Persist participants while joining the room and catalog.                                                                                                                       | S A X    | 17:40 L          |
| `labeled-manager-join.test.tsx`           | blocked |    0 |     3 | Cross a confidential manager boundary on join.                                                                                                                                 | X A W    | 20:40 L          |
| `labeled-manager.test.tsx`                | blocked |    0 |     3 | Read the room without admitting the private manager’s label.                                                                                                                   | X A      | 19:40 L          |
| `labels.test.tsx`                         | blocked |    0 |    10 | Check exact writer, integrity and attribution claims on stored rows.                                                                                                           | A W R    | D                |
| `legacy-replies.test.tsx`                 | partial |    1 |     2 | All first-step values and second-step warning text, display values and fresh count. No legacy cell import or rendered style inspection.                                        | X U R    | 26:8 V           |
| `logic.test.ts`                           | partial |   18 |    33 | Case-by-case accounting below.                                                                                                                                                 | E N K X  | 14:30 T          |
| `manager-refusals.test.tsx`               | blocked |    0 |     4 | Reject unattested recipients and invalid offers with original outcomes.                                                                                                        | A G W    | 31:8 C           |
| `manager.test.tsx`                        | blocked |    0 |     3 | Profileless controls and start refusal reasons.                                                                                                                                | A G U W  | 14:8 V           |
| `members.test.tsx`                        | blocked |    0 |    11 | Use current access for owner, writer and reader acts.                                                                                                                          | S G W    | 34:8 V           |
| `message-links.test.tsx`                  | blocked |    0 |     1 | Compare every view link with the message’s own cell.                                                                                                                           | X        | D                |
| `message-row-malformed-reactions.test.ts` | partial |    2 |     6 | Case 1 ordered emoji and counts on admitted rows plus a new duplicate-profile check. Cases 2–6 and raw transaction assertions remain open.                                     | R N A X  | 11:33 P          |
| `multi-user.test.tsx`                     | blocked |    0 |     4 | Cross-runtime delivery and authorship of both sends.                                                                                                                           | A W X    | D                |
| `offers.test.tsx`                         | blocked |    0 |     6 | Offer a room through the recipient’s share inbox.                                                                                                                              | G X A    | 30:8 I           |
| `own-messages.test.tsx`                   | blocked |    0 |     6 | Refuse links to messages in another space.                                                                                                                                     | X W S    | 24:29 V          |
| `owner-obliteration.test.tsx`             | blocked |    0 |     7 | Respect configured overrides of kind-specific moderation defaults.                                                                                                             | S W A    | D                |
| `participant-chat.test.tsx`               | blocked |    0 |     7 | Open a direct room from an attested participant control.                                                                                                                       | G A U    | 32:8 V           |
| `participant-owner.test.tsx`              | blocked |    0 |     3 | Resolve who owns the selected profile.                                                                                                                                         | A X      | 28:8 V           |
| `people.test.tsx`                         | blocked |    0 |     9 | List profile-backed people and offer group membership.                                                                                                                         | A G X    | 31:36 V          |
| `placement.test.tsx`                      | blocked |    0 |     7 | Render and expose a linked placement according to live access.                                                                                                                 | S X U    | 21:8 V           |
| `profile-setup.test.tsx`                  | blocked |    0 |     1 | Offer the profile creation form when the wish is empty.                                                                                                                        | A U      | 12:8 V           |
| `profile-unavailable.test.tsx`            | blocked |    0 |     5 | Gate deletion and preserve owner moderation after profile loss.                                                                                                                | A S W    | D                |
| `reaction-controls.test.tsx`              | blocked |    0 |     7 | Update controls under profile changes and preserve actor authority.                                                                                                            | A W U E  | 21:8 V           |
| `reaction-ownership.test.tsx`             | blocked |    0 |     5 | Reject removal by another actor using the same profile.                                                                                                                        | A W E    | D                |
| `reactions.test.tsx`                      | blocked |    0 |     7 | Verify add and remove idempotence, stored links and refusals.                                                                                                                  | A W E X  | D                |
| `reader-state.test.tsx`                   | blocked |    0 |     5 | Isolate full shared-room interaction state for two viewers.                                                                                                                    | A U W    | 24:8 V           |
| `refusals.test.tsx`                       | blocked |    0 |    10 | Check every error reason, no-op and unchanged stored value.                                                                                                                    | W A S R  | D                |
| `reply-counts.test.tsx`                   | partial |    1 |     7 | Final Root 3 and Other 1, latest times, both readers and tombstones. No live intermediate sends, author removal, link or time-object comparisons.                              | N W X    | D                |
| `reply-ownership.test.tsx`                | blocked |    0 |     5 | Author-only editing and deletion in another person’s thread.                                                                                                                   | A W X    | D                |
| `reply-rules.test.tsx`                    | partial |    1 |     5 | Step 3 titles, counts and ordered planning thread, plus six visible records. No stored link equality, send validation, replyShape, title requests or exact errors.             | W X R    | D                |
| `retitle-catalog.test.tsx`                | blocked |    0 |     8 | Propagate shared title edits to members’ catalogs.                                                                                                                             | W X A    | 30:40 L          |
| `retitle-manager.test.tsx`                | blocked |    0 |     4 | Update manager and catalog after room retitle.                                                                                                                                 | W X U    | 32:8 V           |
| `retitle-members.test.tsx`                | blocked |    0 |     4 | Authorize title edits using current member rights.                                                                                                                             | S W      | D                |
| `retitle.test.tsx`                        | blocked |    0 |     8 | Shared title changes, control visibility and refusals.                                                                                                                         | S W U    | 26:8 V           |
| `room-change-notice.test.tsx`             | blocked |    0 |     5 | Validate and apply incoming change notices on join.                                                                                                                            | X G A    | 26:8 C           |
| `room-files.test.tsx`                     | blocked |    0 |    18 | Open the linked store and render room file controls.                                                                                                                           | B X U    | 41:8 V           |
| `room-link.test.tsx`                      | blocked |    0 |     2 | Read count and newest time through a held room link across a send.                                                                                                             | X W N    | D                |
| `room-malformed-messages.test.ts`         | blocked |    0 |     3 | Inject malformed messages and inspect retained neighbors and derived values.                                                                                                   | R N X    | 11:33 P          |
| `room-members.test.tsx`                   | blocked |    0 |     6 | Obtain the space roster and resolve each member’s profile.                                                                                                                     | S A      | 33:40 L          |
| `room-message-rights.test.ts`             | blocked |    0 |     2 | Inspect rights and canSend before and after first pull.                                                                                                                        | R S A    | 11:33 P          |
| `room.test.tsx`                           | partial |    2 |    18 | Repeated bodies with exact whitespace and count 3 (lines 223–227), plus independent tombstone and reply projections. No writer, participant, edit, moderation or error checks. | A W S X  | 22:8 V           |
| `row-editor.test.tsx`                     | blocked |    0 |    10 | Open, switch and commit a reader’s inline editor.                                                                                                                              | W A U    | 16:8 V           |
| `same-name.test.tsx`                      | blocked |    0 |     2 | Rendered people and recipient selection. Pure suffix checks are counted only in logic.                                                                                         | A G U    | 28:8 V           |
| `shared-room.test.tsx`                    | blocked |    0 |    15 | Resolve individual profile wishes and stored acts in one shared instance.                                                                                                      | A W X    | 25:8 V           |
| `start.test.tsx`                          | blocked |    0 |     2 | Require a reviewed ChatStart gesture on ChatStartSurface.                                                                                                                      | G W      | 17:48 C          |
| `thread-sessions.test.tsx`                | partial |    1 |    11 | Both readers’ selected rows and exclusions after presses, plus same-user sharing. No original VDOM predicates or send setup.                                                   | U W X    | 21:8 V           |
| `threads.test.tsx`                        | partial |    1 |     8 | Final main and thread membership, other-root selection, both-view navigation and absence of a nested start. No incremental sends, styles or per-row editing controls.          | U W A    | 26:8 V           |
| `viewer.test.tsx`                         | blocked |    0 |     7 | Resolve the viewer’s own linked profile and authority.                                                                                                                         | A X S    | D                |
| `window-sessions.test.tsx`                | partial |    1 |     4 | All four window body and request outcomes, plus same-user tab isolation. No original linked-room send setup.                                                                   | W X      | D                |
| `windows.test.tsx`                        | partial |    2 |     6 | All six groups of body, anchor, flag, ID, isolation and capacity outcomes. Root value and native selection tested, original cell-link equality and send setup open.            | W X      | D                |

## Assertion boundaries

The logic suite has 33 original cases in source order. Eighteen native tests
group several cases, including one assertion over the complete places array.

- **1–7** remain open, including skin tones, joiners, negative cases and the
  non-string input. No approximation to RGI emoji is used.
- **8–11** check the main flag, all five reply counts, thread destinations and
  newest times including absence. The maximum is 50 even when a reply comes
  before its root. The array retains each key. The original keyed object shape
  and bigint comparisons remain open.
- **12–17** check 3, 3.7 and 30 against 10, negative and missing counts, both
  anchors, both full-view slices and the empty slice with all four fields. Case
  13 still lacks NaN, Infinity and the string "3".
- **18–24** check all seven exact excerpt strings, including the 50-character
  boundary, internal whitespace, punctuation, cut between words, long word and
  49 whole cat emoji plus ellipsis. The Friday case checks both the exact string
  and the 50-character bound. All its characters occupy one UTF-16 unit each.
- **25–28** check all principal and suffix pairs including case, spaces, missing
  and blank names. The original record-shaped return remains open.
- **29–33** remain open for derived request names, replay filtering, replay at
  capacity, the exact limit and the over-limit error.

The window tests issue 48 separate fill events after the first two windows. They
verify 50 entries, no extra entry under either `one-too-many` or `toString`, and
successful replacement at capacity. Additional checks cover an out-of-order
reply and sessions belonging to the same user. The native verb combines open and
close using an operation field. There is no original per-cell writer claim
migration or link equality proof.

Reaction inputs group admitted reactions by profile. Equal times keep the input
traversal order. There is no test of the original profile links, the viewer’s
`mine` flag, cross-profile tie order in storage or schema filtering. The
rejected raw cases are a bare bigint time, nontext emoji, absent time, absent
profile and nonlink profile. A class-level handler refusal anywhere in this
directory does not establish the text or sequence of original errors.

## Blockers and evidence

IDs refer to the
[compiled-row specifications](../../docs/specs/compiled-row-runtime/). Some are
design constraints that need an explicit migration decision. They are not all
missing implementations of promised APIs. For the import probes below,
`import X` means adding the named export X to a minimal pattern's
`@commonfabric/pattern-language` import. The exact diagnostic for each is
`X.tsx:1:1 [Unresolved type] no authoring export X`, substituting the spelling
shown for both occurrences of X.

### S · Access, roster and deletion

SPACE-15, SPACE-21–23 and LANG-30. Import `spaceMembers`, `spaceAccess` or
`spaceDeleted`. SPACE-21 expressly forbids reading the space roster from a
stored plan. The original roster is authoritative. An application-maintained
participant list alone cannot establish equivalent membership or access. Settle
how to expose the reader's current rights and deletion state before placing a
room or deriving controls.

### G · Creation, admission and offers

SPACE-4–6, SPACE-16–18, LANG-88 and LABEL-25. Import `grantSpaceAccess`.
`Room.inSpace(undefined, {root:true})({})` produced
`f.tsx:4:62 [Unresolved type] unsupported member inSpace for PatternRef`.
Creating a local instance does not prove space creation, root placement or a
reviewed grant. The real catalog, participants and private inbox must take part
in join, offer, receipt and retry tests.

### A · Identity and attribution

LANG-25–28, LANG-34, LANG-81, LABEL-11 and LABEL-13. Import `principalOf`,
`profileOwnerOf` or `isWellFormedDID`. `String(viewer)` gave
`stringdid.tsx:2:75 [Type error] invalid scalar conversion`.
`AddIntegrity<string, readonly ["chat"]>` gave
`integrity.tsx:4:43 [PLAN-50] AddIntegrity requires a structured current-principal claim`.
Principal inputs and a minimal `RepresentsCurrentUser<string>` compile. Neither
establishes ownership of an arbitrary linked profile. The suffix and
direct-label tests consume display text and never authenticate it.

### W · Reviewed writes

PLAN-50, LANG-25–28, LABEL-11, LABEL-13, LABEL-25 and LIFE-80.
`TrustedActionWrite<string, typeof send, "ChatSend", "ChatSendSurface">` on
field x of a minimal default pattern failed with
`trust.tsx:1:1 [PLAN-50] uiContract on entry#default.x requires verified gesture evidence bound to the action, surface and disclosure`.
Reviewed start, send, edit, moderation, reaction and title changes need real
evidence on their own surfaces. A caller-supplied gesture flag would change the
contract.

### X · Linked records and dynamic data

LANG-10, LANG-16, LANG-21–22, LANG-100, DATA-61–63 and LIFE-42–43. Import
`spaceOf`, `spaceOfLink`, `Cell`, `getEntityId` or `SELF`. A `Cell<string>`
field gave
`cell.tsx:4:43 [Unresolved type] unsupported type Cell; write a concrete type`.
An open `Record<string, string>` gave
`open.tsx:4:43 [Unresolved type] unsupported type Record; write a concrete type`.
`Object.fromEntries` gave
`record.tsx:2:75 [Unresolved type] unsupported member fromEntries for Binding`.
Typed references work inside the room slice. The original cross-space
dereferences, ownership of linked messages, native view exports, arbitrary
catalog keys and live link updates still need end-to-end equivalents.

The open thread lists all its messages. A separate 100-reply tail with the root
prepended on every thread summary remains open (LANG-74, LIFE-42). The array
expression using concat gave
`room.tsx:1:1 [PLAN-61] unsupported array method concat`. Accumulating arrays
using push inside the projection gave
`[EFFECT-21] D14 requires a repeatable sink that permits demand. Issue mutating effects from a handler.`

### B · File store and uploads

LANG-9, LANG-22, LANG-70, LANG-109 and LIFE-81. Import `File`, `Blob` or
`getPatternEnvironment`. The FabriFile schema import also fails with F above.
Bytes can be stored. A file picked through a host control, admitted to the
correct space's live store and attached by a verified link is a separate
contract. Card selection in the existing application does not cover it.

### E · Single emoji

LANG-70, LANG-74–75 and LANG-78. The original RegExp constructor with the
RGI_Emoji property and v flag gave
`emoji.tsx:1:1 [PLAN-61] expected a regular expression literal`. The equivalent
v literal gave `regexp.tsx:1:1 [PLAN-61] unsupported regex flags`. Unicode mode
suffices for excerpts. It does not implement the original sequence check.

### K · Replay and request identity

LANG-3, LANG-33, LANG-77 and DATA-17–18. Import `eventKey`. The original attach
helper derives observable request names from a stable event key and file
position. The runtime mints opaque identities. Resolve the replay and receipt
contract before replacing those names.

### N · Time and invalid scalar inputs

LANG-9, LANG-67–68, LIFE-43 and LIFE-78. Import `FabricEpochNsec` or
`FabricDurationNsec`. A comparison of a bigint field with `10n` gave
`Big.tsx:1:1 [PLAN-61] use a numeric or boolean comparison`.
`Number.isFinite(s.x)` gave
`isfinite.tsx:4:62 [PLAN-35] use a constant scalar capture`. The numeric helper
checks finiteness through subtraction. In a test input, `Number.NaN` and
`Infinity` both gave
`invalid.test.ts:1:194 [LIFE-78] unsupported or ill-typed pure test expression`.
The string case gave
`invalid.test.ts:1:194 [LIFE-78] expected Number, received Literal("3")`.

### R · Storage and test observability

LIFE-78, LIFE-80–83 and LANG-21. The original raw runtime tests give P in the
table. LIFE-83 has no raw transaction injection, pre-pull read or direct
inspection of stored label claims. The typed runner checks the input before such
a malformed row could reach a view. Test these at the runtime boundary before
claiming the malformed-data, initial-rights or exact-error cases.

### U · Host views and rendering

LANG-58, LANG-84, LANG-109 and LIFE-81–83. Import `VIEWS` or `NAME`. The
original VNode helper import gives V above. Native button activation works. The
runner has no layout, style inspection or host element behavior. The custom
textarea diagnostic is recorded above. A live opaque mount still needs the real
placement and authorized room surface. A copied membership flag or independent
composer cannot establish this.

## Verification

The shared debug binaries came from
`/Users/berni/labs-worktrees/compiled-row-v2/runtime/core/target/debug`. All 40
FabriChat tests passed in 15 files at seeds 0 and 42. The second run used
`--json` and required a nonempty passing list for every file.
`deno task check-row-patterns` verified 74 entries including editor (10 plans),
main (9), manager (1) and room (3). The task invokes Cargo directly in this
checkout. A temporary launcher outside the repository forwarded only its
compiler invocation to the shared binary, passing through all compile arguments
and the exit status. No Rust build ran.
