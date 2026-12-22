---
status: historical
created: 2026-12-22
archived: 2026-12-22
reason: "Record of the original tests the rewritten patterns do not carry over, taken when the parity suite was removed."
---

# Original tests the rewritten patterns dropped

FabriChat, Home, Lunch Poll and Topics were rewritten for the compiled row
runtime. A parity suite in `base/pattern-language/parity/` listed every test of
each original pattern, and either named the test that replaced it or gave the
reason it was dropped. The suite was removed on 2026-12-22, when its useful
scenarios became pattern tests. These are its 342 dropped entries, with the
reasons as the suite recorded them. A path is relative to `patterns-legacy/`. A
name after `#` is a case in that file.

Some of these behaviors have been covered since. For example, the client's
browser tests create a profile in Home and check it after a reload.

## FabriChat

A direct room reserves permanent removal for an owner acting on their own message. A writer can edit and delete their own messages.

- `system/fabrichat/direct.test.tsx`

The room trace checks owner and writer controls and cancellation. The installed server refuses permanent removal even for the owner, so the group moderation contract is incomplete.

- `system/fabrichat/members.test.tsx`

Edits, deletions, replies and cancellation have shared room checks. The installed room cannot complete the original permanent removal step.

- `system/fabrichat/room.test.tsx`

Start requests record completed room addresses. Pending, undated and replayed outcomes keyed by caller-supplied IDs have no equivalent. The native starts tests cover expiry and count limits.

- `system/fabrichat/request-retention.test.tsx`

The room and start callbacks do not implement legacy catalog adoption, labeled document placement, container rosters, or profile inbox offers. The shell owns space creation and grants.

- `integration/fabrichat-container-index.test.ts#lists a declared chat once joined, forgets only that conversation, and restores it with a fresh revision`
- `integration/fabrichat-container-index.test.ts#lists a declared chat reached through a document holding only a link while the list carries a label`
- `integration/fabrichat-container-index.test.ts#lists a room once through standalone and container entries and keeps forgetting it independent of its container`
- `integration/fabrichat-container-index.test.ts#lists an unsaved container's real room on a visit and not on its viewer's message, and notes the next one`
- `` integration/fabrichat-created-room-multi-runtime.test.ts#`with server execution ${serverExecution ? "on" : "off"}` / reports a new direct room as the room `rooms` lists, with its counterpart ``
- `integration/fabrichat-deleted-room.test.ts#takes a deleted room's notice off the page, and leaves a live room's`
- `integration/fabrichat-direct-offer-multi-runtime.test.ts#offers a direct room through a profile whose pointer document holds a copy of the inbox's label beneath its slot`
- `` integration/fabrichat-file-store-multi-runtime.test.ts#`with server execution ${serverExecution ? "on" : "off"}` / offers each member a removal exactly where the store then admits it ``
- `` integration/fabrichat-file-store-multi-runtime.test.ts#`with server execution ${serverExecution ? "on" : "off"}` / refuses the first add of a member whose home lists no profile, as having no profile ``
- `` integration/fabrichat-file-store-multi-runtime.test.ts#`with server execution ${serverExecution ? "on" : "off"}` / settles a creator's requests read when a member's profile is private ``
- `` integration/fabrichat-file-store-multi-runtime.test.ts#`with server execution ${serverExecution ? "on" : "off"}` / takes an add from a member who opened the store by its own id, recording that member as its adder ``
- `` integration/fabrichat-file-store-multi-runtime.test.ts#`with server execution ${serverExecution ? "on" : "off"}` / takes an add from a member who opened the store through the link the room holds, recording that member as its adder ``
- `` integration/fabrichat-file-store-multi-runtime.test.ts#`with server execution ${serverExecution ? "on" : "off"}` / takes an add from a second runtime of a member, which opened the store after the member's first runtime did ``
- `` integration/fabrichat-file-store-multi-runtime.test.ts#`with server execution ${serverExecution ? "on" : "off"}` / takes the first add of a member to a store no client has opened ``
- `` integration/fabrichat-file-store-multi-runtime.test.ts#`with server execution ${serverExecution ? "on" : "off"}` / takes the first add of a member, whose client has never opened the store ``
- `` integration/fabrichat-file-store-multi-runtime.test.ts#`with server execution ${serverExecution ? "on" : "off"}` / takes the first add of the creator, whose client has never opened the store ``
- `integration/fabrichat-file-store-multi-runtime.test.ts#lists the entries of a store the room reaches only through a link`
- `` integration/fabrichat-flat-manager-send.test.ts#`stores a shared message through a ${labeled ? "root-private" : "public"} manager's ${discovered ? "discovered" : "supplied"} flat bindings` ``
- `` integration/fabrichat-flat-manager-send.test.ts#a room whose code changes / `adopts it over a ${labeled ? "root-private" : "public"} manager, and a fresh session derives its state` ``
- `integration/fabrichat-held-tab-release.test.ts#shows a message sent after another session's release, in a tab that held the room across it`
- `integration/fabrichat-join.test.ts#lets two people start a direct chat from home, join it from its link, and exchange a message`
- `integration/fabrichat-join.test.ts#lists a group in the chats of someone who only opens its page`
- `integration/fabrichat-join.test.ts#offers a group to someone its creator adds from the people panel of its page`
- `integration/fabrichat-join.test.ts#starts a direct chat from a participant's chip in a group room`
- `integration/fabrichat-labeled-catalog-multi-runtime.test.ts#lists each group created after a retitle carries the label onto an entry's title`
- `integration/fabrichat-labeled-catalog-multi-runtime.test.ts#offers a direct room found again to its counterpart, through their profile's inbox`
- `integration/fabrichat-labeled-inbox-multi-runtime.test.ts#offers a direct room created naming the counterpart's profile`
- `integration/fabrichat-labeled-inbox-multi-runtime.test.ts#offers a direct room found again to its counterpart, and stops listing their notice`
- `integration/fabrichat-labeled-manager-multi-runtime.test.ts#records a send in a room whose viewer's manager carries a label the room's space doesn't admit`
- `integration/fabrichat-labeled-own-profile-multi-runtime.test.ts#creates a direct room with someone named by their profile`
- `integration/fabrichat-labeled-own-profile-multi-runtime.test.ts#refuses a group naming one of her own profiles`
- `` integration/fabrichat-manager-profile-wish-multi-runtime.test.ts#`with server execution ${serverExecution ? "on" : "off"}` / keeps the start controls enabled, and the address, in the documents a session that found the profile reads, after a session whose wish failed runs the manager ``
- `integration/fabrichat-manager-quiet-multi-runtime.test.ts#commits nothing more once every runtime has caught up with a room a stranger can't read`
- `integration/fabrichat-manager-sessions-multi-runtime.test.ts#writes as many documents in a later session's scope whether the manager lists one room or three`
- `integration/fabrichat-manager.test.ts#creates each room as its space's root, at the address the space's genesis reserves for one`
- `integration/fabrichat-manager.test.ts#creates each room in a space of its own that grants its creator, and a direct room's counterpart, alone`
- `` integration/fabrichat-manager.test.ts#declares each room's space a `fabrichat-room` ``
- `` integration/fabrichat-manager.test.ts#reads a chip's `target.name`, arriving as the link to a profile, as that profile's cell ``
- `integration/fabrichat-manager.test.ts#refuses a group naming other members, telling the person to update their app, and creates no space`
- `integration/fabrichat-offer-no-stream-multi-runtime.test.ts#a member whose inbox is in a deleted space / lists them on a direct room's roster, and queues no notice for them`
- `integration/fabrichat-offer-no-stream-multi-runtime.test.ts#a member whose inbox is in a space that doesn't admit the sender / lists them on a direct room's roster, and queues no notice for them`
- `` integration/fabrichat-offer-no-stream-multi-runtime.test.ts#a member whose inbox pointer names a piece with no `receive` / lists them on a direct room's roster, and queues no notice for them ``
- `` integration/fabrichat-offer-no-stream-multi-runtime.test.ts#a member whose inbox pointer names a stored stream marker at `receive` / lists them on a direct room's roster, and queues no notice for them ``
- `` integration/fabrichat-offer-no-stream-multi-runtime.test.ts#a member whose inbox pointer names an object at `receive` / lists them on a direct room's roster, and queues no notice for them ``
- `` integration/fabrichat-offer-no-stream-multi-runtime.test.ts#a member whose inbox pointer names text at `receive` / lists them on a direct room's roster, and queues no notice for them ``
- `integration/fabrichat-offer-no-stream-multi-runtime.test.ts#offers the room to a member whose inbox takes offers`
- `` integration/fabrichat-placed-room.test.ts#lists the participants its space's root lists, for a room with no `about` ``
- `integration/fabrichat-placed-room.test.ts#stores a message in a social space while the viewer's manager has a confidential catalog in Home`
- `` integration/fabrichat-placement-deleted.test.ts#reads `deleted` for a room whose space the memory server refuses as deleted ``
- `integration/fabrichat-refused-room.test.ts#draws a room's notice after the person, removed from the room, starts the chat again`
- `integration/fabrichat-repeated-creates-multi-runtime.test.ts#creates groups after finding a direct room again`
- `integration/fabrichat-room-list-adoption.test.ts#adopting a room that a client opens while it adopts / leaves the opened room's piece running, and starts the other's not at all`
- `integration/fabrichat-room-list-adoption.test.ts#adopting rooms the catalog lists with no membership / a client booting after the adoption / receives no document from any room's space`
- `integration/fabrichat-room-list-adoption.test.ts#adopting rooms the catalog lists with no membership / leaves no intent outstanding and no speculative entry in a room's space`
- `integration/fabrichat-room-list-adoption.test.ts#adopting rooms the catalog lists with no membership / leaves no room's piece running, and no node of the room pattern`
- `integration/fabrichat-room-list-adoption.test.ts#adopting rooms the catalog lists with no membership / leaves the pieces that ran before it running, and no other`
- `integration/fabrichat-room-list-adoption.test.ts#adopting rooms the catalog lists with no membership / records each room's adoption, and refuses the space with no room`
- `integration/fabrichat-room-list-derived.test.ts#a container's conversation once the catalog archives its container / lists only the person's own room once the container is archived`
- `integration/fabrichat-room-list-derived.test.ts#a container's conversation once the catalog archives its container / lists the container's chat before the container is archived`
- `integration/fabrichat-room-list-derived.test.ts#a container's conversation once the catalog archives its container / opens no session to the container's space, and receives no document from it`
- `integration/fabrichat-room-list-derived.test.ts#a direct room with a counterpart whose profile is named / finds the room's roster listing the counterpart's profile`
- `integration/fabrichat-room-list-derived.test.ts#a direct room with a counterpart whose profile is named / labels the room with the counterpart's principal, shortened`
- `integration/fabrichat-room-list-derived.test.ts#a direct room with a counterpart whose profile is named / lists the room in a fresh client without opening a session to either space`
- `integration/fabrichat-room-list-derived.test.ts#a direct room with a counterpart whose profile is named / lists the room in a fresh client without receiving a document from either space`
- `integration/fabrichat-room-list-derived.test.ts#a direct room with a counterpart whose profile is named / opens no session to the counterpart's profile space while it renders the list`
- `integration/fabrichat-room-list-derived.test.ts#a direct room with a counterpart whose profile is named / receives no document from the counterpart's profile space while it renders the list`
- `integration/fabrichat-room-list-derived.test.ts#a fresh client once another has rendered the manager's view / finds the rendered view linking each room`
- `integration/fabrichat-room-list-derived.test.ts#a fresh client once another has rendered the manager's view / opens no session to any room's space, from bring-up on`
- `integration/fabrichat-room-list-derived.test.ts#a fresh client once another has rendered the manager's view / receives no document from any room's space, from bring-up on`
- `integration/fabrichat-room-list-kept-rooms.test.ts#a fresh client listing a direct room started with a profile / lists the room with a handle on the counterpart's profile`
- `integration/fabrichat-room-list-kept-rooms.test.ts#a fresh client listing a direct room started with a profile / receives no document from the profile's space until it reads the profile`
- `integration/fabrichat-room-list-kept-rooms.test.ts#a fresh client listing the rooms / is refused no room's space while it lists them`
- `integration/fabrichat-room-list-kept-rooms.test.ts#a fresh client listing the rooms / lists each room with the message count its manager last heard`
- `integration/fabrichat-room-list-kept-rooms.test.ts#a fresh client listing the rooms / opens no session to any room's space, from bring-up on`
- `integration/fabrichat-room-list-kept-rooms.test.ts#a fresh client listing the rooms / receives no document from another room's space when it creates a group`
- `integration/fabrichat-room-list-kept-rooms.test.ts#a fresh client listing the rooms / receives no document from another room's space when it opens a direct room`
- `integration/fabrichat-room-list-kept-rooms.test.ts#a fresh client listing the rooms / receives no document from any room's space, from bring-up on`
- `integration/fabrichat-room-list-kept-rooms.test.ts#a fresh client subscribing to the list before Home is brought up / receives no document from any room's space, from bring-up on`
- `integration/fabrichat-room-list-kept-rooms.test.ts#a room the catalog lists with no membership / lists the room once the host adopts it, and not before`
- `integration/fabrichat-room-list-kept-rooms.test.ts#a room the catalog lists with no membership / reads the adopted room's space, and no other room's`
- `integration/fabrichat-room-list-kept-rooms.test.ts#a second fresh client of the same Home / receives no document from any room's space either`
- `integration/fabrichat-room-list-kept-rooms.test.ts#opening a room that is gone / has opened a session to the rooms it opened, and to no other room`
- `integration/fabrichat-room-list-kept-rooms.test.ts#opening a room that is gone / is refused a deleted room's space as deleted`
- `integration/fabrichat-room-list-kept-rooms.test.ts#opening a room that is gone / is refused a revoked room's space, not as deleted`
- `integration/fabrichat-room-list-kept-rooms.test.ts#opening a room that is gone / receives no document from the rooms it didn't open`
- `integration/fabrichat-room-list-offered.test.ts#adopting a room whose roster lacks the person / finds the roster listing Ivan alone before the adoption`
- `integration/fabrichat-room-list-offered.test.ts#adopting a room whose roster lacks the person / leaves the room's roster as it is`
- `integration/fabrichat-room-list-offered.test.ts#adopting a room whose roster lacks the person / lists the room for the person`
- `integration/fabrichat-room-list-offered.test.ts#adopting a room whose roster lacks the person / receives no document from the room's space at a later boot`
- `integration/fabrichat-room-list-offered.test.ts#adopting a room whose roster lacks the person / records the room's adoption, and leaves the room's piece unstarted`
- `integration/fabrichat-room-list-offered.test.ts#two people adopting one room at once / leaves the room's roster as it is`
- `integration/fabrichat-room-list-offered.test.ts#two people adopting one room at once / records each one's adoption`
- `integration/fabrichat-room-members-multi-runtime.test.ts#gives each session the members it can read, with the profiles it can read as theirs, and commits nothing more once every runtime has caught up`
- `` integration/fabrichat-room-profile-wish-multi-runtime.test.ts#`with server execution ${serverExecution ? "on" : "off"}` / keeps the profile in the room documents a session that found it reads, after a session whose wish failed runs the room ``
- `` integration/fabrichat-room-sessions-multi-runtime.test.ts#`with server execution ${serverExecution ? "on" : "off"}` / writes as many documents in a later session's scope whether the room holds one message or four ``
- `` integration/fabrichat-rooms-unservable-entry-multi-runtime.test.ts#`with server execution ${serverExecution ? "on" : "off"}` / lists each new group beside a saved entry for a served space that holds no room ``
- `` integration/fabrichat-rooms-unservable-entry-multi-runtime.test.ts#`with server execution ${serverExecution ? "on" : "off"}` / lists each new group beside a saved entry for a space this replica can't serve ``
- `` integration/fabrichat-rooms-unservable-entry-multi-runtime.test.ts#`with server execution ${serverExecution ? "on" : "off"}` / lists each new group when the catalog holds no other entry ``
- `` integration/fabrichat-rooms-unservable-entry-multi-runtime.test.ts#`with server execution ${serverExecution ? "on" : "off"}` / `lists each new group beside a ${kind} membership in a room this replica can't serve` ``
- `integration/fabrichat-spaces-multi-runtime.test.ts#lets a direct room's counterpart read it, and refuses a stranger`
- `integration/fabrichat-spaces-multi-runtime.test.ts#lets a group room's member read it, and refuses a stranger`
- `integration/fabrichat-spaces-multi-runtime.test.ts#reads a group room's message count through the manager's link, and starts a room after it`
- `integration/fabrichat-stamped-catalog-multi-runtime.test.ts#creates a direct room, and lists it in the catalog`
- `integration/fabrichat-stamped-catalog-multi-runtime.test.ts#creates a group, and lists it in the catalog`
- `integration/fabrichat-stamped-records-multi-runtime.test.ts#creates a direct room with a counterpart named by principal, and records it`
- `integration/fabrichat-stamped-records-multi-runtime.test.ts#creates a group after a start sent again under a labeled outcome's id`
- `integration/fabrichat-stamped-records-multi-runtime.test.ts#creates a group under the id of an outcome the manager discarded`
- `integration/fabrichat-stamped-title-offers-multi-runtime.test.ts#joins a group the catalog lists, under a request`
- `integration/fabrichat-stamped-title-offers-multi-runtime.test.ts#offers a direct room found again to its counterpart, through their profile's inbox`
- `integration/fabrichat-start-outcomes-multi-runtime.test.ts#shows a start sent again under its id its outcome in the session sending it, and creates nothing`
- `system/fabrichat/accept.test.tsx`
- `system/fabrichat/catalog-validation.test.tsx`
- `system/fabrichat/container-archive.test.tsx`
- `system/fabrichat/container-participants.test.tsx`
- `system/fabrichat/counterpart-profile.test.tsx`
- `system/fabrichat/deleted-rooms.test.tsx`
- `system/fabrichat/direct-label.test.tsx`
- `system/fabrichat/direct-reoffer.test.tsx`
- `system/fabrichat/file-store.test.tsx`
- `system/fabrichat/join-on-write.test.tsx`
- `system/fabrichat/labeled-manager-join.test.tsx`
- `system/fabrichat/labeled-manager.test.tsx`
- `system/fabrichat/labels.test.tsx`
- `system/fabrichat/manager-refusals.test.tsx`
- `system/fabrichat/manager.test.tsx`
- `system/fabrichat/offers.test.tsx`
- `system/fabrichat/placement.test.tsx`
- `system/fabrichat/retitle-catalog.test.tsx`
- `system/fabrichat/retitle-manager.test.tsx`
- `system/fabrichat/retitle-members.test.tsx`
- `system/fabrichat/retitle.test.tsx`
- `system/fabrichat/room-change-notice.test.tsx`
- `system/fabrichat/room-files.test.tsx`
- `system/fabrichat/room-link.test.tsx`
- `system/fabrichat/room-members.test.tsx`
- `system/fabrichat/start.test.tsx`

The original room fixture builder and deployed cell update rehearsal target cell storage.

- `integration/fabrichat-update-rehearsal.test.ts#lists another profile on a roster the deployed release stored`
- `integration/fabrichat-update-rehearsal.test.ts#reads back every stored slot the deployed release wrote, and offers none of its adds' outcomes`
- `integration/fabrichat-room-fixture.test.ts#writerCount / returns one writer per message when there are fewer messages`
- `integration/fabrichat-room-fixture.test.ts#authorOf / returns each member a block of consecutive messages`
- `integration/fabrichat-room-fixture.test.ts#authorOf / returns only members of the room`
- `integration/fabrichat-room-fixture.test.ts#messageHeading / returns a heading no other message of a 300-message room holds`
- `` integration/fabrichat-room-fixture.test.ts#messageHeading / returns the one-based message number between `Message ` and a period ``
- `integration/fabrichat-room-fixture.test.ts#reactedMessages / returns at least seven messages in the fixed-size room`
- `integration/fabrichat-room-fixture.test.ts#reactedMessages / returns every third message, the first included`
- `integration/fabrichat-room-fixture.test.ts#reactedMessages / returns none in a room of one member`
- `integration/fabrichat-room-fixture.test.ts#threadRoots / returns no more roots than there are messages`
- `integration/fabrichat-room-fixture.test.ts#threadRoots / returns only roots among the room's latest hundred messages`
- `integration/fabrichat-room-fixture.test.ts#threadRoots / returns the latest messages, newest first`
- `integration/fabrichat-room-fixture.test.ts#writerCount / returns every member when there are at least as many messages`
- `integration/fabrichat-update-rehearsal.test.ts#adopts this tree's source for Home and each room, refusing and dropping nothing`
- `integration/fabrichat-update-rehearsal.test.ts#edits, and changes the reactions on, a message the deployed release stored`
- `integration/fabrichat-update-rehearsal.test.ts#finds the direct room the manager holds when a direct chat with the same person starts again`
- `integration/fabrichat-update-rehearsal.test.ts#lists the manager's rooms and outgoing notices and the group room's members after the update, and a room started since`
- `integration/fabrichat-update-rehearsal.test.ts#takes a stamp naming someone whose data it does not hold off the manager's result at the update`
- `integration/fabrichat-update-rehearsal.test.ts#writes as many documents in a later session's scope of the updated group room however many messages it holds`

The typed room has two fixed emoji, no importer for legacy or malformed cells, and no lazily derived message-rights cells.

- `system/fabrichat/legacy-replies.test.tsx`
- `` system/fabrichat/message-row-malformed-reactions.test.ts#tallies / a stored reaction its schema doesn't accept / is left out when it lacks a `reactorProfile` ``
- `` system/fabrichat/message-row-malformed-reactions.test.ts#tallies / a stored reaction its schema doesn't accept / is left out when it lacks a `sentAt` ``
- `` system/fabrichat/message-row-malformed-reactions.test.ts#tallies / a stored reaction its schema doesn't accept / is left out when its `emoji` isn't text ``
- `` system/fabrichat/message-row-malformed-reactions.test.ts#tallies / a stored reaction its schema doesn't accept / is left out when its `reactorProfile` isn't a link ``
- `` system/fabrichat/message-row-malformed-reactions.test.ts#tallies / a stored reaction its schema doesn't accept / is left out when its `sentAt` is a bare bigint ``
- `` system/fabrichat/room-malformed-messages.test.ts#a stored message its schema doesn't accept / is left out when it lacks a `sentAt` ``
- `` system/fabrichat/room-malformed-messages.test.ts#a stored message its schema doesn't accept / is left out when its `body` is neither text nor the deleted marker ``
- `` system/fabrichat/room-malformed-messages.test.ts#a stored message its schema doesn't accept / is left out when its `sentAt` is a bare bigint ``
- `` system/fabrichat/room-message-rights.test.ts#canSend / is absent until the session derives it, and then is `false` for a reader with no profile ``
- `system/fabrichat/room-message-rights.test.ts#messageRights / is absent until the session derives it, and then holds one entry per message`

The rewrite uses fixed emoji controls, typed piece handles and inline row projections. It does not expose the original helper contracts.

- `system/fabrichat/logic.test.ts#attachRequests() / adds nothing again for an event already handled at the limit`
- `` system/fabrichat/logic.test.ts#attachRequests() / allows exactly as many attachments as `max` ``
- `system/fabrichat/logic.test.ts#attachRequests() / leaves out a request an earlier run of the event made`
- `system/fabrichat/logic.test.ts#attachRequests() / names each file's request by the event's key and its place`
- `` system/fabrichat/logic.test.ts#attachRequests() / throws when the requests it adds would pass `max` ``
- `` system/fabrichat/logic.test.ts#isSingleEmoji() / returns `false` for a non-string ``
- `` system/fabrichat/logic.test.ts#isSingleEmoji() / returns `false` for text ``
- `` system/fabrichat/logic.test.ts#isSingleEmoji() / returns `false` for the empty string ``
- `` system/fabrichat/logic.test.ts#isSingleEmoji() / returns `false` for two emoji ``
- `` system/fabrichat/logic.test.ts#isSingleEmoji() / returns `true` for a ZWJ sequence ``
- `` system/fabrichat/logic.test.ts#isSingleEmoji() / returns `true` for an emoji with a skin-tone modifier ``
- `` system/fabrichat/logic.test.ts#isSingleEmoji() / returns `true` for one emoji ``
- `system/fabrichat/logic.test.ts#threadExcerpt() / returns a first word longer than the length cut within it`
- `system/fabrichat/logic.test.ts#threadExcerpt() / returns a word that ends right at the cut whole`
- `system/fabrichat/logic.test.ts#threadExcerpt() / returns each run of whitespace as one space, and none at either end`
- `system/fabrichat/logic.test.ts#threadExcerpt() / returns longer text cut after its last whole word, with an ellipsis`
- `system/fabrichat/logic.test.ts#threadExcerpt() / returns longer text cut before a word the cut falls within`
- `system/fabrichat/logic.test.ts#threadExcerpt() / returns no code point split by the cut`
- `system/fabrichat/logic.test.ts#threadExcerpt() / returns text within the length as it stands`
- `system/fabrichat/logic.test.ts#views / gives each thread's newest reply time, whatever the list's order`
- `system/fabrichat/logic.test.ts#views / places each message in the main conversation, in a thread, or both`
- `system/fabrichat/logic.test.ts#windowCount() / returns 0 for a count that is negative, not finite, or not a number`
- `system/fabrichat/logic.test.ts#windowCount() / returns the count requested, rounded down, up to the most`
- `system/fabrichat/logic.test.ts#windowSlice() / returns the oldest messages of a view for a window at its start`

The room uses one home profile per principal and fixed moderation by room kind. It lacks profile switching, shared profiles, participant chips and cross-space message references.

- `system/fabrichat/actor-ownership.test.tsx`
- `system/fabrichat/own-messages.test.tsx`
- `system/fabrichat/owner-obliteration.test.tsx`
- `system/fabrichat/participant-chat.test.tsx`
- `system/fabrichat/participant-owner.test.tsx`
- `system/fabrichat/profile-setup.test.tsx`
- `system/fabrichat/profile-unavailable.test.tsx`
- `system/fabrichat/reaction-controls.test.tsx`
- `system/fabrichat/reaction-ownership.test.tsx`

The room has no activity feed or message deep links. Its renderer mounts conditional elements directly, without the original static hidden properties.

- `system/fabrichat/activity.test.tsx`
- `system/fabrichat/display.test.tsx`
- `system/fabrichat/message-links.test.tsx`

## Home

Profile creation runs in a separate space. Registration and default selection persist across Home sessions in the callback tests. Those tests cannot reproduce a browser reload during profile creation.

- `integration/home-profile-reload-durability.test.ts#a profile created before a reload survives the reload`
- `integration/home-profile-reload-durability.test.ts#the most recent of several rapid creates survives a following reload`
- `integration/home-rehydration-churn.test.ts#a profile created in the post-reload window is durable`

Home delegates profile creation to the shell. The Profile tab has no name field to submit with Enter.

- `integration/home-profile.test.ts#creates a profile by pressing Enter in the field (keyboard submit)`

Home registers references to profile spaces. It has no host schema upgrade, pre-Home wish or cell rehydration instrumentation.

- `integration/home-interface-schemas.test.ts#keeps authored observation fields, requiredness and literal choices in the host projections`
- `integration/home-interface-upgrade.test.ts#description + suffix`
- `integration/home-rehydration-churn.test.ts#reloading a populated home re-commits nothing already-durable`
- `integration/profile-before-home.test.ts#creates a profile through a wish before Home exists, after which Home opens and lists it`

The local directory has no private inbox protocol, revision-checked command receipts, remote room lifecycle or concurrent catalog synchronization.

- `integration/home-private-inbox.test.ts#gives a Home shown without its header menu a private inbox, and points its profile at it`
- `` integration/home-shared-space-catalog.test.ts#`advances revisions exactly and refuses unsupported counters with serving ${serving}` ``
- `` integration/home-shared-space-catalog.test.ts#`distinguishes an unfinished catalog read from a synchronized empty catalog with serving ${serving}` ``
- `` integration/home-shared-space-catalog.test.ts#`keeps offer identities and explicit choices immutable with serving ${serving}` ``
- `` integration/home-shared-space-catalog.test.ts#`preserves concurrent registrations and refuses competing choices with serving ${serving}` ``
- `` integration/home-shared-space-catalog.test.ts#`records a space the memory server refuses as deleted, and leaves a live one and a deleted one as they are with serving ${serving}` ``
- `` integration/home-shared-space-catalog.test.ts#`refuses Home replacement without resetting its catalog or navigation with serving ${serving}` ``
- `` integration/home-shared-space-catalog.test.ts#`refuses malformed stored fields and scalar roots with serving ${serving}` ``
- `` integration/home-shared-space-catalog.test.ts#`refuses to join or accept a deleted room, and leaves its entry as it is, with serving ${serving}` ``
- `` integration/home-shared-space-catalog.test.ts#`rejects malformed optional fields in a linked event payload with serving ${serving}` ``
- `` integration/home-shared-space-catalog.test.ts#`rejects malformed registration values with serving ${serving}` ``
- `` integration/home-shared-space-catalog.test.ts#`removes only an entry no receipt names, at its observed revision, with serving ${serving}` ``
- `` integration/home-shared-space-catalog.test.ts#`replaces a deleted direct room on the next \`openDirect\` and keeps the deleted one under \`deletedRooms\` with serving ${serving}` ``
- `` integration/home-shared-space-catalog.test.ts#`retains constructor state across new Home source and a fresh replica with serving ${serving}` ``
- `` integration/home-shared-space-catalog.test.ts#`retains extensions and future states with serving ${serving}` ``
- `` integration/home-shared-space-catalog.test.ts#`retires a profile whose space is deleted, the one \`#profile\` returns, and keeps it retired with serving ${serving}` ``
- `` integration/home-shared-space-catalog.test.ts#`returns durable operation receipts separately from current membership with serving ${serving}` ``
- `` integration/home-shared-space-catalog.test.ts#`settles ${scenario} against withheld peer writes with client execution` ``
- `` integration/home-shared-space-catalog.test.ts#`takes a room the memory server merely refuses for no deleted room, with serving ${serving}` ``
- `` integration/home-shared-space-catalog.test.ts#`writes shared records through command bindings without reading Home's private collection with serving ${serving}` ``
- `integration/home-shared-space-catalog.test.ts#answers a retitle's outcome and keeps the entry's revision`
- `integration/home-shared-space-catalog.test.ts#appends no event to Home when every profile points at the inbox Home holds`
- `integration/home-shared-space-catalog.test.ts#confirms a held serving registration only after its wave commits`
- `integration/home-shared-space-catalog.test.ts#holds the same number of serving nodes for one entry and for three while its tab is hidden`
- `integration/home-shared-space-catalog.test.ts#keeps an old revision stale when an invocation ID is admitted again`
- `integration/home-shared-space-catalog.test.ts#keeps the counterpart of a forgotten direct room the manager held only through the catalog`
- `integration/home-shared-space-catalog.test.ts#refuses a choice based on an optimistic transition that loses to a peer`
- `integration/home-shared-space-catalog.test.ts#refuses a malformed retitle and leaves the title`
- `` integration/home-shared-space-catalog.test.ts#with a `PersonalSpace` stamp on catalog storage / `creates a group from a session brought up before or after the stamp with serving ${serving}` ``
- `` integration/home-shared-space-catalog.test.ts#with a `PersonalSpace` stamp on catalog storage / `starts a first direct chat with serving ${serving}` ``

## Lunch Poll

The row poll has no art generator or synchronization worker.

- `apps/lunch-poll/art-sync.test.tsx`
- `apps/lunch-poll/generated-art.test.tsx`

The row poll groups votes by UTC day. Local rollover and historical lunch statistics are separate behaviors.

- `apps/lunch-poll/day-rollover.test.tsx`
- `apps/lunch-poll/lunch-stats.test.tsx`

The row engine indexes principal references directly. The cell identity index, read accounting, burst retries and diagnostic probes are specific to the cell runtime.

- `apps/lunch-poll/read-cost.test.tsx`
- `apps/lunch-poll/voter-index.test.ts#compares every member for a subject whose key names none`
- `apps/lunch-poll/voter-index.test.ts#compares only the members the subject's key names`
- `apps/lunch-poll/voter-index.test.ts#keeps apart two members that share a key but are not the same`
- `apps/lunch-poll/voter-index.test.ts#keys no member until the first lookup`
- `` apps/lunch-poll/voter-index.test.ts#returns `undefined` for a subject no member is the same as ``
- `apps/lunch-poll/voter-index.test.ts#returns a member for a subject the index cannot key`
- `apps/lunch-poll/voter-index.test.ts#returns a member outside the bucket the subject's key names`
- `apps/lunch-poll/voter-index.test.ts#returns a member the index cannot key`
- `apps/lunch-poll/voter-index.test.ts#returns a member whose key differs from the subject's`
- `apps/lunch-poll/voter-index.test.ts#returns the member the subject's key names`
- `integration/lunch-poll-diagnose.test.ts#compactActionSite / names a builtin by the builtin it is`
- `integration/lunch-poll-diagnose.test.ts#compactActionSite / names the authored site a handler id ends in`
- `integration/lunch-poll-diagnose.test.ts#compactActionSite / names the file, line and column of an authored site`
- `integration/lunch-poll-diagnose.test.ts#compactActionSite / names the result sink for a sink on the result`
- `integration/lunch-poll-diagnose.test.ts#compactActionSite / names the symbol of an action with no authored site`
- `integration/lunch-poll-diagnose.test.ts#measures a poll two voters joined, filled, and voted in`
- `integration/lunch-poll-diagnose.test.ts#refuses a case with more voters than users before opening a harness`
- `integration/lunch-poll-diagnose.test.ts#selects the production-size preset while honoring explicit overrides`
- `integration/lunch-poll-diagnose.test.ts#voterIdentity / names a voter by the link that reaches their profile`
- `integration/lunch-poll-diagnose.test.ts#voterIdentity / names a voter by the name on their resolved profile`
- `integration/lunch-poll-diagnose.test.ts#voterIdentity / names no voter for a vote that has none`
- `integration/lunch-poll-diagnose.test.ts#voterIdentity / refuses a voter it cannot name`
- `integration/lunch-poll-diagnose.test.ts#voterIdentity / tells two links apart by the scope they are stored under`
- `integration/lunch-poll-diagnose.test.ts#voterIdentity / tells two links apart when a path segment holds a separator`
- `integration/lunch-poll-keyed-votes.test.ts#keeps a lunch-time burst from becoming a retry storm`
- `integration/lunch-poll-keyed-votes.test.ts#stores a cast vote where another session reaches it by key`

## Topics

The picker excludes the selected topic. Both mention handlers refuse a self-mention before recording an edge.

- `integration/topic-board-child-contract.test.ts#records a self-mention without earning the topic an inbound edge`

There is no legacy author or state-version importer on the interactive board.

- `apps/topics/author-migration-multi-user.test.tsx`
- `apps/topics/author-migration.test.tsx`
- `apps/topics/state-version.test.tsx`
- `` integration/topic-author-migration.test.ts#`keeps the legacy placeholder ${JSON.stringify(placeholder)} unattributed` ``
- `` integration/topic-author-migration.test.ts#`saves a title while an unresolved ${field} leaves migration incomplete` ``
- `` integration/topic-author-migration.test.ts#`upgrades without a stored creator name and with ${comments.length} comments` ``
- `` integration/topic-author-migration.test.ts#`waits for a linked ${field} name before completing any author writes` ``
- `` integration/topic-author-migration.test.ts#activity-scalars step / `waits for a linked ${field} while a verb saves, then keeps both values` ``
- `` integration/topic-author-migration.test.ts#activity-scalars step / `waits for an unresolved whole ${field} array while a verb saves, then keeps both values` ``
- `integration/topic-author-migration.test.ts#fills explicitly undefined structured authors`
- `integration/topic-author-migration.test.ts#fills partial structured authors without replacing their other fields`
- `integration/topic-author-migration.test.ts#keeps the author step pending while a title handler saves over an unresolved comments array`
- `integration/topic-author-migration.test.ts#leaves completion and author fields untouched until a linked comment arrives`
- `integration/topic-author-migration.test.ts#preserves comment links and completion after reopening from stored source`
- `integration/topic-author-migration.test.ts#preserves non-string legacy values without manufacturing authors`
- `integration/topic-author-migration.test.ts#upgrades version zero to the current version without any result read`
- `integration/topic-author-migration.test.ts#waits for an unresolved whole comments array before completing any author writes`

The board links topics directly. It has no disconnected child board or prose editor that resolves embedded references.

- `apps/topics/backlinks-error.test.tsx`
- `apps/topics/topic.test.tsx`

The board has no cell collection read budget to measure.

- `apps/topics/collection-budget.test.tsx`

Seed generation and linked fixture sessions belong to the original board driver.

- `integration/topic-board-fixture.test.ts#crossrefTargets / returns as many citations as were asked for`
- `integration/topic-board-fixture.test.ts#crossrefTargets / returns citations for every topic inside the citing window`
- `integration/topic-board-fixture.test.ts#crossrefTargets / returns citations for the newest topic, which the board lists first`
- `integration/topic-board-fixture.test.ts#crossrefTargets / returns distinct targets`
- `integration/topic-board-fixture.test.ts#crossrefTargets / returns every earlier topic when asked for more than exist`
- `integration/topic-board-fixture.test.ts#crossrefTargets / returns nothing for a topic older than the citing window`
- `integration/topic-board-fixture.test.ts#crossrefTargets / returns nothing for the first topic, which has nothing to cite`
- `integration/topic-board-fixture.test.ts#crossrefTargets / returns nothing when no topic is asked to cite`
- `integration/topic-board-fixture.test.ts#crossrefTargets / returns only earlier topics`
- `integration/topic-board-fixture.test.ts#crossrefTargets / spreads citations across everything earlier`
- `integration/topic-board-fixture.test.ts#topicTitle / orders titles by index under a plain string sort`
- `integration/topic-board-fixture.test.ts#topicTitle / returns a distinct title for each of the first thousand indices`
- `integration/topic-board-fixture.test.ts#topicTitle / returns a title carrying the index, zero-padded to four digits`
- `` integration/topic-board-seed.test.ts#`persists the same topics and citation targets with ${demand} demand` ``
- `integration/topic-board-session.test.ts#instance members / openTopic() / opens the newest seeded topic when a topic without citations is listed first`

This headless board selects topics in place. Shell link navigation, worker telemetry and browser timings require the original browser driver.

- `integration/topic-create-onscreen.test.ts#times one more topic on a rendered board against an unrendered one`
- `integration/topics-browser-measurement.test.ts#measureTopicsReads() / attributes the runs of an operation that does run, under the same declaration, or refuses the sample where a served page runs no lift`
- `integration/topics-browser-measurement.test.ts#measureTopicsReads() / counts a run carrying no source location apart, and waives it only when declared, or refuses the declared sample too where a served page runs no lift`
- `integration/topics-browser-measurement.test.ts#measureTopicsReads() / returns a run with reads of each named lift, attributed to its own implementation, over opening a topic and returning to the board, or refuses the sample where a served page runs no lift`
- `integration/topics-browser-measurement.test.ts#measureTopicsReads() / returns a sample recording no authored runs for an operation declared to run nothing, or refuses the sample where a served page runs no lift, whatever the declaration`
- `integration/topics-browser-measurement.test.ts#measureTopicsReads() / throws for a run whose source location cannot be parsed, even under the declaration`
- `integration/topics-browser-measurement.test.ts#measureTopicsReads() / throws for an operation that demands nothing`
- `integration/topics-browser-measurement.test.ts#measureTopicsReads() / throws naming pattern coverage for a page whose worker collects it`
- `integration/topics-browser-measurement.test.ts#measureTopicsReads() / throws the operation's own error and leaves no sample in the page`
- `integration/topics-browser-measurement.test.ts#measureTopicsReads() / throws when the runtime client is replaced during the operation, after turning telemetry and read accounting off on the client it enabled them on`
- `integration/topics-browser-measurement.test.ts#timeTopicsOperation() / returns a sample with accounting turned off, delivering no run marker to telemetry a caller left on`
- `integration/topics-browser-measurement.test.ts#timeTopicsOperation() / returns a zero-run sample only when the operation declares it may run nothing`
- `integration/topics-browser-measurement.test.ts#timeTopicsOperation() / throws the operation's own error, ends the interval, and leaves no sample in the page`
- `integration/topics-browser-measurement.test.ts#timeTopicsOperation() / throws when the runtime client is replaced during the operation`
- `integration/topics-navigation-helpers.test.ts#clickCardOpenLink() / clicks the Open link on the card showing the title, asking no other card's link`
- `integration/topics-navigation-helpers.test.ts#clickCellLink() / asks a labelled link that has resolved nothing to resolve, then clicks it`
- `integration/topics-navigation-helpers.test.ts#clickCellLink() / asks no other labelled link to resolve, through the click and its revalidation`
- `integration/topics-navigation-helpers.test.ts#clickCellLink() / asks only the first of several links with the same label to resolve`
- `integration/topics-navigation-helpers.test.ts#clickCellLink() / clicks the chosen link once revalidation has asked a newly shown link with its label`
- `integration/topics-navigation-helpers.test.ts#clickCellLink() / clicks the labelled link that replaced the chosen one once the replacement's resolution lands`
- `integration/topics-navigation-helpers.test.ts#clickCellLink() / does not take a navigation to the same piece in another space for the click's`
- `integration/topics-navigation-helpers.test.ts#clickCellLink() / fails within the wait's bound, naming the link, when the click's lookup never settles`
- `integration/topics-navigation-helpers.test.ts#clickCellLink() / keeps a replacement in the resolved space and scope`
- `integration/topics-navigation-helpers.test.ts#clickCellLink() / passes over a link whose resolution found nothing, to the next match`
- `integration/topics-navigation-helpers.test.ts#clickCellLink() / reports the clicked link's navigation when another link's finishes after the click`
- `integration/topics-navigation-helpers.test.ts#clickCellLink() / reports the navigation its click made, not one dispatched before it`
- `integration/topics-navigation-helpers.test.ts#clickCellLink() / reports what the click opened when the link moves after it was chosen`
- `integration/topics-navigation-helpers.test.ts#clickCellLink() / resolves again a link whose first resolution was superseded by a new source`
- `integration/topics-navigation-helpers.test.ts#clickCellLink() / returns the destination resolved for this click, not one an earlier interaction left`
- `integration/topics-navigation-helpers.test.ts#clickCellLink() / revalidates after a surviving link's box settles`

