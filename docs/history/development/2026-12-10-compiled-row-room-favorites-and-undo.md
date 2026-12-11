---
status: historical
created: 2026-12-10
archived: 2026-12-10
reason: "Record room identity and visibility, warm navigation behavior and the limits of the first host undo operation."
---

# Keeping a room favorite and undoing a check

The original Home let its owner keep favorites. The fork admitted General and
personal rooms for which Home already held an authorized link. The favorite
key included the actor and stable room ID. Two rooms called Design could be
distinguished, a second add produced one favorite, and renaming a room changed
its displayed title in another tab. An attempted selection of another user's
private room failed. Reload and a stopped upgrade from the previous version
preserved the personal rooms and the earlier receipts. Arbitrary piece
favorites, discovery tags and membership-managed rooms remained open.

In a named space the shell supplied a base URL for scoped API requests. A
fragment-only Home tab link could therefore take the user back to the hash
shell. The fork built Home tab links on the current named path, and treated
ordinary clicks as history changes. Chromium verified that opening Favorites
and going Back issued no new first-frame or document request in a named
space and in single-store mode.

A Topics board card already contained its title and excerpt. A mention or
backlink could also name a topic outside the current 50 cards. The client
used that title while its keyed request fetched the discussion. It held
back editing and commenting controls pending the response. A Chromium test
stalled that request over a 55-topic board. The target heading appeared before
the response, with no previous discussion or comment control displayed. An
unknown or unavailable target continued to show the server's error.

The first implementation of Checklist undo used an event name that an
independent author could also choose. The replacement used a distinct host
endpoint, queue entry and receipt namespace. The caller needed current write
access and their own original successful check on the exact public fixture.
The row history prevented reversal after a later writer had changed it, even
if it again held the same value. A retry returned the stored result without
reapplying the reversal. A separate authored program exercised its own
similarly named verb and normal batching.

The history guard covered 257 recent Checklist batches and required a
single-event original batch. Activity in another workload left the window
unchanged. The host had no general undo capability descriptor for an authored
button. The browser therefore had no undo control. Labeled undo, redo and
branch merge remained open.
