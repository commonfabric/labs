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

- **FabriChat** opens General. Send a message and reply to a root message. Open
  **Shared rooms** to create a room or find rooms you can open. A room owner can
  enter another local session's member address to add them and can remove them
  later.
- **Home** lets you edit your profile or create a personal room. Open it to
  switch to that room's conversation.
- **Topics** lets you file a numbered topic and reference another topic from one
  you authored. The board shows the reverse link.

The server listens on loopback. A new local browser profile receives a writer
session by default. To open a read-only fixture session, start with a fresh
profile and open the server URL with `?role=reader` before its workload hash. A
previously assigned cookie keeps its role. Readers receive authorized views,
including public updates, without mutation controls or prediction inputs. These
local roles do not provision production space grants. Shared-room membership is
local to this database. Members see their own directory entries and can send
only with a writer session. Each room owner sees its roster. Restoring a backup
invalidates shared-room member grants. Owners can add members again from the
restored room directory. The port-specific cookie identifies the actor,
including after a process restart. Restart on the same port with the same
database to reopen the data. Each space records its plan digest. If you change
its plan, use a different trial database or implement a migration for that
space.

The build packages the four
[authored row workloads](../../../row-patterns/README.md) in a separate JSON
catalog. Run the executable with `--catalog-path` to print the selected file.
Set `CF_ROW_CATALOG` to an independent catalog before starting the same
executable, or give it a file containing `[]` to start with an empty workspace.
Each entry carries the source, verified plan, display descriptor and startup
partition policy. A changed or missing persisted partition policy is refused on
reopen. The private operator socket can add a pattern after startup.

Open **Implementation status** in the workspace sidebar for the fork's milestone
tracker. The `/implementation` page reads the maintained HTML on each request,
so refreshing it shows the latest user stories, evidence and outstanding gates.

For shared views that read verified actor-keyed rows, a new turn changing only
the writer's actor-keyed view rows advances that writer's visible revision. Peer
snapshots, keyed collection reads, and the next peer delta's revision do not
reveal that turn. The SQLite history, space revision, and previously stored
exact retry responses retain their original positions. Shared watch wakeups
still coalesce at the room level. Plans with prediction, timed views, or a
separate specialized revision domain keep their existing position rules.

## Upgrade a retired screen

A release catalog entry can declare a `displayFloor` with the verified
field-lock lineage and minimum revision. If the selected or restored artifact is
below that revision, screen requests return 409 with an upgrade message. The
source and durable data remain available to their usual callers, and the host
can still open the artifact for an offline upgrade.

On a disposable copy, stop the service and run the verified successor through
the ordinary workload upgrade command. Use the catalog that identifies the
active predecessor if the database has no recorded cutover and the successor has
the same executable digest.

```sh
CF_ROW_CATALOG="$predecessor_catalog" "$candidate_binary" \
  --upgrade-workload "$database" "$workload" "$successor_artifact"
```

Reopen with the successor release. The catalog's floor also applies to stored
cutovers and retained predecessor plans. The successor's display is verified
against its plan and locked lineage. The existing upgrade rules continue to
check verbs, layout changes, and authority.

## Read a public record by key

An authored pattern can declare `publicRecordLookup(window, fields)` for a
bounded keyed window over a public relation. Its verified artifact enables
`GET /api/record?workload=<id>&key=<row-key>` for signed-in readers and writers.
The exact key may identify a row outside the visible window. The response
includes the key and up to eight scalar fields from that window's projection.
The declaration neither enables room scopes nor exposes issuer metadata.

Topics uses the checked lookup for the public fields of its selected discussion.
Its compatibility route still includes archive and discussion data with the
usual viewer-specific edit controls.

## Carry undated issuer rows into a civil period

A stopped workload upgrade can include a `periodCarry` declaration in the
successor artifact's display metadata. Name the executable `from` and `to`
digests, `source` and `target` relations, the text `identity` field, and the
target's integer `day` and `round` fields. An optional `referencedRelation`
filters out absent targets. An optional `enumField` has a corresponding
`allowed` list of permitted legacy values.

The checked source relation and its issuer remain unchanged. The target must be
a new, empty public issuer relation with exactly the existing payload and the
two added fields. The host uses one observed civil day and round zero. The day
marks the initial display period. Existing rows keep their source keys, issuer,
and prior receipts. The ordinary stopped upgrade rules still apply, and the
carry requires one unlabeled public scope.

The store records which rows came from the predecessor. An authorized event that
writes or deletes that same scoped row marks its carry evidence as superseded in
the same transaction. The retained Lunch Poll migration uses the shared recipe
and keeps its original provenance table readable.

## Open a checked item route

`publicItemRoute("key")` enables local selection over the same pattern's checked
`publicRecordLookup`. An authored list can mark links with `data-item-key` and
its container with `data-item-list`. The browser encodes keys for navigation and
reads the selected item through the authenticated item endpoint and its
subscription. Navigation, an offline transition, or a principal change clears
the previous item before it can render again.

An operator can assign a numeric collection a short path with the startup
catalog's `numericItemPath`. The Topics catalog uses `top`, so existing
`/default/top/2884` links open the same discussion. A Trail Register can use
`mile` for `/default/mile/13`. Both resolve through the selected workload's
verified record projection. On direct entry, the browser requests the record
with the board's first frame. Its session, workload, descriptor and row key must
match before the browser can display it.

Pass `{ ownership: "issuer" }` as the third argument to `publicRecordLookup` to
display authorship and edit affordances for an issuer-owned public record. The
selected response includes the relative authorship label and edit flag without
returning the issuer principal. Captured records omit these fields. Event
authority still comes from the checked handler and row policy. Stores with
contextual-flow metadata refuse the ownership projection.

The same argument may name an `activity` projection over a checked activity
window on the same relation. That named object includes the creation and
activity timestamps, visible count, and revision. If a checked edited child
window shares the object, it updates its visible count and attaches the declared
child rows.

An optional `publicItemArchive(output, fields)` projects named fields from
captured public metadata under an item output of the author's choice. The host
reads the archive by workload and exact key after checking the current public
record. A captured entry cannot make an absent row discoverable or create edit
authority. A final `"immutable"` argument protects captured records from writes
to the declared relation. Admission checks the attempted keys before dropping
redundant patches, so assigning a captured record its current value also refuses
the event. The archive is operator-provisioned by the stopped snapshot fixture,
with no mutation endpoint. Converted archives share a table keyed by workload
and row. The release catalog explicitly attaches the compatibility projection
for today's Topics discussion and links separately from its authored archive
mapping.

The four-argument declaration adds a bounded public board projection and an
explicit subset of summary fields. The board and matching public search results
attach those fields only to keys admitted by the existing view or index. The
selected item retains its separate detail projection.

A local shared pattern can declare
`publicActivityWindow(window, position,
output, clock)` for a bounded public
keyed projection. The declared Integer columns rank the current rows by clock
descending, position descending, then row key. Handlers can record the
host-admitted event time in the clock column. The host maintains one indexed
rank per workload and row and seeks only the selected window. Generic activity
overlays pause in stores with label metadata. The Topics source maintains its
admitted activity clock using this indexed ranking path.

Supply a fifth argument, `clockRelation`, to use the Integer field on a
different public writer relation keyed by the same identity. A handler can
update this clock under its own declared rules without permission to rewrite the
ranked row. Changes to either relation update the affected rank in the same
transaction. Rows without a companion sort behind rows with a clock and have no
activity timestamp. Matching checked public search results include the same
activity metadata over their admitted hits. A sixth argument can name three
Integer companion fields for the creation timestamp, visible comment count and
discussion revision. The summary preserves a missing pre-capture creation
timestamp and uses the effective activity clock for ordering.

A template backed by a declared activity window can mark buttons with
`data-activity-page="more"` or `data-activity-page="fewer"`. The host saves the
size per authenticated viewer and per installed workload. Browsers can advance a
page or reset to the starting size. Independently installed windows show up to
256 accumulated rows. The retained Topics window keeps its established paging
and viewer preferences.

### Adopting the source-authored Topics clock

New Topics boards use the source-authored clock declared in
`row-patterns/playable/topics.tsx`. Upgrade a stopped revision 29 Topics board
with a private, consistent backup of the database and its matching restore
journal:

```sh
commonfabric-row-server --upgrade-workload /absolute/path/to/space.sqlite topics
```

The upgrade validates the shipped predecessor and preserves prior event
receipts, archive bytes and activity order. The previous catalog can still serve
the pre-upgrade backup. Restoring the paired backup returns to the earlier event
horizon.

The snapshot importer uses the same migration. It prepares a new database with
the release's verified public predecessor through
`--bootstrap-retained-workload NEW_DATABASE WORKLOAD RETAINED_DIGEST`, loads the
capture, and runs the stopped upgrade before serving the new board. The
bootstrap command requires a new path with no sidecars, and uses the configured
release catalog rather than accepting an alternate artifact.

### Converting historical archive storage

Stop the owner of each database containing historical item archives and keep a
pre-conversion backup and its matching restore journal. Run the host's stopped
conversion before reopening the database:

```sh
commonfabric-row-server --migrate-item-archives /absolute/path/to/space.sqlite
```

The command takes the writer lock. One transaction preserves summary and detail
bytes, keyed by workload and row identity, and removes the historical tables.
The Topics activity index retains its captured timestamps and follows later
summary updates. A repeated conversion reports zero rows copied. For older
databases with empty historical archive tables, startup can proceed without
conversion.

A converted or newly imported archive uses format 6. Older hosts refuse to open
it. A rollback uses the pre-conversion backup and its matching restore journal
with the previous host, accounting for writes accepted since backup.

## Select related records

An authored screen can put `data-related-collection` on its first section with
the name of a verified indexed collection. Buttons with
`data-related-select={row.$key}` select the root under the current workload,
session, and room. The shell reads the root and up to 50 indexed direct
children, and checks the returned selection and principal before rendering. An
authored panel can mark its heading, first input, and close control to manage
keyboard focus. The ordinary renderer also exposes the checked result if the
pattern supplies no presentation adapter.

A dedicated scoped subscription updates the selected root even when its changes
leave the board window equal. It checks the actor, current room admission, and
installed plan before delivery. It sends the latest bounded result only when
that result changes. The stream retains a single pending frame. It allows one
root and up to 50 direct children, up to 512 KiB of primary row bodies, up to
1,024 companion rows and 512 KiB of companion bodies, and a final frame of at
most 1 MiB. An over-budget projection is unavailable. A room change, transport
loss, or revoked view clears the selection. Archived displays retain their local
selection controls.

## Edit one projected row

An authored row can bind a native button with `data-editor-toggle={row.$key}`
and render its editor with `rowEditing(row.$key)`. A normal event form marked
`data-editor-save={row.$key}` closes when the host accepts the event. Both
controls bind to the current keyed row. Each mounted list has its own identity
even when a second list renders the same row keys.

The editor is browser-local. Leaving its scope, canceling, or losing a fresh
writer view clears its draft and selection. A refused save keeps the draft. The
form still uses ordinary host admission and row-write checks.

## Derive display values from an authorized view

An authored template can compare an opaque projected principal with the
authenticated viewer using `viewerIs(principal)`. `viewerCanWrite()` lets it
show controls while the view has a fresh writer session. Event admission still
checks the current actor, role, and row authorization.

`hasProjectedKey(rows, field, key)` checks a string field in an authorized
projected collection. The renderer indexes each received collection once per
referenced field. `textExcerpt(text, limit)` collapses whitespace and limits an
excerpt by Unicode code points, including the final ellipsis.

## Search a declared public projection

An authored pattern can declare
`publicSearchLookup(window, position, title,
body)` over a bounded keyed public
projection. Position must be an integer and title and body must select distinct
text fields. The approved names can alias physical fields. Each installed
workload maintains its own search class and updates it in the committed
source-row transaction.

Signed-in users can call `GET /api/search?workload=<id>&query=<text>`, with
optional `prefix=true`. Results include at most 20 rows with rank and UTF-16
highlight spans. `GET /api/search/subscribe` takes the same options and watches
only changes to that workload. Restarts keep the index, and checkpoint forks
rebuild the branch's index from its saved rows. A changed binding requires a
separate installation. Adding a declaration to a populated workload uses a
stopped upgrade to build its index.

A template with this binding can mark a form with `data-public-search="form"`
and give it a single text field named `query`. A button marked
`data-public-search="clear"` resets the query. An optional empty `div` marked
`data-public-search="results"` displays the current match titles and snippets.
These controls use the viewer's search subscription and clear results when its
session or transport is interrupted.

For authored matches, map `publicSearchHits()` at the template root and key each
row with `hit.$key`. The ordered, bounded rows expose `title`, `body`,
`excerpt`, `position`, and `score`. A pattern with a declared item route can
open the existing checked record with an anchor using `href="#"` and
`data-item-key={hit.itemKey}`. Use an empty `div` marked
`data-public-search="status"` to place the pending and match status separately
from the authored results.

A declared public item route can render its own detail screen with
`selectedItemState("active")`, `"ready"`, `"loading"`, or `"error"`. Read a
declared scalar using `selectedItemValue("title", "text")`. Missing or
wrong-kind values return null. During the checked item read the browser can seed
these fields from the matching public board row, approved search aliases or a
declared public reference summary. An anchor with `href="#"` and
`data-item-board=""` returns to this workload's board.

An authored detail template can render a page of selected children with
`selectedItemRows(sources, pageSize, emptyMessage).map(...)`. Each source
specifies a checked archive projection, its declared collection, a stable id
field, and scalar field aliases. The page holds up to 100 children. The browser
pages in source order and preserves each record's source-qualified key. The
retained Topics discussion also supplies its already authorized comment
collection and existing owner/management evidence to this binding. A template
can declare one child window per detail screen. Its first document contains page
zero. The browser uses `childPage` on the authenticated `/api/item` and
`/api/item/subscribe` requests for subsequent pages. The zero-based index is
clamped to the last page after removals. Frames contain the index, total, page
size and stable children for that slice. Captured arrays return only the
selected fields for their requested children. Callers that omit `childPage`
continue to receive the existing detail payload. Bytes depend on the selected
values and other item fields.

Use `publicItemChildWindow` to attach a newest-first public child window to an
admitted item. The declaration selects a public relation, the parent and integer
order fields, an integer retirement field, and up to 12 scalar columns. Live
rows have retirement value zero. The limit is 1–100. The host maintains a
workload-scoped index in the writer transaction and seeks each selected record
through its canonical storage layout. Readers and writers see the same admitted
window. The window adds no event permission. Stores with contextual-flow
metadata refuse this read. A stored index with an older public revision is
rebuilt on reopen before it can serve the window.

Use `publicItemEditedWindow` for a public, oldest-first discussion over
append-only entries and their separate issuer-owned edit rows. Each edit retains
the original entry key, parent, and issuer. A tombstone removes the entry from
the visible count and ordered page. The host maintains the visible count and
ordered index in the writer transaction, and resolves the selected page against
canonical rows. The binding adds no event permission. A conflicting overlay is
refused before writes and recorded as a normal refusal receipt. These windows
are available only to unlabeled stores.

Use `publicItemProseReferences(window, number, title, body)` to resolve
bracketed references like `[meeting notes][#123]` inside the selected public
item. Declare a numeric `publicItemRoute` and a matching `publicRecordLookup`
over the same public row projection. Bare numbers remain text. The host
maintains outgoing and reverse edges in the same transaction as item writes and
repairs stale indexes on reopen. The detail response includes up to 50 resolved
references and backlinks each, plus up to 100 inline link spans for live prose.
Unknown targets remain text and can resolve when the target is created. Forward
lookup may scan unresolved targets. This binding adds no event permission and
refuses reads in stores with contextual-flow metadata.

A selected item can display fixed companion collections with
`selectedItemPreviewRows(sources, limit)`. Use
`selectedItemLocalRows(sources, pageSize, emptyMessage)` to page independently
through admitted archive arrays already included in the item response. Local
paging changes the DOM window and leaves the item request and its archived bytes
unchanged. The compiler and server reject sharing a server-paged array with a
local pane. The `httpUrl` field kind permits authored HTTPS or HTTP links
without credentials.

Use `publicWindowRows` and `publicWindowState` to render the checked public
search window's regular board with its activity paging state. Templates with
matching admitted item, search, and reference declarations can iterate
`selectedItemReferences("linked")` and `selectedItemReferences("choices")`.
Reference choices come from the current board window and exclude the selected
record and its already-linked targets. Related links use visible rows, approved
reference summaries, and any existing verified companion projection.

Use `publicSearchState("query")` for the current input value and
`publicSearchState("active")`, `"ready"`, or `"hasMatches"` to select authored
content. A form with `data-clear-public-search=""` clears the local search after
its durable action succeeds. A refused action keeps the current query and
results.

The hit mapper can name up to eight scalar addon fields with
`publicSearchHits({ edition: ["archive", "edition", "text"] })`. The host checks
the projection and field against the declared public archive summary. Scalar
kinds are `text`, `count`, and `dateTime`. Missing or malformed values render as
null. Topics can also bind its checked discussion count and activity date
through the retained public activity projection. Archive details and discussion
records continue to use the existing checked item read.

Topics declares the same binding and retains its archive and activity
projections. During the stopped upgrade to its current lock revision, the host
builds the declared index and retires the previous derived index. Archived rows
and receipts remain readable. Existing Topics query URLs without a workload
parameter still select Topics.

## Package and run a release

From the build checkout, make a new release directory. The launcher builds the
native executable and WebAssembly with the pinned toolchain, then packages the
executable, startup catalog, browser shell, CSS, and JavaScript together.

```sh
./runtime/core/server/run-local.sh --package-release /srv/compiled/releases/2026-12-10.1
```

The launcher uses npm to install the lockfile-pinned Binaryen tool for the eager
WebAssembly module. Direct source builds can serve Cargo's module during
development. A standalone release requires the fresh optimized module written by
`runtime/core/optimize-wasm.sh`. The packager checks its source and output
hashes before opening the release destination.

Copy the complete directory to the host that will run that native target. Store
the SQLite database and socket directories outside the release, so the operator
can keep their paths stable across restarts. Set `CF_ROW_RELEASE` explicitly
when running the packaged executable, including for offline commands that read
the catalog. The build checkout and its working directory are unnecessary on the
serving host.

```sh
release=/srv/compiled/releases/2026-12-10.1
CF_ROW_RELEASE="$release" "$release/commonfabric-row-server" /srv/compiled/state/workspace.sqlite 17363
```

The package command prints a SHA-256 release ID derived from `release.json`. The
manifest records the release format and hashes. Startup verifies the pinned
executable, catalog and browser assets before opening a listener or database.
The package command uses gzip to create compressed representations of each
JavaScript, CSS, and Wasm file. The manifest pins both representations. The host
negotiates the encoding of these static responses and sends
`Vary: Accept-Encoding`. Startup consumes only the verified package files.
Transfer the manifest through the same trusted channel as the executable and
keep immutable release files writable only by the deployment operator. A
standalone `CF_ROW_CATALOG` override remains available in developer mode. Select
a new release directory on restart and follow the workload migration
instructions when a saved space uses a predecessor plan.

Replace `implementation.html` in the release directory with a temporary file and
rename it over the current file. Refresh `/implementation` to see the change.
When the tracker is maintained outside the release directory, set
`CF_ROW_IMPLEMENTATION` to that absolute HTML path at launch. Both tracker
locations are read on each request.

A single writer drains up to 128 queued events at once. It batches consecutive
events for the same space in one SQLite transaction. An idle writer starts the
first event immediately. The input queue holds up to 1,024 events. If it is
full, the server returns HTTP 503 and the browser can retry the same event ID.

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
python3 -B runtime/core/server/tests/observer_session.py
```

The [browser test](../../row-client/README.md) drives all four workloads from
three independent browser sessions.

## Main database WAL

The writer uses SQLite WAL with `synchronous=FULL`, `fullfsync=ON`, and
`checkpoint_fullfsync=ON`. Its automatic checkpoint and close checkpoint are
disabled. A shared directory task probes active databases every 250 ms plus the
time spent on a previous pass. It runs a passive checkpoint on a separate
short-lived connection when the allocated WAL file reaches 4 MiB. It also runs a
passive checkpoint after a space parks, even below 4 MiB. The same task retries
an incomplete pass on a parked space until the reader releases its snapshot.

The writer asks SQLite to retain up to 2 MiB of the WAL allocation when reusing
it. The trigger and retained allocation settings are distinct from the peak file
size. An in-flight writer or a reader that pins frames can keep the file above
either setting.

The maintenance task briefly closes admission to cold snapshot loads while it
gives SQLite a chance to reuse a backfilled WAL. It retries passive backfill
within a 24 ms window. The window excludes the time for the current snapshot to
finish and can end after its final SQLite call returns. Ordinary writer
admission and warm reads proceed independently. Per-space cold snapshot
admission remains serialized, and its reads share the existing four-worker
limit. External SQLite readers can retain a WAL beyond the tested size.

Run the local 100,000-commit qualification with two SQLite reader connections
that continuously offer bounded snapshot requests. The workload offers bursts of
512 single-event commits with a 400 ms gap between bursts.

On an Apple M5 Max with APFS, this workload completed in 685.25 s. The highest
allocated WAL size sampled after a commit was 16,772,552 bytes, under the
fixture's 64 MiB bound. The final passive checkpoint backfilled all 1,224
frames. The database retained 100,000 event receipts and batch records. The
writer commit hook counted 24 additional transactions for ingress reservations.

The two connections completed 385,338 requests. The longest held snapshot was
111.65 ms. The maximum wait to acquire the cold-read gate was 568.70 ms, and the
longest request including that wait was 571.81 ms. Time in the writer's event
submission was 4.28 ms at p50, 11.89 ms at p95, and 558.80 ms at maximum. These
timings include database execution and host scheduling. The checkpoint and
writer share storage I/O, and reader waits can outlast the maintenance attempt
window. The fixture measures native requests without HTTP transport.

In a local negative control, overlapping raw SQLite readers kept a snapshot open
throughout a saturated sequence of commits. The WAL reached 316,362,472 bytes by
commit 10,000. A saturated writer also exceeded 64 MiB with the host reader gate
enabled. A saturated writer or external readers can delay reuse even while the
checkpoint connection backfills.

```sh
cd runtime/core
cargo test --locked -p commonfabric-row-server \
  bounds_main_wal_across_one_hundred_thousand_durable_commits -- --ignored --nocapture
```

## Rehearse a public workload branch

The local filesystem operator selects one installed workload by ID. The
checkpoint holds its exact verified artifact and public primitive rows from one
committed SQLite snapshot. This command supports one public scope with
writer-owned rows in an unlabeled store. Use a private existing checkpoint
directory and a new branch directory.

```sh
mkdir -m 700 /tmp/checklist-points
point=$("$server" --checkpoint-workload "$database" checklist /tmp/checklist-points)
"$server" --fork-workload "$point" /tmp/checklist-branch
CF_ROW_CATALOG=/tmp/checklist-branch/catalog.json \
  "$server" /tmp/checklist-branch/branch.sqlite 17368
```

Open [the branch Checklist](http://127.0.0.1:17368/#checklist) and make changes
through its ordinary events. The branch has a fresh SQLite identity and contains
only the selected workload. Start it on its own loopback port with no operator
socket or effect configuration. Origin receipts remain in the original database.
The fork starts with fresh sessions, receipts, event log, and restore sidecar.

```sh
"$server" --compare-workload "$point" "$database" /tmp/checklist-branch
```

The report compares the checkpoint, original store and branch and shows
branch-only changes, main-only changes, agreement, and conflicts. A main write
followed by a return to the original value still conflicts with a different
branch value on the same row. Store lineage and recovery generation must match
the checkpoint or recorded branch identity. The current verified artifact must
match the checkpoint, including source and display. The original database is
opened read-only. Existing Checklist checkpoints remain readable.

This fixture rehearsal materializes a copy. Copy-on-write overlays, protected
workloads, live grant propagation, effect simulation, merge, undo, and in-place
recovery are deferred.

## Undo a verified boolean write

An operator can pass an inverse declaration through
`install-pattern.py
--boolean-undo DECLARATION.json`. The declaration names one
authored verb, the relation and boolean field it changes, and the key and value
arguments.

```json
{
  "verb": "reserve",
  "relation": "equipment",
  "field": "available",
  "keyArgument": "key",
  "valueArgument": "open"
}
```

The verifier accepts the local public shape that first requires the row to
exist, then sets that boolean and copies every other column from the same row.
The declaration follows the installed artifact and must stay equal through
upgrades. A writer submits `POST /api/{workload}/undo` with an `id` and their
own `originalEventId`. The host checks the current session, partition and
policy, looks back at most 257 committed batches of that partition, then runs
the same authored verb with the eligible prior value. The request gets an exact
replay receipt. A subsequent change to the boolean, including a change away and
back, yields a skipped outcome. Another column's edit is preserved. A reader or
a protected, fenced, effectful or remote operation is outside this route.

The previous Checklist route resolves through the same handler. Previously
stored Checklist undo receipts and per-event evidence are copied at reopen to
the same scoped receipt and evidence tables used by declared inverses. The
original tables remain available to a compatible prior host. This declaration
does not grant label restoration, cross-space undo, or effect reversal.

## Clock-dependent views

Authored views can read the host's UTC day. The host records that day for each
clock-dependent partition and advances its view revision when the day advances.
Open scoped subscriptions check for this change on the host's minute clock. The
recorded day keeps a view stable if the wall clock moves backwards.

Events receive a separate trusted admission stamp. Retries reuse the recorded
stamp, and client arguments cannot replace it. The evaluator rejects missing or
invalid stamps when it evaluates a time expression. A stamp of zero is the Unix
epoch and evaluates to UTC day zero.

## Civil calendars

A timed pattern's verified artifact can declare `"civilCalendar": true`. The
plan must read the authored day and return a record with room for the host's
`period` metadata (`date` and `timezone`). Its events can read the day but
cannot also consume the raw admission instant. The same declaration can be
attached by a startup catalog to a retained artifact without changing its
executable digest. Read authorization and event admission still come from the
verified plan and the authenticated session.

Before serving a calendar-bound workload, configure the stopped database with
`commonfabric-row-server --civil-timezone DATABASE WORKLOAD IANA_ZONE`. For
example, use `lunch_poll America/Los_Angeles` to roll the poll at Pacific
midnight across daylight-saving transitions. The zone is per workload and
defaults to UTC. Each admitted partition keeps its own monotone day and view
revision. The restore journal keeps the configured zone and admitted day so a
retry can reuse its original input. Changing an in-use zone is refused.
Databases created by the previous poll implementation adopt their stored zone,
observed day and retry reservations. The previous CLI spelling is accepted for
compatibility with stopped V5 poll migrations.

The civil date is represented as midnight UTC of that date on the evaluator
wire. It remains a day coordinate when midnight in the configured timezone falls
at a different instant. UTC-only plans continue receiving the normal host stamp.
Zones use the
[IANA database bundled by Jiff](https://docs.rs/jiff/latest/jiff/tz/struct.TimeZoneDatabase.html).

## Indexed collection inputs

A verified ordered collection can accompany its direct row views with
`collectionInputs` in the operator artifact. The operator supplies this mapping
with `install-pattern.py --collection-inputs INPUTS.json`, or in the startup
catalog alongside the collection artifact. The host verifies that each view
relation has exactly one source and records the declaration with the installed
plan digest.

- `reference` names a checked public string `field`. A whole-room view reads the
  relation in the current scope, and a detail read seeks only rows referencing
  occurrences in the requested window. The seek uses a partition and field index
  over JSON rows. An operator-installed, field-locked reference can select
  `"typed": true` to use indexed primitive storage.
- `selectedKey` selects public rows keyed by the current occurrence keys.
- `viewerKey` seeks only the authenticated principal's key in a self-readable
  relation. The ordinary evaluator still checks row visibility.

FabriChat's catalog describes its reaction, edit, placement and promoted reply
inputs. The host supplies them only after its existing room admission and uses
the same collection layout for the room and direct thread. Earlier FabriChat
artifacts retain their executable digests and row storage.

## Shared roster admission

An operator can install a local public workload with
`--room-admission
ownerSelectedRoster`. A room owner enables that workload for
an existing shared room by posting the following command to `/api/chat-rooms`:

```json
{
  "action": "bindWorkload",
  "room": "72b28a20-a3da-4b7e-8451-cc3f66737e9c",
  "workload": "room-notebook"
}
```

The owner and currently granted members can address that partition with the
workload and the `shared:<room-uuid>` instance. Events, views, receipts and
subscriptions use that partition. The general partition and other rooms have
independent rows. A member who loses access cannot fetch the room or replay its
old receipts, and that member's live subscriptions close in every workload bound
to the room. After backup restore the existing roster generation fence still
requires a fresh grant.

The authenticated first-screen response advertises the room directory after
admitting the workload and its requested instance. The browser's **Shared
rooms** panel uses the workload-scoped form of `/api/chat-rooms?workload=...`.
It lists bound rooms the caller can open and gives writers who own an unbound
room an explicit way to use it in this workload. Creating a room from the panel
binds it to the current workload. Member grants and revocations apply to the
room's shared roster across all of its bindings. The owner may also bind a room
with the existing unscoped command shown above.

The unscoped endpoint keeps its original room listing and command behavior.
Existing shared rooms keep their default workload when opening a legacy
database. A labeled store refuses the directory for an independently installed
roster workload under the same rule as its shared-instance reads.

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
no-op retains it. A writer subscription holds the prepared view while it is
connected. After the last consumer leaves, the host packs the snapshot and
shared fields for up to 30 seconds. The parked cache has an 8 MiB per-space
budget and evicts the least recently read view first. Expiry runs on idle hosts.
The private operator metrics report consumers, active and parked views, charged
bytes and the budget. Reopening the store clears prepared reads.

## Typed Lunch Poll ballots

Lunch Poll stores a newly written ballot in the relation named by its field
lock. Retained plans use `votes`, with `issuer`, `optionId`, and `color` as
canonical BLOB columns. The active `periodVotes` layout adds signed SQLite
integer columns for the poll’s civil day and round. A ballot key is present in
exactly one backing layout. A transaction writing a compatible legacy ballot
deletes its JSON row and writes the typed row. SQLite checks both layouts for
duplicate keys. Unchanged legacy ballots remain readable in the same partition.
The row binding serves handler lookups, view scans, demand images, and batch
before-images from either layout. The read-only `row_values` projection is
available to store inspection tools.

A first typed write sets database format 2 in its transaction. The server and
backup tooling accept formats 1 through 4. Older binaries refuse formats above
their supported version. A schema upgrade that rewrites ballot fields can first
move the affected relation to the JSON migration representation in the upgrade
transaction.

| Ballot rows | Retained JSON | Retained typed | Period JSON | Period typed |
| ----------- | ------------: | -------------: | ----------: | -----------: |
| 100         |            15 |             12 |          17 |           12 |
| 1,000       |            70 |             35 |          82 |           38 |
| 10,000      |           616 |            273 |         738 |          304 |

These are compacted database sizes in 4 KiB pages. Both typed scans decoded zero
JSON rows. The loopback [mixed-layout test](tests/typed_votes.py) exercises
old-format reopen, rollback between old and new storage, old-value logging, and
backup and restore.

Other relations still use JSON. Plan-derived layouts, independent
visibility-class indexes and numeric key encoding, and production durability and
page-read targets remain open.

### Checked room directory bindings

A startup catalog can give an actor-private, nonpredictive pattern a
`roomDirectory` binding to one local workload with owner-selected shared roster
admission. The descriptor names the room relation and view fields, the
actor-owned selection and favorite relations, and the two handlers that consume
a room key. Each room still needs its owner's explicit destination binding.
Listing and handler input use the current actor's roster generation. Revoke and
regrant clear the affected actor's preferences and send only that actor a
directory update.

A separate startup `personalRoomSource` binding names one issuer-owned relation
per destination. Personal routes seek the `[actor, roomId]` row directly and
recheck the stored issuer and key on each use, including downloads and events.
Generic named URLs accept versioned personal room handles and shared room UUIDs.
Existing personal FabriChat links also support their earlier UUID form.

Both bindings are pinned in the store. Independently installed public room
programs can receive these references from a private startup catalog entry.

These contracts cover local rosters and user-owned room records. Creation of
shared roster records still uses the existing room management endpoint. Outside
the held Home and FabriChat built-in policy, the bindings refuse label-governed
stores.

## FabriChat composer attachments

Select and remove attachments in either the room or thread composer. Text is
optional when a message has a file. The browser submits the event envelope and a
bounded bundle to `POST /api/chat-compose`. The host checks the writer, current
room membership, and quotas before committing the authored message row,
attachment bytes and metadata, revision, and retry receipt together. Each file
can be up to 2 MiB, each message up to eight files and 8 MiB, and each room up
to 256 files and 32 MiB. The download route checks current room admission again.
An authenticated room member can open **Files** to list its attachments.
`GET /api/chat-files` returns metadata only. Pass the same optional room
`instance` used by the message view. The host checks room admission on every
list and download. Listings are bounded by the existing 256-file room quota.

A stopped v5→v6 upgrade preserves existing message rows, attachments, and
receipts.

An operator-installed local pattern can attach files to an existing row with
`install-pattern.py --attachment-view DECLARATION.json`. The declaration names
the verified public issuer collection, the direct view array with its projected
`$key`, and the output property that carries visible attachment metadata:

```json
{ "relation": "specimens", "source": "entries", "output": "photographs" }
```

Use `workload=<installed-id>` on the existing list and download URLs and on
`POST /api/chat-files`. The upload also names the existing row in `message` and
supplies an attachment UUID and a filename. Only that row's author can attach
bytes. Reads check the current authorized partition and known target relation.
Metadata appears in the declared property for rows in the current view, and the
Files listing returns the authorized partition's metadata. The same UUID and
bytes replay without a new write. Upload limits, filename handling, and preview
isolation match the FabriChat route.

A local public pattern may also declare a `compose` map in that projection. For
example, `"compose":{"record":{"verb":"recordPhotographed"}}` lets a caller send
the `record` event and binary files together to `POST /api/chat-compose`. The
verifier requires the same arguments on both verbs and one new actor-owned
collection row in the bundled handler. A declared companion marker must share
its key and checked reference. A bundled verb is available only through this
endpoint. The host resolves the declared mapping after scope admission, and the
canonical verb, file fingerprints and retry ID identify the original outcome.
The descriptor marks each public composer verb with `acceptsAttachments`. The
browser offers file selection on each form for that verb when the current view
permits composing. Each form keeps its own selection until its submission
succeeds or access ends.

The verified descriptor exposes the projection source and metadata output to the
shared renderer. Authored templates can place a room archive with
`data-row-file-directory` and `data-row-file-list`, and per-row attachments with
`data-row-files` bound to the row key. A row can offer a standalone upload with
`data-row-file-upload` when its view projects the issuer. The renderer requires
the authenticated writer to own that row in the latest authorized view. The
server checks ownership and scope again on upload; preview, download, and
archive requests also recheck current admission.

FabriChat declares its existing send and reply mappings in the startup catalog.
Its earlier receipts, membership flow, and attachment bytes carry forward. Local
generic attachments remain restricted to public collections and the existing
local policy boundary.

### Converting historical attachment storage

Before starting this host on an existing database with historical attachments,
stop its writer and retain the pre-upgrade database backup and matching restore
journal. Run the candidate binary with the same release environment used for
startup:

```sh
commonfabric-row-server --migrate-attachments /absolute/path/to/space.sqlite
```

Run this per database with historical attachments. It takes the writer lock and
commits the file records, format fence, and removal of the old table together.
It preserves attachment UUIDs, order, metadata, bytes, and event receipts. A
repeat reports zero copied. A table with no historical attachments does not
block startup. An old host cannot reopen the migrated format. To roll back, use
the retained pre-upgrade database and journal with the matching old host,
accounting for any writes accepted since the backup.

## Primitive columns for new authored installations

A first installation through the private operator socket can use strict SQLite
tables for its public, compiler-locked integer, string, and boolean relations.
The checked relation ID and installed pattern name identify the table. Stable
field IDs identify its columns. Event admission, replay receipts, ownership
checks, and read projection use the ordinary host path. Supported bounded public
windows seek a visibility-leading typed index. `row_values` projects all backing
layouts for operator inspection and backup verification.

The first such installation records database format 4 in the install
transaction. Use a format-4-capable host for that database and its backups.
Existing independently installed patterns retain their JSON tables on reopen and
exact install retry. Issuer-filtered or private relations and the older
specialized collection layouts keep their existing storage.

A checked upgrade keeps existing relation and field IDs. A source rename keeps
the same column. Field addition copies existing rows with a typed default, and
retirement preserves the old values and issuer in the retired field archive. The
transaction replaces the typed table, rebuilds its inspection projection and
window indexes, and publishes the cutover together. Reopening validates the
typed descriptor against the active cutover. Receipt retries continue to return
their original outcome.

An operator-installed pattern can gain its first typed relation through a
checked upgrade with a new issuer append verb. The new relation starts empty.
The cutover records the format fence and keeps existing JSON relations in their
original storage, including public relations installed before primitive columns
were available.

The [Typed Board sample](../../../row-patterns/samples/typed-board.ts) and
[storage acceptance](tests/typed_installation.py) exercise signed integers,
exact UTF-8, booleans, stable keys, an indexed five-item window, receipt replay,
private visibility, reopening, inspection, and snapshot restore.

On the local 13-row fixture, both warmed SQLite statements sought an index and
returned the same five rows. SQLite 3.54.1 counted 64 VM steps to return three
typed columns and 43 to return one JSON body per row. The counts cover SQLite
execution. The typed path decodes the returned columns directly.

## Field-locked FabriChat reactions

The writer derives the reaction table and its text columns from the checked
relation ID and active storage names in the installed field lock. This layout
requires a public read policy within the admitted room and issuer-checked
writes. The first typed reaction sets database format 3 in the same SQLite
transaction. The reaction key has one canonical representation. A rewritten row
can move from legacy JSON to typed columns, while untouched legacy rows remain
readable. An executable upgrade that changes an installed physical reaction
layout requires a checked migration.

The thread endpoint applies the ordinary room admission and selects reaction
rows for the returned message IDs. The typed index starts with the public
visibility class, then the admitted room scope and the indexed message
reference. The legacy arm still uses its scoped JSON key index. No protected
visibility classes are assigned by this layout. The measured typed statement
takes 24 SQLite VM steps, with no fullscan steps and one decoded row, at both
100 and 10,000 unrelated reactions.

The [mixed reaction test](tests/typed_reactions.py) exercises an authorized
thread across both layouts, an injected write failure, competing writer refusal,
and restoring the mixed state while keeping a room revocation in force. Layout
derivation for arbitrary installed relations and qualified page-read and sync
targets remain open.

## Loading a cold row image

The ordinary view endpoint and initial scoped subscription can build a missing
image for an established partition using a separate read-only SQLite connection.
The blocking worker reads one durable snapshot and builds its columns without
holding the space's writer lock. The host permits one of these builds per space
and four across the process. A candidate is limited to 8,192 rows and 8 MiB of
stored row data and identifiers.

Final admission and publication run under the space lock. The host rechecks the
session and compares the partition, database ID and generation, plan digest, and
revision. A mismatched candidate is dropped. The tests hold a read-only snapshot
open across an independent vote commit and verify that the final response
contains the new revision and vote. The cold and subsequent warm read issue zero
full partition scans on the writer connection in the focused fixture.

New partitions, indexed window and collection reads, and existing fallback paths
retain their own read logic. A bounded build that fails or races a write may
still fall back to a scan under the writer lock. Per-relation loading and
catch-up, independent readers of every durable root, and park resource floors
remain open.

## Collection thread reads

`GET /api/collection-thread` takes `workload`, `relation`, `root`, and an
optional room `instance`. It applies the ordinary room admission and looks up
the root and up to 50 replies through the installed collection's index. The
compiled plan supplies the returned projection. Other rooms and reply
identifiers used as roots return unavailable.

With one reply held fixed, the indexed child statement takes 33 SQLite VM steps
at 120 and 10,000 room rows. FabriChat's normal browser view still loads the
full room, and the thread endpoint has no browser consumer yet.

## Event identities and backups

The browser sends a UUID retry key. The server matches it within the workload,
instance, principal and verb. A retry with the same arguments returns its saved
outcome, including a refusal. Changed arguments for the same key return 409. The
host assigns a 64-bit ingress number to a new admitted event. Chat message and
Home room creation use a host-minted identity. Saved links to earlier UUID rooms
still open. The receipt table retains the actor, verb, retry key and outcome.
The batch log records ingress order and prior row values.

The host owns one database and an adjacent writer lock. It reserves ingress
numbers in blocks of 4,096, first in the database and then in its append-only
`.restore.sqlite` journal. A restart skips unused numbers. Keep the journal at
the database's original path across restores. Each successful restore raises the
store generation. The journal also retains fixture authority changes and
loopback effect attempts. The restore reconciles those records before the writer
reopens.

Take a snapshot while the host runs. To restore it, stop this host and use the
same database and its current journal. The restore replaces the target's rows
and sessions with those in the snapshot.

```sh
python3 runtime/core/server/backup.py --server runtime/core/target/release/commonfabric-row-server backup rows.sqlite snapshot.sqlite
python3 runtime/core/server/backup.py --server runtime/core/target/release/commonfabric-row-server restore snapshot.sqlite rows.sqlite
```

## Local effect streams

The opt-in loopback fixture serves `GET /api/effects/{id}/stream` to the
authenticated session that owns the effect and passes its label checks. Opening
a stream only observes an existing effect. The source-authored event and
dispatcher still control whether a request is sent.

An active subscriber receives `chunk` events containing JSON strings.
Subscribers that open during the attempt receive the buffered prefix before
later chunks. A `settled` event carries the durably recorded result and closes
the stream. After restart, a completed request yields its settled result. Chunk
history is held in memory during the attempt and uses the same 32 KiB payload
bound as the connector. The server checks session and response access before
delivering each frame. A consumer should insert chunk text with a text node and
replace the accumulated text with the terminal result.

The fixture's authored template uses `effectText(verbs.send)` in the browser
that submitted the event. The compiler and artifact verifier bind the slot to a
scheduled loopback verb. The browser opens the stream using its accepted
receipt, displays chunks as text, and clears partial output when access is lost.
A new accepted invocation replaces the previous display.

Run the [loopback test](tests/effects_loopback.py) with `--browser` after
installing the row client's Chromium test dependencies.

The [Product idea sample](../../../row-patterns/samples/product-idea.tsx) uses
`scheduleTypedLoopback<Result>(prompt)` for a flat record with 1 to 16 required
string, number or boolean fields. The verified plan retains that contract with
the request so retries and restarts decode the same shape. The connector returns
a single checked record or a terminal error. The template binds the same type
through `effectRecord`; each field displays as text. An independent session
without response authority cannot read the record or open its stream.

The [browser acceptance](tests/product_idea.py) installs the ProductIdea rewrite
and a differently shaped availability fixture with a boolean and fractional
number. Typed effects run in the native host. The optional WebAssembly
`typed-effects` profile evaluates their plans locally without submitting
external effects. The default browser asset uses server-authorized projections
for these patterns.

The [local Chatbot sample](../../../row-patterns/samples/local-chatbot.tsx)
binds `effectDialog(verbs.send, "text", verbs.clear)` to the explicitly
submitted prompt and an empty, authored Clear event. This installs a
caller-private transcript with at most twelve turns. The index stores references
to admitted event receipts and authorized effect responses. No prompt copy is
stored in the index. `GET /api/dialog` and its `/api/dialog/subscribe` stream
take `workload` and `verb` and derive the actor from the session. The stream
updates other tabs of the same caller and reattaches when the page reopens.
Clear records an ingress cursor. A reply admitted before Clear cannot reappear
when it settles.

The optional `{ stop: true }` binding shows Stop for the pending turn.
`POST /api/dialog/stop` checks the caller, workload, verb and indexed turn in
the cancellation transaction. Clear can remove the turn first, in which case
Stop returns 404. Stop records a request to cancel. A connector without
idempotency that had already received the request can settle as unknown. A
queued turn cancelled before dispatch reaches no sink.

The stopped `--upgrade-workload` command can add the durable Clear binding to
the prior transient sample. The existing send receipts still replay and their
terminal effects retain ordinary access. Earlier browser-local transcripts have
no durable Clear information, so the host starts the durable transcript empty.
The test accepts the previous artifact through `--previous` to rehearse this
cutover.

The derived request scheduler remains gated on the specification ruling for a
read that causes a durable write and exposes a viewer's demand to a sink.

## Public Topics detail subscriptions

The local public board indexes prose references written as `[label][#42]` by
source and target number. The index rebuilds from local topic bodies on first
open and updates in the filing or edit transaction. The detail read combines
these links with the public archive's preserved mention metadata. The stored
body and executable plan are unchanged.

`GET /api/topic/subscribe?key=%5B42%5D&seen=STAMP` attaches to one admitted
topic. A matching stamp receives a ready frame without repeating the detail. The
feed sends changed authorized detail and closes when access is lost.

## Named spaces and peer reads

Pass an existing directory as the database argument to host several spaces. Its
`spaces.json` can contain `{"spaces":["family","work"],"idle_seconds":60}`. Open
`/spaces/family/` or `/spaces/work/` on the same listener. The server opens each
SQLite database on demand and releases its descriptors when idle. Keep each
database together with its own current restore journal.

Local bindings select fields of bounded public exports. An explicit source grant
in `<source>.exports.json` names the viewer, binding, plan digest and fields.
The source checks it on each read. The
[local binding test](tests/across_spaces.py) builds a complete configuration.

An optional `peers.json` installs trusted TLS peers, local exports and remote
bindings. A viewer signs a bounded statement for a destination session, source,
export, generation and expiry. The consumer requires the configured source
identity, and the source requires the configured consumer identity and current
export grant. The [peer test](tests/peer_reads.py) starts four hosts with a
temporary certificate authority and exercises the HTTP and peer protocols.

## Public cross-space test components

A signed peer request can select one equality predicate and project a subset of
the installed binding's typed consumer field IDs. The source checks its grant
and evaluates the selection within the authorized indexed export window.
Responses distinguish refusal, unavailability, a too-large projection, and a
successful read with zero rows. A stale pooled connection reconnects within the
read deadline.

The two-server test measures 50 examined rows, 360 SQLite VM steps, no full-scan
steps, two output records, and 736 encrypted bytes at both 100 and 10,000 source
rows on one warmed mTLS link. The test keeps the two matches fixed and adds
older synthetic history. Arbitrary parameterized relations and compiler-emitted
remote stages remain open.

An export with `mirror: true` and a matching import whose `mirror_source` names
the source space can serve local reads from a signed public mirror. The consumer
holds a dedicated mTLS watch while the projection has an active reader. A
durable change to the exported workload wakes the source and pushes signed
edits. The source uses heartbeats to renew the lease and recheck the grant. A
reconnect repairs from a signed snapshot. The lease expires conservatively under
the skew allowance, and a signed revocation removes the rows on receipt. The
idle consumer releases the watch and the source acknowledges it.

An import can also name a `fenced_event` with `workload` and `action`. The route
`POST /api/remote/{name}/event` accepts a viewer proof, the observed `position`,
and an ordinary `event`. The source confirms the exact observed position under
its grant. The consumer queues the event through its ordinary sequencer and
records the authorized source generation and position in the same SQLite
transaction as the event receipt. Backup restore preserves the highest verified
generation for each source and resource.

### Public two-commit rules

A directory manifest can supply a `rules` array for the same-host public
fixture. Each rule names separate `source` and `target` spaces, their bound
`source_actor` and `target_actor` session IDs, and both workload and action
names with `source_` and `target_` prefixes. The `fields` map names target
arguments and the explicit public scalar source arguments that supply them. This
is an operator-owned fixture mapping between local principals.

A source event that changes rows stages its rule delivery in its own
transaction. After commit, the target uses its ordinary sequencer and current
writer admission. Its SQLite transaction stores the outcome under the full
source retry key before the source acknowledges it. Restart redelivers pending
events, and restore preserves the target's retained outcomes. A cycle stops at
eight hops with a retained outcome. The [live rule test](tests/public_rules.py)
exercises lock refusal, restart, restore, and the hop bound.

A public rule can also specify `remote` with the name of an installed peer
import on the source space. The target's operator grants that single route in
`peers.json` under `rule_inboxes`. An entry names `source_did`, `source_store`,
`source_generation`, the exact rule `operation` digest, `target`, `workload`,
`action`, and the local `target_actor`. The digest is SHA-256 of the source
host's serialized rule descriptor, with its field map ordered. Both ends use the
existing authenticated TLS connection. The target grants the explicit public
route and runs the event as the pinned local writer, whose admission is checked
by the sequencer. The wire supports up to 16 scalar arguments and 32 KiB of
argument bytes.

The source stages the generation alongside the pending event. The receipt names
the exact offer by fingerprint and returns only the target's durable status. A
disconnection or route denial leaves the source event pending: the target might
already have committed. Replacing or removing the target grant takes effect on
restart. A source restore does not resend a pending offer from a previous
generation. The source records a generation-change disposition with an
unconfirmed target outcome.

The [two-process test](tests/public_rule_peers.py) pauses the encrypted offer
and receipt separately. It checks source crash before delivery, target commit
followed by a lost receipt, replay across both restarts, generation refusal, and
revoked target writer admission. Live grant revocation ordering, cross-server
restore reconciliation, label and integrity translation, and authority spending
remain open.

## Upgrade a retained Lunch Poll

A database holding the v2 or v3 Lunch Poll plan opens with its retained plan. A
new database starts with v4. For an existing database, stop its server and run
the packaged upgrade against a copy once for each retained transition.

```sh
runtime/core/target/debug/commonfabric-row-server --upgrade-workload rehearsal.sqlite lunch_poll
```

The v2 to v3 transition adds **Clear my vote**. The v3 to v4 transition adds
host claims and host-managed option creation and titles. A populated roster
starts with the host position open for an explicitly claiming participant. The
first join hosts a fresh poll. Joined participants can take over during the
poll. Authority follows the authenticated session identity, including when
participants use the same display name. Updating a title keeps its option key
and votes. The v4 to v5 transition adds host-confirmed removal. The option
disappears from rankings and tallies, while each voter retains ownership of the
original statement. Source artwork remains open.

The command verifies the predecessor digest and stable field identities. These
transitions retain existing rows and receipts. The
[Lunch Poll upgrade acceptance](tests/lunch_poll_upgrade.py) covers retained
versions, interrupted cutover, actor authority, receipt replay and restart. Keep
the target database offline during cutover.

## Upgrade a retained Home

Existing Home v2 databases keep their installed plan. Run the packaged upgrade
against a stopped disposable copy with
`--upgrade-workload rehearsal.sqlite home`. Home v3 adds an owner-scoped rename
to personal rooms. The room key, selection, messages and profiles retain their
existing storage. The stable room URL uses the new label on reopening. The
[Home HTTP rehearsal](tests/http_acceptance.py) checks rollback and preserves
earlier receipts.

## Upgrade a stored workload

Use a stopped local server and an existing copy of its database. Compile the
candidate source with its updated field lock and pass the resulting artifact to
the same server executable that owns the database:

```sh
deno run --frozen --no-prompt --allow-read --allow-env base/pattern-compiler/src/cli.ts \
  --artifact candidate.ts candidate.lock.json > candidate.artifact.json
runtime/core/target/debug/commonfabric-row-server \
  --upgrade-workload rehearsal.sqlite fabrichat candidate.artifact.json
```

The optional final argument is a JSON file mapping new field IDs to typed
defaults. An authored rename preserves the field ID and storage name. The
command upgrades all instances of the selected workload in this database in one
transaction. It records the installed and previous plan versions, the last event
batch before cutover, and retired field values with the original issuer. The
next server start loads the installed version from the database.

The command requires exclusive writer ownership of the target database. Separate
databases can continue accepting writes. Existing views, event contracts,
allocation sites, collections, and access rules must remain compatible. An
upgrade can add a single-row delete verb keyed to its actor and an event
argument in an unlabeled database. The upgrade report lists the added events.
Existing event bodies stay protected. A field rewrite in a database carrying
label or grant records is refused. A refusal or write failure leaves the
installed plan and rows intact.

## Installing an authored pattern while the host runs

An operator can add an optional source map by passing `--source-debug` to
`install-pattern.py`. The executable digest is unchanged. The private Unix
socket exposes a lookup for attributable local request guard refusals:

```sh
curl --unix-socket ./operator/install.sock \
  http://localhost/spaces/default/source-debug/PATTERN/GENERATION/ACTOR/VERB/EVENT_ID
```

Supply the generation from operator metrics and the original receipt's actor,
verb, and event UUID. A matching record contains the source coordinates and the
plan, source, and map digests. The request must have reached the refusal through
request-only guards in a shared local occurrence. Ordinary HTTP replies retain
the existing refusal shape. A 404 also covers disabled maps and calls dependent
on a stored row or received from another space.

A local operator can compile and install a compatible authored pattern in an
open space. Start the host with a private operator directory. Use a short path
for the Unix socket. For a directory of spaces, pass the space slug to the
installer with `--space`. A single-database host uses `default`.

```sh
runtime/core/target/release/commonfabric-row-server rows.sqlite 17363 --operator-dir ./operator
```

In another terminal, compile and install the sample.

```sh
python3 runtime/core/server/install-pattern.py --operator-dir ./operator \
  --id checklist --title 'Shared checklist' \
  row-patterns/samples/checklist.tsx row-patterns/samples/checklist.lock.json
```

An installed pattern can cut over online over the same private operator socket.
Pass the new source and lock with `--expected-digest` and
`--expected-lock-revision` for the current installed version. A rename can leave
the executable digest unchanged while advancing the lock revision. For a
compatible field addition, pass `--defaults` with a JSON object keyed by the
added field identifiers. The online path requires an unchanged browser
descriptor and exported contracts. It refuses additions over 512 stored rows, 4
MiB of existing encoded rows, or 16 added fields. The target's events queue
behind the cutover and neighboring spaces stay available.

For a local public typed Integer field, `POST /spaces/{space}/migrate/{name}` on
the private operator socket accepts the same expected digest, lock revision, and
compatible artifact, plus `relation`, locked `fieldId`, and a nonzero safe
Integer `offset`. `?turns=N` pauses after at most that many backfill turns.
Resubmit the same request to resume. Reads use the current table until the final
turn commits the new plan and swapped table together. A result outside the safe
Integer range refuses that turn and preserves the current table. Correct the
input under the current plan before resuming. Only one transformation per space
can be staged at once. The former table is retained in SQLite.

At startup with the private operator listener enabled, unfinished jobs whose
requests ran to completion resume in the background. Jobs explicitly paused with
`?turns=N` wait for a resume request. Discovery uses short read-only opens and
does not open a writer for dormant spaces without recoverable work.

`POST /spaces/{space}/reclaim-layout/{name}` with `{"lockRevision": revision}`
removes up to 64 retired rows per call and drops the table when empty. It
requires a durable history floor reconciled with the retained batch log,
strictly past the cutover boundary, and no subscription lease on the workload.
Neither route sets the history floor. The retired table stays available until
the retention policy records a qualifying floor. Migration and reclamation audit
records are retained.

Open **Installed patterns** in the browser, or open
[Shared checklist](http://127.0.0.1:17363/#checklist). The form uses the
compiler's verb argument types. **Pattern source** shows the TypeScript carried
by the compiler artifact and links to the active plan. The install verifies the
plan and its field lock. One transaction installs the artifact, initial rows and
indexes. The same installation can be retried, and the store reloads installed
patterns on startup. Replacing an installed program goes through the separate
upgrade command. Installation is available only through the local operator
socket.

### Bind a local query input

Install the independently compiled
[departure source](../../../row-patterns/samples/departure-source.tsx) and
[departure reader](../../../row-patterns/samples/departure-reader.tsx), for
example as `terminal-feed` and `departures-reader`. Bind them over the private
operator socket after installation.

```sh
curl --fail-with-body --unix-socket ./operator/install.sock \
  --json '{"source":"terminal-feed"}' \
  http://localhost/spaces/default/query-binding/departures-reader
```

The stored binding contains the provider and consumer plan identities and the
matched field IDs. It accepts the exported name or a name from the provider's
field lock. A failed match leaves a previous binding in place. The source
applies equality and the limit before supplying projected rows. The parameter
comes from the signed-in viewer's own saved selection. A source commit updates
an open subscription. Rebinding closes subscriptions on the previous dependency
so the client can reconnect to the current one.

Local query inputs cover read-only same-space public rows and a String equality
key. They require an unlabeled store. A missing binding or unavailable source
returns a refusal. An available source can return an empty result. A changed
plan digest requires an explicit rebind. Changing the declared query contract
requires a new installation.

### Bind a row reference by its natural key

Install the [order source](../../../row-patterns/samples/order-source.ts) and
[order reader](../../../row-patterns/samples/order-reader.ts), for example as
`order-register` and `order-reference`. The source file handler assigns unique
order numbers. After filing an order, bind it with its number.

```sh
curl --fail-with-body --unix-socket ./operator/install.sock \
  --json '{"source":"order-register","key":701}' \
  http://localhost/spaces/default/query-binding/order-reference
```

The source uses a String or safe Integer natural-key lookup and requires one
match. The stored reference holds the row identity. Renumbering that row
preserves the input. Removing it makes the input absent, even if someone files a
different row with the original number. To follow that replacement, bind it
explicitly. The installer only accepts reference providers that allocate fresh
row identities and check existence before updating by a supplied identifier.
Reference inputs use the local public read boundary and the same live update
path as query inputs.

### Operator work counts

`GET /spaces/{space}/metrics` on the private operator socket returns the waiting
event count, the size of the batch held by the sequencer, the restore
generation, the latest committed batch sequence, the durable receipt count and
the number of unresolved effects eligible for dispatch checks. Queue counters
are sampled live. The SQLite counters share one read snapshot. Reading these
counters opens a read-only handle and leaves an idle space parked. A space
without a database returns a null store snapshot.

```sh
curl --unix-socket "$operator_dir/install.sock" http://localhost/spaces/default/metrics
```

For a private API on a Unix socket, run a single database with
`DATABASE PORT --private-http-dir DIRECTORY`. The directory is private to the
operator and serves the ordinary API at `api.sock`. The logical HTTP origin uses
the chosen loopback port. The TCP port is available to other processes. The
[cutover rehearsal](../../transition/README.md) uses this form before a space is
opened to other clients.

### Packaged upgrade paths

A catalog predecessor can name its next executable digest in `successor`.
Register intermediate versions before their predecessors. Every edge must
advance the same field-lock lineage and pass the usual interface, storage and
authority checks. Running the packaged upgrade applies one step. A display
update with the same executable digest uses an increased field-lock revision.

For an older entry without a successor pin, the host checks a direct upgrade
first. If that check fails, exactly one compatible registered intermediate is
required. A missing or ambiguous route prevents the catalog from loading.
