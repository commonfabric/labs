# Rehearsing a carry map

The transition client reads a copy of a memory-v2 space through the state
inspector. It can inspect a map offline or submit its candidates to a fresh
local compiled host. Prepare the copy with the
[space clone rehearsal procedure](../../docs/development/space-clone-rehearsal.md).

A map identifies the source space and the source pattern's identity, symbol and
argument schema reference. The `topic` map sends the original title and body to
Topics' ordinary `file` verb. The `chatMessage` map sends an independent message
body to FabriChat's ordinary `send` verb. The source piece must expose its
membership and its input must carry the selected fields under explicit public
declarations. Other labels, links, scopes and pattern identities are omitted and
reported. The host issues fresh row identities under the transition session.
Other source fields are listed as omissions.

For example, this map selects the pinned November Topics vintage. Its matching
pieces lack an explicit public membership declaration.

```json
{
  "space": "topic-rehearsal",
  "maps": [{
    "kind": "topic",
    "identity": "zgpWHkY-hYRivsCnqOr_8_LexGM1mczkcTXmwBKvbiE",
    "symbol": "default",
    "argumentSchema": "cid:fid1:R3cI7t2_Pr0zbleaMVLTcOyqJXPIw7sP3ECTQVp8lbA"
  }]
}
```

From the checkout root, inspect the copy and then apply eligible rows to a
dedicated loopback server. The destination view must start empty. The rehearsal
requires exclusive use of that destination during application. Keep the state
directory private. It holds the transition cookie and the retry keys needed to
resume the same run. Keep offline reports with the source copies.

```sh
deno run --frozen --allow-read --allow-ffi --allow-env runtime/transition/rehearse.ts inspect copy.sqlite map.json > inspection.json
deno run --frozen --allow-read --allow-ffi --allow-env --allow-write=state --allow-net=127.0.0.1 runtime/transition/rehearse.ts apply copy.sqlite map.json http://127.0.0.1:17367/api/ state > rehearsal.json
```

The client records the key for each attempted event before sending it. It
compares visible fields returned by the destination for the transition session
and a reader to the fields read from the source copy. It reports differences,
including values normalized by an ordinary verb. A failed connection can be
retried with the same state directory. A different source candidate set or
destination needs a new rehearsal.

The [protocol rehearsal](test/rehearsal.py) builds a database using the original
memory engine, reads the expected value through that engine, and checks two
applications to a fresh compiled host. Production carry choices, deployment
admission, and comparison through the original application for each authorized
member remain owner and implementation gates.

For an isolated staging run, start the single-space host with a private HTTP
socket. The port in its logical origin supplies the host header and cookie name.
Only clients with access to the socket directory can enter the ordinary session
and event protocol. The host opens no TCP listener in this mode.

```sh
commonfabric-row-server staged.sqlite 17367 --private-http-dir "$private_dir"
```

Pass the socket path as the last argument of `rehearse.ts apply`. Deno requires
network permission for the logical loopback origin and the absolute Unix socket
path (`--allow-net=127.0.0.1,unix:/absolute/private/api.sock`). The progress
file binds its retries to both. The [cutover rehearsal](test/cutover.py) takes a
copy after the original fixture writer closes, verifies the comparison in the
isolated host, and exercises both decisions. Declining discards the staged
database and makes a new commit through the original engine. Accepting reopens
the staged database on TCP while the original file stays byte-identical.

## Start a local Topics board from a captured snapshot

The public snapshot importer creates a new owner-only directory. It checks every
topic's classification and original number, initializes the compiled Topics
plan, loads its baseline and rebuilds the native text index. Existing
directories are refused. Set `CF_ROW_CATALOG` before running the importer to
select a startup catalog outside the build tree. By default, every comment and
link must have its own public classification. The December 9 capture records
classification only on the enclosing topic. For that format, the explicit option
below applies each topic’s classification to its unlabeled children. An explicit
nonpublic child is always refused.

```sh
python3 runtime/transition/import-topics-snapshot.py "$HOME/cf-snapshots/topics-board-snapshot.json" ./topics-parity --inherit-topic-classification --server runtime/core/target/release/commonfabric-row-server
CF_ROW_CATALOG=./topics-parity/catalog.json runtime/core/target/release/commonfabric-row-server ./topics-parity/topics.sqlite 17364
```

Open the board, search for an older title and open its card to read the archived
discussion. The initial window shows up to 50 topics. The activity-aware plan
orders them by recent activity. Archived topics keep their original numbers,
titles, bodies, author display names and timestamps. Visible comments and links
exclude removed entries. Captured mentions and their backlinks navigate within
this copy. Writers can post new comments on the activity-aware plan. New topics
use the next number and the local writer's ordinary authority. Archived
authorship grants no local write permission. The original file remains the
record for removed entries, source principals and editing history. The import
report contains counts and a digest of the input. This tool does not perform a
production space migration.
