# Run the compiled row workloads

From the checkout root, start the Rust server with a persistent SQLite path. The
launcher uses the workspace's pinned Rust toolchain and builds both the native
executable and the browser WebAssembly module.

```sh
./runtime/core/server/run-local.sh ../run-10481/compiled/interactive.sqlite 17363
```

Open [Lunch Poll](http://127.0.0.1:17363/#lunch_poll). Enter a name, choose
**Join**, and select **Like**, **Neutral**, or **Rule out** beside an option.
Selecting the same mark again clears it. Scores and the order update in other
open browsers. Use a separate browser profile to try a second voter.

- **FabriChat** opens General. Send a message and reply to a root message.
- **Home** lets you edit your profile or create a personal room. Open it to
  switch to that room's conversation.
- **Topics** lets you file a numbered topic and reference another topic from one
  you authored. The board shows the reverse link.

The server listens on loopback. Local browser profiles receive writer sessions.
The port-specific cookie identifies the actor, including after a process
restart. Restart on the same port with the same database to reopen the data.
Each space records its plan digest. If you change its plan, use a different
trial database or implement a migration for that space.

The server compiles the four hand-authored plans on startup. A single writer
drains up to 128 queued events at once. It batches consecutive events for the
same space in one SQLite transaction. An idle writer starts the first event
immediately. The input queue holds up to 1,024 events. If it is full, the server
returns HTTP 503 and the browser can retry the same event ID.

The transaction stores changed rows, new replay receipts, and one batch record
containing the ordered ingress identifiers and the prior value of each touched
row. A replay alone adds no record. Fixture rows form the baseline when a space
first opens. The batch log starts when the table is installed in a database.
Subscriptions observe changes after the batch commits. Opening an existing
database preserves its sessions, spaces, and receipts.

Lunch Poll installs the same plan in a browser worker. The worker predicts a
vote from the local public rows and the server reconciles it. All four workloads
receive a snapshot on subscription and then changes scoped to that view. The
[fixture notes](../workloads/README.md) describe the local session model and
per-workload scope.

To check the built server against a fresh database, run this from the checkout
root. The test starts and stops its own listeners.

```sh
python3 -B runtime/core/server/tests/http_acceptance.py
python3 -B runtime/core/server/tests/lunch_poll_generated.py
python3 -B runtime/core/server/tests/view_subscription.py
```

The [browser test](../../row-client/README.md) drives all four workloads from
three independent browser sessions.

## View subscriptions

A browser opens `GET /api/subscribe?workload=lunch_poll` for the poll. For a
personal chat room it opens
`GET /api/subscribe?workload=fabrichat&instance=<room-id>` with the local
session that owns the room. The first SSE message has kind `snapshot` with a
revision, a view, and optional prediction input. Later messages have kind
`delta` with a base revision, resulting revision, and changes. String path
elements name object keys. Numbers address array elements. A change sets a
value, removes an object key, or splices an array. Appending a message sends the
new row. The browser applies changes to its confirmed state at the stated base.
Reconnecting obtains a new authorized snapshot.

The writer signals subscribers to the changed space after commit. A subscriber
reads its authorized view, compares it with its previous output, and releases a
change on a 16 ms frame clock. Slow subscribers can skip intermediate revisions
and receive the change from their last delivered state. An unchanged projection
emits no message. Each subscription receives its own projection and can reuse
the shared fields described below. The older `/api/changes` endpoint serves
clients that refresh on a change notice.

## Sharing a read at one revision

For a shared workspace whose plan exposes every table to admitted readers, the
host keeps one prepared read at its current committed revision. The compiled
plan identifies top-level fields independent of the actor and request. For Lunch
Poll these include the tally and ranking. Each actor separately evaluates their
own marks. The engine binds the prepared snapshot to one plan and role. Home,
personal chat instances, and plans with restricted row reads follow the
per-actor read path. A changed commit drops the old shared read. A replay or
no-op retains it. Reopening the store clears all prepared reads.

## Event identities and backups

The browser sends a UUID retry key. The server matches it within the workload,
instance, principal and verb. A retry with the same arguments returns its saved
outcome, including a refusal. Changed arguments for the same key return 409. The
host assigns a 64-bit ingress number to a new admitted event. Chat message and
Home room creation use a host-minted identity. Saved links to earlier UUID rooms
still open. The migration retains earlier receipts and the actor and retry-key
pairs in earlier batch logs.

The host owns one database and an adjacent writer lock. It reserves ingress
numbers in blocks of 4,096, first in the database and then in its append-only
`.restore.sqlite` journal. A restart skips unused numbers. Keep the journal at
the database's original path across restores. Each successful restore raises the
store generation. The current fixtures use this journal for ingress
reservations. Deployments with external effects or revocable grants also need
their attempt and authority records to survive a restore.

Take a snapshot while the host runs. To restore it, stop this host and use the
same database and its current journal. The restore replaces the target's rows
and sessions with those in the snapshot.

```sh
python3 runtime/core/server/backup.py backup rows.sqlite snapshot.sqlite
python3 runtime/core/server/backup.py restore snapshot.sqlite rows.sqlite
```
