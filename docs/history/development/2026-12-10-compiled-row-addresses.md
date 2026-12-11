---
status: historical
created: 2026-12-10
archived: 2026-12-10
reason: "Record the populated store upgrade, address scoping and decisions about removing Lunch Poll options."
---

# Opening the populated board by its Fabric address

A topic already had a stable number. The first compiled UI selected the detail
inside the board, so a copied address could omit the selection. The shell
already understood space, collection and member paths. Moving the address
grammar to a base package let the compiled browser use the shell parser without
loading its runner. The runner retained its existing imports for callers. CLI
and FUSE shared the workload slug codec with the browser.

On the single-space host, `/default/top/2884` opened a standalone discussion.
The same number in two named spaces selected different rows. Opening an
installed Checklist by its slug also worked. Home's personal room links needed
a second correction. Applying the workload's hexadecimal encoding to an
already encoded room key exceeded the grammar's 80-character member limit.
The room codec kept the existing identifier payload in one segment. Chromium
followed the link, reloaded the room and checked denial from a second actor.
The ordinary scoped API resolved membership. Hash links and the directory's
existing `/spaces/<name>/` entry point stayed usable.

The original Lunch host could remove an option and delete other participants'
ballots for it. On the compiled host each ballot belonged to the person who
cast it. The host removed the option, and a checked lookup filtered its ballots
out of rankings, counts and personal marks. The lookup ran before the window
limit. The engine rejected new casts on the removed key. Native tests checked
the underlying issuer rows, retry of a previously admitted cast and restart.
Three Chromium users exercised cancel and confirm. Reset and calendar-day
changes were separate from this rollout.

Before promotion, the upgrade ran against a copy of the interactive database.
The Topics presentation advanced without changing its plan digest. Lunch
advanced from revision four to five. Both reported zero rewritten rows.
Checks compared the contents of sessions, rows, receipts, board archive,
shared rooms and membership. At the switch these included 16 sessions,
4,246 rows, 17 receipts and 4,222 archive entries. The operator retained an
offline backup of the database and restore journal. Over tailnet HTTPS a fresh
browser opened topic 2884, returned to 50 cards on the board, and loaded Lunch
Poll's authoritative view.

The previous pull request check had failed in the JavaScript comparison. Its
fixture omitted the host-claim relation that the compiled Lunch source read.
The comparison now checks that its independent authority declarations cover
every compiled relation. It also exercises timed Topics edits and retractions,
peer denial and host option removal against plain JavaScript, native and Wasm.
Production role grants, arbitrary navigation to opaque piece IDs and a
deployment-owner cutover decision remained open.
