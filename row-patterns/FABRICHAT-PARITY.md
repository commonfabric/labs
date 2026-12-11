# FabriChat original test audit

This inventory covers the room, manager and browser files found by the original
test discovery. A topic below states the narrow independently checked overlap.
The remaining assertions have the named dependency or behavior gap.

## Room sends and replies

HTTP, native and browser tests cover public General sends, cross-session
display, keyed root/reply targeting, and denial of unknown/nested roots. They do
not cover production-profile authorship, room membership and grants, or the
original renderer and optional reply surface.

- [composer-replies.test.tsx](../patterns/system/fabrichat/composer-replies.test.tsx)
- [composer.test.tsx](../patterns/system/fabrichat/composer.test.tsx)
- [multi-user.test.tsx](../patterns/system/fabrichat/multi-user.test.tsx)
- [reply-rules.test.tsx](../patterns/system/fabrichat/reply-rules.test.tsx)
- [reply-counts.test.tsx](../patterns/system/fabrichat/reply-counts.test.tsx)
- [room.test.tsx](../patterns/system/fabrichat/room.test.tsx)
- [thread-sessions.test.tsx](../patterns/system/fabrichat/thread-sessions.test.tsx)
- [threads.test.tsx](../patterns/system/fabrichat/threads.test.tsx)
- [fabrichat.test.ts](../patterns/integration/fabrichat.test.ts)

## Drafts and held reads

The main composer persists text and its host-issued revision per authenticated
actor and room. Tabs for the same actor see the saved draft. The text and
attachment send verbs clear it in the message transaction only when the
submitted text and revision still match. A definite refusal leaves the draft
available. Per-thread drafts and message edit drafts still live in the browser,
and attachment selections stay with the mounted composer.

The [composer cutover test](../runtime/core/server/tests/fabrichat_draft.py)
starts from the packaged revision-18 plan with a room, messages, an attachment,
and a receipt. The stopped upgrade preserves those records and starts with empty
drafts. The test covers two same-cookie Chromium tabs plus a different room
member, an attachment-only send, attachment rollback, exact replay after reopen,
and membership revocation. The older send verbs remain available to retained
callers.

The [compiled browser smoke](../runtime/row-client/test/smoke.cjs) checks that
Shift+Enter inserts a newline, a whitespace-only main send preserves the refused
draft, and Enter retries with a replacement body. It also checks that a remote
message preserves a reply draft and an accepted send clears it.

The compiled room moves focus into an opened thread. A writer opening an empty
thread can type immediately. An existing discussion or a reader starts at the
thread heading, and closing returns focus to the action that opened it. The
[mobile browser regression](../runtime/core/server/tests/chat_reply_focus.py)
checks General and a shared room, draft retention on reopen, and durable sends.

The original
[composer draft integration test](../patterns/integration/fabrichat-composer-drafts.test.ts)
checks that a deleted-quote refusal preserves the padded draft and the retry
stores the body with its spaces intact. The
[stopped upgrade test](../runtime/core/server/tests/fabrichat_upgrade.py) checks
that new sends and replies preserve exact Unicode whitespace in durable storage,
including bodies exceeding 2,000 characters. Existing General and personal-room
rows and receipts remain readable with their original content. Deleted quotes
and legacy held-session release remain open.

- [fabrichat-held-tab-release.test.ts](../patterns/integration/fabrichat-held-tab-release.test.ts)

## Local shared rooms

The owner of a local shared room admits a second session by its member address.
Admitted writers send and reply through the same compiled message plan as
General. A reader can receive the room without write access. Outsiders cannot
discover it in their directory, read, subscribe, load a thread, or write.
Revoking a member ends their live stream. A restored backup keeps owners and
room data and requires owners to add members again. The
[HTTP and Chromium rehearsal](../runtime/core/server/tests/shared_chat.py)
exercises these boundaries and checks that General remains separate.

This is the addressed membership slice of
[add-member offers](../patterns/system/fabrichat/add-member-offers.test.tsx).
Original authority relies on an attested chat address and access to the owning
space. Profile verification, owner grants from that space, offer delivery
through manager and inbox pieces, roster deduplication across multiple profiles,
and an invitation acceptance workflow remain open. A session address is scoped
to the local host and database.

## Actor and viewer authority

The native fixture verifies observer denial and separation of local actor IDs,
and private rooms deny outsiders. It does not model resolved acting profiles,
unavailable profiles, join-on-write, duplicate profile names, full row-level
rights or identity minting.

- [actor-ownership.test.tsx](../patterns/system/fabrichat/actor-ownership.test.tsx)
- [counterpart-profile.test.tsx](../patterns/system/fabrichat/counterpart-profile.test.tsx)
- [join-on-write.test.tsx](../patterns/system/fabrichat/join-on-write.test.tsx)
- [own-messages.test.tsx](../patterns/system/fabrichat/own-messages.test.tsx)
- [participant-chat.test.tsx](../patterns/system/fabrichat/participant-chat.test.tsx)
- [participant-owner.test.tsx](../patterns/system/fabrichat/participant-owner.test.tsx)
- [profile-setup.test.tsx](../patterns/system/fabrichat/profile-setup.test.tsx)
- [profile-unavailable.test.tsx](../patterns/system/fabrichat/profile-unavailable.test.tsx)
- [reader-state.test.tsx](../patterns/system/fabrichat/reader-state.test.tsx)
- [reply-ownership.test.tsx](../patterns/system/fabrichat/reply-ownership.test.tsx)
- [room-message-rights.test.ts](../patterns/system/fabrichat/room-message-rights.test.ts)
- [same-name.test.tsx](../patterns/system/fabrichat/same-name.test.tsx)
- [viewer.test.tsx](../patterns/system/fabrichat/viewer.test.tsx)
- [fabrichat-join.test.ts](../patterns/integration/fabrichat-join.test.ts)
- [fabrichat-room-members-multi-runtime.test.ts](../patterns/integration/fabrichat-room-members-multi-runtime.test.ts)
- [fabrichat-room-profile-wish-multi-runtime.test.ts](../patterns/integration/fabrichat-room-profile-wish-multi-runtime.test.ts)
- [fabrichat-room-sessions-multi-runtime.test.ts](../patterns/integration/fabrichat-room-sessions-multi-runtime.test.ts)

## Row display, history and windows

The authored compiled room renders ordered messages and the selected thread. It
filters the existing admitted projections for main messages, replies and
cross-posted replies and tallies the configured reactions from visible issuer
rows. The selected thread uses the existing bound read with the current actor,
room and root. Earlier descriptors that request the old presentation adapter
still load it. The renderer displays the familiar principal badge and applies
the existing ownership and room admission checks. Reviewed-action approvals
remain pinned to their reviewed display and composer sites.

Separate parity gaps include the original display adapters, unread/topic
activity, exact message links, and the original room-window boundaries.

- [activity.test.tsx](../patterns/system/fabrichat/activity.test.tsx)
- [display.test.tsx](../patterns/system/fabrichat/display.test.tsx)
- [legacy-replies.test.tsx](../patterns/system/fabrichat/legacy-replies.test.tsx)
- [logic.test.ts](../patterns/system/fabrichat/logic.test.ts)
- [message-links.test.tsx](../patterns/system/fabrichat/message-links.test.tsx)
- [room-malformed-messages.test.ts](../patterns/system/fabrichat/room-malformed-messages.test.ts)
- [window-sessions.test.tsx](../patterns/system/fabrichat/window-sessions.test.tsx)
- [windows.test.tsx](../patterns/system/fabrichat/windows.test.tsx)
- [fabrichat-room-fixture.test.ts](../patterns/integration/fabrichat-room-fixture.test.ts)

## Files and editing

The authored room editor opens the current body, offers Save and Cancel, and
shows an edited marker on accepted changes. An author can edit their own root or
reply. The stored message keeps its key, author, thread position, links to
replies and reactions. A scoped reader sees the new body. The room owner cannot
edit a member's message. The engine preserves the exact submitted text after
checking that it contains a non-whitespace character. The admission clock
timestamps the edit.

The
[stopped upgrade rehearsal](../runtime/core/server/tests/fabrichat_upgrade.py)
advances populated v4 rooms to v5 without rewriting prior rows or receipts. The
[browser smoke](../runtime/row-client/test/smoke.cjs) checks the initial body,
cancellation, refusal and accepted edits by two authors, while a third browser
observes the changes. Reload retains the thread and its reactions.

On the local host, a writer opens **Edit message** to attach a file to a root or
reply they authored. Closing the editor discards a pending file selection.
Attachments remain visible as named download links with accessible previews for
PNG, JPEG, and GIF. Each fetch checks the current session's room admission,
including after revocation. Downloads carry no cache entry. The host commits the
bytes, metadata, and room revision in one SQLite transaction. Files are limited
to 2 MiB each, 32 MiB and 256 attachments per room. Reusing the same upload ID
with identical input is safe after an interrupted response.

The [attachment acceptance](../runtime/core/server/tests/chat_files.py) checks
live room metadata, exact download bytes, cross-room denial, revocation, quota,
rollback, and restart. The [browser smoke](../runtime/row-client/test/smoke.cjs)
exercises the file chooser and preview in separate sessions.

The room and thread composers stage selected files in the current browser.
Remove a selected file before sending, or send the selection with optional text.
The host commits the message, attachments, room revision, and retry receipt
together. A lost-response retry returns the same receipt. The existing room
quota still applies, and one composed message can carry up to eight files and 8
MiB in total. Membership is checked at admission after the upload finishes. The
[shared-room Chromium test](../runtime/row-client/test/shared-chat.cjs) covers
selection and removal, attachment-only sends and replies, a lost response, and
revocation with a selected draft. The
[stopped upgrade test](../runtime/core/server/tests/fabrichat_upgrade.py)
preserves v5 message history, attachments, and receipts.

The original composer adds files to the space file store while selecting and
tracks each file's progress or removal result. The compiled composer keeps
selections in the current mounted form and sends bytes only when the message is
submitted. Persistent selection drafts, legacy file-store pointers, the original
CFC transfer rules, and stored-attachment removal remain open.

- [attachments.test.tsx](../patterns/system/fabrichat/attachments.test.tsx)
- [composer-attach.test.tsx](../patterns/system/fabrichat/composer-attach.test.tsx)
- [file-store.test.tsx](../patterns/system/fabrichat/file-store.test.tsx)
- [room-files.test.tsx](../patterns/system/fabrichat/room-files.test.tsx)
- [row-editor.test.tsx](../patterns/system/fabrichat/row-editor.test.tsx)
- [fabrichat-file-store-multi-runtime.test.ts](../patterns/integration/fabrichat-file-store-multi-runtime.test.ts)

## Room file directory

The original [room files test](../patterns/system/fabrichat/room-files.test.tsx)
opens the file store only for that session and only from its root room. Compiled
General, personal, and shared rooms can open their own **Files** disclosure. The
disclosure starts closed in each browser tab. Opening it requests the room's
attachment names and download addresses, including files attached to replies in
closed threads. A live attachment updates an open directory. The browser does
not fetch new file bodies for this directory. Selecting a file uses the existing
authenticated download route.

The [room browser test](../runtime/row-client/test/shared-chat.cjs) checks
independent disclosures, live updates, exact download bytes, and removal of the
directory on revocation. It holds a previously authorized directory response
until after revocation and verifies it cannot repopulate the room. The
[attachment acceptance](../runtime/core/server/tests/chat_files.py) covers
reader access, anonymous and outsider denial, isolated rooms, the 256-file
bound, and restart. Production file-store entries, owner management,
rename/removal, and root-space identity are separate original contracts.

The source lock can adopt lock revision 7 through the stopped
`--upgrade-workload DATABASE fabrichat` command. This presentation update keeps
the executable digest and needs no row migration.

## Thread placement

A member can check **Also send to the conversation** in an open thread. The
preference belongs to that actor and room, defaults to off, and survives reload.
Each subsequent send explicitly selects its destination. A reply in both views
has one message key, author and set of attachments. Its main-row link opens the
original thread. The browser acceptance exercises an independent member with a
different preference, keyboard toggling, text and attachment-only sends, reload,
revocation, and return to the thread. The executable upgrade retains the
original reply verbs and receipts. Quote-to-message composition, thread retitles
and the complete profile identity model remain open.

## Reactions

The compiled room shows the original six quick emoji choices under both root
messages and replies. A count represents independent authenticated actors.
Selecting a reaction adds the current actor's mark, and selecting their marked
count removes it. A repeated desired state leaves the mark unchanged. The scoped
room chooses which messages and reactions a reader can see.

The
[stopped upgrade rehearsal](../runtime/core/server/tests/fabrichat_upgrade.py)
advances v2 through v3 to v4, preserves prior rows and receipts, and reopens
root and reply reactions after restart. The
[Chromium smoke](../runtime/row-client/test/smoke.cjs) checks two writers, an
independent viewer, a removal, and persistence after reload. The
[shared room acceptance](../runtime/core/server/tests/shared_chat.py) also
checks a granted reader's successful read and an outsider's refused write.

This uses the signed-in local actor as the issuer. The original reacting
profile, reviewed integrity surfaces, hover card listing resolver-backed profile
names, arbitrary single-emoji picker, and legacy malformed reactions remain
outside this path.

- [message-row-malformed-reactions.test.ts](../patterns/system/fabrichat/message-row-malformed-reactions.test.ts)
- [reaction-controls.test.tsx](../patterns/system/fabrichat/reaction-controls.test.tsx)
- [reaction-ownership.test.tsx](../patterns/system/fabrichat/reaction-ownership.test.tsx)
- [reactions.test.tsx](../patterns/system/fabrichat/reactions.test.tsx)
- [fabrichat-row-first-act.test.ts](../patterns/integration/fabrichat-row-first-act.test.ts)

## Member offers and direct conversations

No original grant, join request, re-offer, stamped offer, multi-member mutation
or private direct-message transition. Creator-scoped single-owner rooms are a
different authority rule.

- [accept.test.tsx](../patterns/system/fabrichat/accept.test.tsx)
- [add-member-offers.test.tsx](../patterns/system/fabrichat/add-member-offers.test.tsx)
- [add-member.test.tsx](../patterns/system/fabrichat/add-member.test.tsx)
- [direct-label.test.tsx](../patterns/system/fabrichat/direct-label.test.tsx)
- [direct-reoffer.test.tsx](../patterns/system/fabrichat/direct-reoffer.test.tsx)
- [direct.test.tsx](../patterns/system/fabrichat/direct.test.tsx)
- [join.test.tsx](../patterns/system/fabrichat/join.test.tsx)
- [members.test.tsx](../patterns/system/fabrichat/members.test.tsx)
- [offers.test.tsx](../patterns/system/fabrichat/offers.test.tsx)
- [people.test.tsx](../patterns/system/fabrichat/people.test.tsx)
- [room-members.test.tsx](../patterns/system/fabrichat/room-members.test.tsx)
- [shared-room.test.tsx](../patterns/system/fabrichat/shared-room.test.tsx)
- [fabrichat-add-offer-multi-runtime.test.ts](../patterns/integration/fabrichat-add-offer-multi-runtime.test.ts)
- [fabrichat-offer-no-stream-multi-runtime.test.ts](../patterns/integration/fabrichat-offer-no-stream-multi-runtime.test.ts)
- [fabrichat-room-list-offered.test.ts](../patterns/integration/fabrichat-room-list-offered.test.ts)
- [fabrichat-stamped-title-offers-multi-runtime.test.ts](../patterns/integration/fabrichat-stamped-title-offers-multi-runtime.test.ts)

## Manager, catalog and list

Home's local personal room create/navigation is verified; it does not exercise
FabriChat's manager/catalog constructors, lookup/adoption of an old entry, room
placement, repeated concurrent creation, flat bindings, refused entries or
session release.

- [catalog-validation.test.tsx](../patterns/system/fabrichat/catalog-validation.test.tsx)
- [container-archive.test.tsx](../patterns/system/fabrichat/container-archive.test.tsx)
- [creation.test.tsx](../patterns/system/fabrichat/creation.test.tsx)
- [deleted-rooms.test.tsx](../patterns/system/fabrichat/deleted-rooms.test.tsx)
- [labeled-manager-join.test.tsx](../patterns/system/fabrichat/labeled-manager-join.test.tsx)
- [labeled-manager.test.tsx](../patterns/system/fabrichat/labeled-manager.test.tsx)
- [manager-refusals.test.tsx](../patterns/system/fabrichat/manager-refusals.test.tsx)
- [manager.test.tsx](../patterns/system/fabrichat/manager.test.tsx)
- [owner-obliteration.test.tsx](../patterns/system/fabrichat/owner-obliteration.test.tsx)
- [placement.test.tsx](../patterns/system/fabrichat/placement.test.tsx)
- [refusals.test.tsx](../patterns/system/fabrichat/refusals.test.tsx)
- [room-link.test.tsx](../patterns/system/fabrichat/room-link.test.tsx)
- [start.test.tsx](../patterns/system/fabrichat/start.test.tsx)
- [fabrichat-container-index.test.ts](../patterns/integration/fabrichat-container-index.test.ts)
- [fabrichat-created-room-multi-runtime.test.ts](../patterns/integration/fabrichat-created-room-multi-runtime.test.ts)
- [fabrichat-deleted-room.test.ts](../patterns/integration/fabrichat-deleted-room.test.ts)
- [fabrichat-flat-manager-send.test.ts](../patterns/integration/fabrichat-flat-manager-send.test.ts)
- [fabrichat-manager-profile-wish-multi-runtime.test.ts](../patterns/integration/fabrichat-manager-profile-wish-multi-runtime.test.ts)
- [fabrichat-manager-quiet-multi-runtime.test.ts](../patterns/integration/fabrichat-manager-quiet-multi-runtime.test.ts)
- [fabrichat-manager-sessions-multi-runtime.test.ts](../patterns/integration/fabrichat-manager-sessions-multi-runtime.test.ts)
- [fabrichat-manager.test.ts](../patterns/integration/fabrichat-manager.test.ts)
- [fabrichat-placed-room.test.ts](../patterns/integration/fabrichat-placed-room.test.ts)
- [fabrichat-placement-deleted.test.ts](../patterns/integration/fabrichat-placement-deleted.test.ts)
- [fabrichat-refused-room.test.ts](../patterns/integration/fabrichat-refused-room.test.ts)
- [fabrichat-repeated-creates-multi-runtime.test.ts](../patterns/integration/fabrichat-repeated-creates-multi-runtime.test.ts)
- [fabrichat-room-list-adoption.test.ts](../patterns/integration/fabrichat-room-list-adoption.test.ts)
- [fabrichat-room-list-derived.test.ts](../patterns/integration/fabrichat-room-list-derived.test.ts)
- [fabrichat-room-list-kept-rooms.test.ts](../patterns/integration/fabrichat-room-list-kept-rooms.test.ts)
- [fabrichat-rooms-unservable-entry-multi-runtime.test.ts](../patterns/integration/fabrichat-rooms-unservable-entry-multi-runtime.test.ts)
- [fabrichat-spaces-multi-runtime.test.ts](../patterns/integration/fabrichat-spaces-multi-runtime.test.ts)
- [fabrichat-update-rehearsal.test.ts](../patterns/integration/fabrichat-update-rehearsal.test.ts)

## Change notices and title retention

No authored retitle, catalog/member title propagation, room-change notices or
stamped registration durability equivalent.

- [retitle-catalog.test.tsx](../patterns/system/fabrichat/retitle-catalog.test.tsx)
- [retitle-manager.test.tsx](../patterns/system/fabrichat/retitle-manager.test.tsx)
- [retitle-members.test.tsx](../patterns/system/fabrichat/retitle-members.test.tsx)
- [retitle.test.tsx](../patterns/system/fabrichat/retitle.test.tsx)
- [room-change-notice.test.tsx](../patterns/system/fabrichat/room-change-notice.test.tsx)
- [fabrichat-stamped-catalog-multi-runtime.test.ts](../patterns/integration/fabrichat-stamped-catalog-multi-runtime.test.ts)
- [fabrichat-stamped-records-multi-runtime.test.ts](../patterns/integration/fabrichat-stamped-records-multi-runtime.test.ts)

## Label and trust boundaries

Local reader/write gates and owner-scoped rooms are verified. Legacy CFC fields,
grant closure, profile and inbox labels, and label-aware catalog/manager
projection are unpaired.

| What the user does                                                      | Original FabriChat                                                                   | Compiled coverage                                                                                                                                                            |
| ----------------------------------------------------------------------- | ------------------------------------------------------------------------------------ | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Sends a room message, posts to a thread or replies                      | Four allowed writers share the reviewed ChatSend surface.                            | Ordinary rooms accept authorized sends without reviewed UI evidence. An isolated plain-text trial checks a signature against the displayed room, draft, reply and placement. |
| Edits, deletes or obliterates a message                                 | Each operation has its own reviewed action and surface.                              | Supported message changes check the actor. Server-verified UI evidence and the full original obliteration policy remain open.                                                |
| Adds or removes a reaction                                              | Two reviewed actions share a surface. The element policy binds the actor and writer. | The compiled reaction service checks the local actor and message. Original reviewed evidence remains open.                                                                   |
| Starts or retitles a conversation, retitles a thread or admits a member | Start, retitle and add-member each have a reviewed surface.                          | The server checks membership changes. Remove member checks native browser activation. The original reviewed management actions remain open.                                  |
| Reads a message                                                         | The authorship component checks the current body against the author profile.         | The compiled projection carries the recorded issuer. The renderer has no verified body/profile authorship evidence.                                                          |

The isolated trial, withheld from the build, signs with a key enrolled on first
use under the local session. Independent proof of presence, verified body
authorship and reviewed attachment sending remain open. The
[original surface inventory](survey/fabrichat/NEEDS.md) links to the record
policies and the message row.

See the
[original write policies](../patterns/system/fabrichat/room-records.tsx),
[composer](../patterns/system/fabrichat/room.tsx),
[message row](../patterns/system/fabrichat/message-row.tsx), and
[compiled byline](../runtime/row-client/src/render/presentation.js).

- [labels.test.tsx](../patterns/system/fabrichat/labels.test.tsx)
- [fabrichat-labeled-catalog-multi-runtime.test.ts](../patterns/integration/fabrichat-labeled-catalog-multi-runtime.test.ts)
- [fabrichat-labeled-inbox-multi-runtime.test.ts](../patterns/integration/fabrichat-labeled-inbox-multi-runtime.test.ts)
- [fabrichat-labeled-manager-multi-runtime.test.ts](../patterns/integration/fabrichat-labeled-manager-multi-runtime.test.ts)
- [fabrichat-labeled-own-profile-multi-runtime.test.ts](../patterns/integration/fabrichat-labeled-own-profile-multi-runtime.test.ts)

The Files disclosure and per-message attachment controls use the shared file
renderer. The authored display binds each control to a projected message key.
Uploads appear only in the owner's edit surface. The file endpoint authorizes
every preview and download against current membership, including existing
`/api/chat-files/<id>` download URLs for locally stored uploads. The shared
renderer also serves the independently authored Field Notebook using its
different relation and projected file output.

Checked evidence comes from
[HTTP acceptance](../runtime/core/server/tests/http_acceptance.py),
[subscriptions](../runtime/core/server/tests/view_subscription.py),
[native meaning checks](../runtime/core/workloads/meaning.ts) and
[Chromium smoke](../runtime/row-client/test/smoke.cjs).
