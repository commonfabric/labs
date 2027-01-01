# Store and commit

Module 06 of [the runtime](README.md). It says how a space
keeps its rows: the SQLite layout, how an event is admitted and committed,
what is held in memory and how a read sees it, what is durable when an
acknowledgment is sent, and what happens at a park, a wake, and a crash.
Review it with knowledge of SQLite, write-ahead logging, durability on real
storage, and concurrent data structures.

## Scope

This module covers the `store` crate of the core: the schema, event
admission, the sequencer and its batches, the batch log, the memory image,
positions, durability, parking, recovery, and retention.

It leaves to other modules:

- what a row, a reference, an identifier, and a scope are
  ([Data model](05-data-model.md));
- what a label identifier means and when a write is admitted
  ([Labels and policy](08-labels-and-policy.md));
- how a query is evaluated and when a view is kept
  ([Queries, views, and rules](07-queries-views-and-rules.md));
- which threads run what, and the directory of parked spaces as a process
  structure ([Server host](11-server-host.md));
- the outbox's order of operations
  ([Effects and agents](10-effects-and-agents.md));
- undo and branches, which read what this module stores
  ([Lifecycle and migration](13-lifecycle-and-migration.md));
- the text and vector indexes, which this module's transaction writes
  ([Search](15-search.md)).

## Design

A space has one sequencer and one SQLite database file (D10). The engine
adds no storage format of its own. The disk layout is judged by four targets
in [Targets and measurement](01-targets-and-measurement.md): the durable
commit, the wake from disk, the read of 100 parked spaces, and recovery.
Every other target is decided in memory.

- **STORE-1.** There is one store implementation. The executor, the views,
  and the kernel reach rows through one interface and contain no branch on
  which store is behind it. Tests, benchmarks, and the server use the same
  file-backed store.
- **STORE-2.** The store keeps no hash chain, state digest, page encryption,
  or witness scheme. A later change that adds one uses the repository's
  established hash and authenticated-encryption implementations, states
  whether a digest is over a set or a multiset and what removing an absent
  element does, has known-answer vectors that reach every branch of the
  construction, and verifies every party it counts with an authenticated key
  over a payload that names the party.
- **STORE-3.** A custom storage engine is considered only after one server
  holds every target on SQLite and a measurement names the target SQLite
  misses.
- **STORE-69.** The `store` crate has two parts, and the two builds differ
  in which they contain (CORE-16). The memory image, positions, and the
  overlay an event writes to are in both builds. The SQLite binding, the
  sequencer's transaction, the batch log, the change index, durability,
  parking, recovery, and retention are in the server build only. In the
  browser the memory image holds the rows a session has been sent, at the
  durable positions the server named, and a pending event runs against an
  overlay on it ([Client and rendering](09-client-and-rendering.md)). The
  image's code is the same source in both builds and has no branch on which
  build it is in.

### The schema

Each relation is one table. The fields a plan selects, orders, or joins on
are table columns, and so are the row's label identifiers. The remaining
fields are one packed column.

```sql
-- One table per relation, named by the relation's identifier.
CREATE TABLE r_4f2a (
  id      BLOB    NOT NULL,  -- 32 bytes, minted by the core
  part    INTEGER NOT NULL,  -- 0 for the space partition, else a user's
  owner   BLOB    NOT NULL,  -- the instance or row this row belongs to
  issuer  BLOB,              -- a statement's issuer, NULL for a record
  decl    INTEGER NOT NULL,  -- declared confidentiality class
  deriv   INTEGER NOT NULL,  -- derived confidentiality class
  integ   INTEGER NOT NULL,  -- integrity record
  exist   INTEGER NOT NULL,  -- existence label
  link    INTEGER NOT NULL,  -- link-carried label of the row
  expiry  INTEGER,           -- seconds, or NULL
  version INTEGER NOT NULL,  -- position of the last write, in its partition
  f_12    BLOB,              -- a field a view orders on, key-encoded
  f_17    BLOB,              -- a reference field: the target's identifier
  l_17    INTEGER,           -- label of a field that differs from its row's
  k_17    INTEGER,           -- a reference's own link label, supplier
                             -- integrity, and passer's requirement, where
                             -- they differ from the row's
  v_x1    INTEGER NOT NULL,  -- visibility class of index x1
  v_in17  INTEGER NOT NULL,  -- visibility class of the inverse index
  v_owner INTEGER NOT NULL,  -- visibility class of the owner index
  rest    BLOB    NOT NULL,  -- every other field, packed
  PRIMARY KEY (id)
) WITHOUT ROWID;

CREATE INDEX r_4f2a_x1    ON r_4f2a (v_x1, f_12, id);   -- a declared index
CREATE INDEX r_4f2a_in17  ON r_4f2a (v_in17, f_17, id); -- inverse index
CREATE INDEX r_4f2a_owner ON r_4f2a (v_owner, owner, id);
CREATE INDEX r_4f2a_exp   ON r_4f2a (expiry) WHERE expiry IS NOT NULL;
```

- **STORE-4.** A table column that holds a field holds the field's _key
  encoding_, which [Core execution](04-core-execution.md) defines so that
  byte order equals the language's order for the type. SQLite compares these
  columns as bytes. No SQL collation, numeric affinity, or SQL ordering of
  missing values decides any result.
- **STORE-5.** SQL chooses rows only: which rows, in what order, and how
  many. It evaluates no function of a plan. The chosen rows are handed to
  the executor, so a function has one implementation whichever way its rows
  were found.
- **STORE-6.** The plan declares the indexes
  ([PLAN-101](03-compiler-and-plan.md#lowering-derived-values)): one for
  each key a view or a handler selects or orders on, where a selection by
  equality that an order follows is one index on the compared fields and
  then the order keys, one inverse index for each reference column, and one
  on the owner column. Each of these is led by a _visibility class_, so a
  viewer's read seeks once per class the viewer may read and never reads an
  index entry of a class that is withheld from it. The partial index on
  `expiry` is the one index with no label class. Only the engine's expiry
  sweep reads it (VIEW-38), and no viewer's read does. A table has the
  indexes that the installed version declares. An instance that runs an earlier
  plan reads without the ones that its table lacks (LIFE-15).
- **STORE-73.** An index's visibility class is the class of everything that
  decides whether a row may appear at a key of that index: the row's
  existence label, the label of each field in the key, and, for a key that
  is a reference, the reference's link-carried label. It is computed by the
  core when the row is written and stored in a column of its own per
  index. The labels of fields outside the key are not part of it, so a
  viewer who may read some fields of a row still finds the row
  ([LABEL-37](08-labels-and-policy.md)). The declared and the derived
  confidentiality of a row have separate columns (LABEL-3).
- **STORE-74.** A row whose expiry has passed stays in an index until the
  expiry sweep removes it. A read skips it and counts it, and the sweep's
  stated lag bounds how many such rows a window can meet.
- **STORE-75.** A row that holds more than one reference stores, for each
  reference field, the link-carried label, the supplier's integrity, and
  the passer's requirement that DATA-12 and DATA-13 make part of the
  reference, wherever they differ from the row's.
- **STORE-7.** A field's value is stored once per row version: in its
  column or in the packed column, never both. No index stores a copy of the
  row.
- **STORE-8.** The `part` column says which partition holds the row. It is
  where the row is stored and which sequence numbers it uses. It is not a
  label, and no label is derived from it.

The packed column holds the fields that no view selects on:

```rust
// The packed column of one row.
struct Packed<'a> {
    layout: u32,       // identifier of a row in `layouts`
    fixed: &'a [u8],   // fixed-width fields, at offsets the layout gives
    var_ends: &'a [u32], // end offset of each variable-width field
    var: &'a [u8],     // variable-width fields, in layout order
}
```

- **STORE-9.** A layout is a stored list of field identifiers with their
  types and offsets. A row names its layout, so a decoder finds a field by
  its identifier through the layout and walks no schema. A change that adds
  a field adds a layout and rewrites no row.
- **STORE-81.** SQL `NULL` in a field column and a cleared presence bit
  in a packed record mean absence. A present `null` uses a non-NULL
  encoding with a distinct value tag and a set presence bit in a packed
  record. A value of type `T | null` is stored as a union whose first case
  is `null`. Apply this rule at every nesting depth. Key columns preserve
  the distinction even for a missing field (CORE-91). A reader uses
  the row's layout version when interpreting presence. An upgrade
  preserves missing fields as absent and never reinterprets their
  encodings as present nulls. An opaque value retains its bytes.
- **STORE-78.** A row is not limited to scalar fields. A nested record
  that is one field (DATA-68) is stored as one value in the packed column,
  and so is a tagged union and an array of values. A nested field with an
  identifier of its own is a field of the layout like any other: in a
  column of its own where a view selects or orders on it, and otherwise in
  the packed column (STORE-7). A nested field with a label of its own has
  its label beside it as any field's is (LABEL-3, LABEL-90).
- **STORE-76.** A variable-width value longer than a stated threshold,
  proposed at 512 bytes, is stored once in `blobs` under the hash of its
  bytes, with a count of the rows that hold it, and the row holds the hash.
  The store records the count format in `wide_blob_counts`. Before it sets
  that marker it checks that every count is below 2^60. A parked reader
  can read positions and values without the marker, because it never uses
  the counts. Promotion to a writer runs the same check before setting
  the marker. An unknown marker prevents both reads and writes. An ambiguous
  count stops the upgrade before any value can be reclaimed.
  The count starts at 2^60, so that it keeps its width as rows are added and
  removed. SQLite then writes only the page with the count, and a copy of a
  stored value writes none of its bytes. A smaller number was written by a
  version that counts from zero, and gets 2^60 added when a row more or less
  holds the value. Before a large copy the store widens the counts of its
  values in bounded transactions, leaving the holders unchanged. A version
  that counts from zero keeps a value without a holder at 2^60,
  and retention removes it. A change to another field of the row writes none
  of the value's bytes, to the table or to the log. The memory image holds
  such a value by its hash and not by its bytes, so a loaded relation's
  memory does not grow with its large values, and a change to one row copies
  no other row's large value. An operator that reads the field reads the
  bytes from `blobs`, and the space keeps the values read most recently in a
  cache that is counted against its memory budget (STORE-84). No pattern,
  query, or client can ask whether a hash is present. The address identifies
  the exact stored bytes. A store upgrade keeps those bytes readable under
  the original address for as long as a row, index or retained log entry
  refers to them. This includes the prior value of a deleted row.
- **STORE-82.** A bundle is stored as its canonical encoding and its
  modules, each a value in `blobs` under its hash, whatever its length. A
  module that two bundles list is stored once, and it is counted as held
  by each bundle that lists it. A plan's row holds its source record, and
  a bundle is kept while a source record names it. The bundle, the source
  records, and the debug sections are written in the transaction of the
  event that installs the plan. Opening a space, waking it, running a
  handler, and serving a subscription read no module and no bundle.
- **STORE-10.** Every fixed-width quantity in the stored format has a stated
  range. The encoder returns an error for a value outside the range, for a
  field identifier the layout lacks, and for any input the decoder would
  read as something else. Nothing is truncated.
- **STORE-11.** A decode error names the check that failed and the byte
  offset. Generated rows round-trip through the encoder and the decoder in
  both builds.

The small tables:

```sql
CREATE TABLE meta       (k TEXT PRIMARY KEY, v BLOB NOT NULL) WITHOUT ROWID;
CREATE TABLE partitions (part INTEGER PRIMARY KEY, principal BLOB NOT NULL,
                         position INTEGER NOT NULL);
CREATE TABLE layouts    (layout INTEGER PRIMARY KEY, relation INTEGER NOT NULL,
                         fields BLOB NOT NULL);
CREATE TABLE events     (ingress INTEGER PRIMARY KEY, principal BLOB NOT NULL,
                         target BLOB NOT NULL, retry_key BLOB,
                         batch INTEGER, outcome BLOB);
CREATE UNIQUE INDEX events_retry ON events (principal, target, retry_key)
  WHERE retry_key IS NOT NULL;
CREATE TABLE batch_log  (batch INTEGER PRIMARY KEY, record BLOB NOT NULL);
CREATE TABLE change_index (
  relation INTEGER NOT NULL, idx INTEGER NOT NULL, part INTEGER NOT NULL,
  vis INTEGER NOT NULL,  -- the index's visibility class for this entry
  key BLOB NOT NULL, position INTEGER NOT NULL, id BLOB NOT NULL,
  op INTEGER NOT NULL,  -- entered or left this key
  PRIMARY KEY (relation, idx, part, vis, key, position, id)
) WITHOUT ROWID;
CREATE TABLE blobs      (hash BLOB PRIMARY KEY,
                         refs INTEGER NOT NULL,  -- 2^60 and the holders
                         bytes BLOB NOT NULL);
CREATE INDEX blobs_unheld ON blobs (hash) WHERE refs = 1152921504606846976;
CREATE TABLE signers    (signer_id INTEGER PRIMARY KEY AUTOINCREMENT,
                         public_key BLOB NOT NULL UNIQUE);
CREATE TABLE upstream_watermarks (
  source_space     BLOB NOT NULL,
  export_key       BLOB NOT NULL,
  source_gen       INTEGER NOT NULL,
  source_batch     INTEGER NOT NULL,
  source_space_pos INTEGER NOT NULL,
  export_rev       INTEGER NOT NULL,
  next_clock_ms    INTEGER,
  authority_deps   BLOB NOT NULL,
  PRIMARY KEY (source_space, export_key)
) WITHOUT ROWID;
```

| Table | Holds | Meaning owned by |
| --- | --- | --- |
| `meta` | Format version, space identifier, generation, writer epoch, last batch number, space position, the reserved ingress bound, the history floor, a row count per index and visibility class | This module |
| `partitions` | Each user partition and its position | This module |
| `layouts` | Packed-column layouts | This module |
| `events` | Ingress identifiers, retry keys, outcomes | This module |
| `sender_rows` | Creating sender and current encoded byte count by lineage, relation and live row identifier | This module, for [SHARE-25](23-sharing-and-invitations.md) |
| `batch_log` | One record per batch | This module |
| `change_index` | Committed changes by the owner of the row, and by the key of each other index that a reader has named (STORE-95). Each partition has its own positions (STORE-43), so an entry names its partition. | This module, read by [07](07-queries-views-and-rules.md) and [12](12-across-spaces-and-servers.md) |
| `blobs` | Large values, each stored once (STORE-76), and the modules and encodings of bundles (STORE-82) | This module |
| `signers` | Interned ML-DSA-65 signing public keys for session-submitted event, `save`, and batch-seal signatures, independent of the event's acting principal (STORE-86) | This module, verified by [09](09-client-and-rendering.md) and [17](17-connection-and-compatibility.md) |
| `upstream_watermarks` | Each foreign export's last absorbed generation, source batch number, source space-partition position, durable export revision, next expiry or date-bucket bound, and transitive authority positions (STORE-87) | This module, read by [12](12-across-spaces-and-servers.md) |
| `labels`, `label_atoms` | The label dictionary | [08](08-labels-and-policy.md) |
| `policies`, `grants` | Declared policy, and the monotone plane of grants, revocations, and consumed claims | [08](08-labels-and-policy.md) |
| `plans` | Installed plans by hash, each with its source record and its debug section where it has them (STORE-82). The index `plans_header` holds the start of each executable with its lineage. If building the index exceeds the bulk commit limit, the store records `plans_header_too_large` in `meta` and reads the headers from the table on each open. | [03](03-compiler-and-plan.md) |
| `text_ops` | The committed edits of each text field: the row, the field, the version, the changes, and the position | [05](05-data-model.md) |
| `anchors` | Each stored anchor by the text field it names, with its offset and side | [05](05-data-model.md) |
| `pattern_refs` | Pattern references, interned: the pattern, the plan's hash, and the bound inputs | [05](05-data-model.md) |
| `instances`, `bindings`, `overrides` | Instances, their bindings, and redirected fields. A binding holds the map from each field of the consumer to the field of the provider it was matched to (DATA-34). | [05](05-data-model.md) |
| `outbox` | Effect requests not yet settled | [10](10-effects-and-agents.md) |
| `derived_<view>` | Rows of a derived relation | [07](07-queries-views-and-rules.md#derived-relations) |
| `search_<index>`, `search_rows`, `search_parts`, `search_stats`, `vectors_<index>` | Text indexes through FTS5, their row numbers, parts, and statistics, and vector indexes through sqlite-vec | [15](15-search.md) |

There is no table of superseded rows and no table of view checkpoints.
Prior values are in the batch log. The only durable state a view has is a
derived relation.

- **STORE-12.** The label dictionary, the policies, and the grants are
  written in the same transaction as the first row that uses them, and are
  read on open. A space that is closed and reopened makes the same decisions
  as before it closed (LABEL-2).

### Events

An event is one input to a space. Admission gives it an identity before it
runs.

- **STORE-13.** The server assigns each admitted event an _ingress
  identifier_: a 64-bit number, unique in the space, increasing in admission
  order. The store reserves identifiers in blocks. `meta` holds the upper
  bound of the reserved block, and a new block is reserved in a synced
  transaction before any identifier in it is handed out. After a restart the
  store continues above the stored bound. An identifier is therefore never
  given to two events, and admission costs no sync of its own. The bound is
  also written to the restore journal
  ([SERVER-48](11-server-host.md#configuration-deployment-and-backup))
  before an identifier of the block is handed out, so a file restored from
  a backup continues above every identifier given out after the backup,
  and no allocation of DATA-17 repeats.
- **STORE-14.** The acting principal of an event is the session's
  (LABEL-24). The target is an instance and a handler, and for a sub-pattern
  also the owning row (DATA-38).
- **STORE-15.** A client may attach a _retry key_ to an event. A retry key
  is compared only with keys of the same principal and the same target. An
  event whose principal, target, and retry key match a recorded event is a
  redelivery: the handler does not run, and the sender receives the recorded
  outcome. Its reason can be less exact than that of the first answer
  (CALL-14). The same key from another principal or for another target is a
  new action.
- **STORE-16.** An event with no matching record is a new action, whatever
  its content. Two events with identical arguments are two actions.
- **STORE-17.** An event carries the time its client created it. The server
  refuses an event created longer ago than the retry window, so an outcome
  that retention has removed is never the reason an old action runs twice.
  The client's time is used for this refusal, for the end of the window in
  which the event's record is kept, for the bound of
  [CALL-6](20-invocation-and-outcomes.md) on a time ahead of the server's
  clock, and for the age of an act on a space
  ([SPACE-25](21-spaces-and-membership.md)), and for nothing else.
- **STORE-18.** Admission makes at most one read of the store per event: a
  seek in the retry index for an event that carries a retry key not seen
  since the space woke. It is counted.
- **STORE-19.** An event's row in `events` is written in the transaction of
  the batch that ran it, with its outcome. An event that a rule or a
  cross-space delivery creates has no client to send it again, so it is
  written without an outcome in the transaction of the commit that caused
  it, and it runs in a later batch.
- **STORE-20.** An admitted event that was lost in a crash before its batch
  committed left nothing durable. Its ingress identifier is not used again.
  Its sender, having no acknowledgment, sends it again, and it is admitted
  as the store's records say: as a new action if no record exists.

### The sequencer

The sequencer is the one writer of a space. When it becomes free, the
server host passes it every event that is queued as one _batch_ in one call
to `submit`, up to the batch caps of
[SERVER-2](11-server-host.md#the-sequencers-queue): a number of events, the
bytes of their arguments, and the sum of their fuel. Each handler's fuel is
bounded (CORE-111), so the time one batch can take is bounded.

1. **Order.** The batch's events are ordered by ingress identifier.
2. **Run.** Each event's handler runs against the state its predecessors in
   the batch left. Its reads, writes, minted identifiers, allocator
   increments, and outbox entries go to an _overlay_ that belongs to the
   event.
3. **Decide.** When the handler returns, the kernel checks the event's
   commit (LABEL-21 to LABEL-23), the guards it stated on row versions, and
   each write through a reference (LABEL-46). If every check passes, the
   overlay is merged into the batch's state and the outcome is the handler's
   result. If a check fails, or the handler faults or runs out of fuel, the
   overlay is discarded and the outcome is a refusal.
4. **Derive.** After the last event, the executor applies the batch's
   combined change to derived relations, tests the rules that fire on the
   latest state, and computes the output changes of maintained views
   ([Queries, views, and rules](07-queries-views-and-rules.md)).
5. **Publish in memory.** The store builds a new root of the memory image
   at the _sequenced_ position.
6. **Write.** One database transaction writes everything the batch
   produced, and commits with one sync.
7. **Release.** The _durable_ position advances. Acknowledgments,
   deliveries to subscribers, outbox dispatch, and the events that rules
   created are released.

- **STORE-21.** A commit is never rolled back for a conflict. There is no
  read set to validate, because a handler runs against current state.
  Writes to different rows or columns both apply. Writes to the same column
  apply in batch order.
- **STORE-22.** A handler that must not overwrite a value the person did not
  see states a guard on the row version its event carries. A failed guard
  refuses that event only.
- **STORE-23.** Every effect of an event is in its overlay: row writes,
  removals, minted identifiers and their ordinals, increments of an
  allocator row, outbox entries, and rule firings. A refused or faulted
  event contributes none of them. It writes its outcome and nothing else.
  An event with a row that its table cannot hold is refused with
  `unsupported`. Such a row lacks a required field, or has a value of another
  type, a field that the table does not have, or not one visibility class for
  each index. An input whose value comes from a wish or from another instance
  has a label and no value in the row, which does not lack that field. If a
  later save gives the field no such source, the row keeps the label until a
  handler writes a value. If the save gives the required field a default, that
  is its value.
  The creation of an instance and a new binding of an input write rows too. A row
  that its table cannot hold refuses them with `unsupported`. No instance, binding
  or row is stored, and the server's log names the field. A first row that a later
  version of a root adds is left out in the same case, and the page of that root is
  refused.
- **STORE-24.** A batch is an optimization. Its rows, labels, refusals,
  outcomes, and the firings of rules that fire for each occurrence are those
  of the same events committed one at a time in the same order. A rule that
  fires for the latest state fires once for the batch (VIEW-64).
- **STORE-25.** A handler that reads a derived relation sees it as its
  predecessors in the batch left it. The executor applies pending changes to
  a derived relation before a handler in the batch reads it.
- **STORE-26.** The transaction of step 6 holds the batch's log record, its
  changed rows in every partition, its `sender_rows` and `events` rows, its
  change-index entries, its derived-relation rows, new dictionary entries,
  new `signers` rows (STORE-86), updated `upstream_watermarks` rows
  (STORE-87), policy and grant records, outbox rows, and the new positions.
  It is one transaction with one sync. Space-partition rows and
  user-partition rows of one event never commit apart. Wherever these
  modules count one sync for a transaction, two cases add more. When
  a checkpoint (STORE-52) has copied the whole write-ahead log into the
  database, the next transaction restarts the log, and SQLite may sync the
  log's new header before it syncs the transaction's own frames. A
  transaction that follows a refused or failed one can add two syncs
  (STORE-91). The binding counts every sync (STORE-54).
- **STORE-83.** The size of one commit is bounded, and the bound is set
  from the largest event: a batch that holds one event of the largest
  size, whose handler stores what the event carries, commits. Its bytes
  are written once in the table or in `blobs`, its index entries and its
  text index entries are written in the same transaction (SEARCH-16), and
  it has one sync. If the entries leave too little room, the commit keeps
  the rows and their entry numbers and unpublishes the affected indexes
  (SEARCH-17). A commit that passes the bound is undone whole, and
  its event is recorded as refused with the bound `commit-pages`
  ([CALL-29](20-invocation-and-outcomes.md#what-an-outcome-holds)). The
  events before it in the batch commit, and the space takes the next
  batch.
- **STORE-27.** Each transaction verifies the writer epoch it opened with
  (STORE-49) before it writes.
- **STORE-28.** Nothing a reader can see changes before the sync returns.
  If the transaction fails, the sequenced root is discarded, no event of the
  batch is acknowledged, and the space closes and reopens from its durable
  state. The senders still hold their events and send them again.
- **STORE-29.** A shared allocator, such as a counter that numbers orders
  for people to read, is a row that a handler increments. It is application
  data and is not the identity of anything. Its value carries the label of
  everything the handler read or branched on before the increment
  (LABEL-81), so a handler that has read a confidential row cannot advance
  a public sequence, at the creation of a row or anywhere else. A pattern
  that numbers rows of more than one confidentiality keeps a sequence for
  each.
- **STORE-30.** Nothing is written at a commit that is not listed in
  STORE-26. In particular no view output, template, diagnostic, or
  session-scope row is written.

### The batch log

The batch log has one record per batch. It is the only history the store
keeps.

| Part of a record | Content |
| --- | --- |
| Header | Batch number, the space's generation, the position each partition reached, the coarse time of the batch |
| Remote basis | For a batch admitted behind a freshness fence: each remote space, its generation, and the position its authority confirmed (XSPACE-34) |
| Events | For each event: ingress identifier, principal, target, the hash of the plan it ran under, arguments as admitted ([SHARE-6](23-sharing-and-invitations.md#an-invitation)) with their labels, where a large value is named by its hash (STORE-85), or no arguments for a call from another space, whose log has them (XSPACE-67), for a session-submitted event its `signer_id` (STORE-86) with the event or batch-seal signature and any gesture evidence and reconstructed labeled action render slice submitted with it (CLIENT-65, CLIENT-72; absent for an event no session sent, LABEL-99), the time it was admitted, the seed for randomness, and the outcome |
| Prior values | For each row the batch changed: relation, identifier, the header as it was before the batch, and each changed field as it was, or a mark that the row did not exist. When the sender charged for a key changes, the record names the sender before and after the batch, if any. A large value is named by its hash (STORE-76). |
| Plane records | Policy changes, grants, revocations, and consumed claims made in the batch |

- **STORE-31.** The state at any retained earlier position (that is, after a
  batch $B_{\text{base}}$) is rebuilt by applying `Prior values` backward
  from the head through only the batches $B > B_{\text{base}}$ (reading
  nothing of $B_{\text{base}}$'s own record, and reading current tables
  directly when no batch committed after $B_{\text{base}}$). Undo, a
  rehearsal branch, reviewed-render reconstruction (CLIENT-72), recovery, and
  a view that missed a few batches (VIEW-58) read prior values from here.
- **STORE-32.** Running the logged events again from a retained position,
  with their recorded times and seeds, reproduces the rows and labels of the
  head when the core uses the same data versions (CORE-113) and identity
  recipe (DATA-20). Only inputs are logged: a value recomputed from earlier
  records is not in a record. The log does not record data versions, and a
  core with later ones may compute other rows from the same events. So
  nothing that restores stored state depends on replay: undo, a rehearsal
  branch, and recovery read `Prior values` (STORE-31). A tool that compares a
  replay with the stored rows does so with the build that ran the events.
- **STORE-71.** Each event's entry names the hash of the plan it ran under,
  so a replay runs each event under the plan it had, across a plan upgrade
  ([Lifecycle and migration](13-lifecycle-and-migration.md), LIFE-13).
  For the retained replay window, an upgrade must preserve the ability to
  decode and execute each referenced plan under its recorded hash. If it
  cannot, it must refuse the upgrade before committing any changes. A
  recompile from the same source cannot substitute a different plan hash.
- **STORE-72.** A batch admitted behind a fence records its remote basis,
  in the batch's own transaction. Nothing of a batch is released before the
  batch is durable (XSPACE-12).
- **STORE-77.** An event that was admitted on evidence, such as an
  approval bound to a digest, is replayed against the evidence and the
  admission time its record holds. A replay asks for no new evidence,
  consumes no claim a second time, and reproduces the rows and labels the
  event first wrote.
- **STORE-33.** A row change costs the new bytes of the fields it changed
  once, in the table, and their prior bytes once, in the log record. The
  bytes written per row change are
  reported by the results script as four numbers: the row, its index
  entries, its change-index entries, and its share of the log record.
- **STORE-85.** A value of an event's arguments that is longer than the
  threshold of STORE-76 is stored in `blobs` when the event is admitted,
  and the log record names it by its hash. A row that the handler gives
  that value holds the same hash, so the bytes of a text that arrives in
  an event and is stored in a row are written once. The log record holds
  the value for as long as the record is kept: a trim releases it
  (STORE-64), and the bytes go when no row and no record holds them.
  Replay reads an argument's bytes from `blobs` by the hash in the record.
- **STORE-86.** Each ML-DSA-65 public key that signs a session-submitted
  event, an installing `save` (LIFE-66), or a batch seal in a space is
  stored once by key alone in `signers` under a monotonic `signer_id`,
  written in the transaction of the first batch that uses that key
  (STORE-26), while each event entry in `batch_log` continues to record its
  own acting `principal` (IDENT-9, IDENT-11). For every session-submitted
  event, `batch_log` names `signer_id` and stores the signature as a
  `COSE_Sign1` with a detached payload
  ([IDENT-1](22-identity-and-delegation.md#principals)), which names the
  algorithm that made it (or references the batch's shared seal signature
  for a sealed micro-frame chain), never repeating the 1,952-byte public
  key per event;
  an event that no session sent (LABEL-99) records no `signer_id` and no
  client signature. An entry that holds a signature alone, outside a
  `COSE_Sign1`, keeps its bytes: its record reads as the bytes it was
  written as, a replay copies it unchanged, and nothing verifies it.
- **STORE-87.** Each space persists its monotonic per-export `export_rev`
  in `meta` when a batch commits (never on a read). When a batch under
  sustained demand updates a local `interface_relation` row (VIEW-86) or a
  space-scoped cross-space derived relation from another space's export,
  the same transaction writes `(source_space, export_key, source_gen,
  source_batch, source_space_pos, export_rev, next_clock_ms,
  authority_deps)` into `upstream_watermarks` (STORE-26), where
  `source_batch` is the source's batch number for comparison against
  `history_floor` (STORE-44, STORE-64; never sent to clients),
  `source_space_pos` is the source's space-partition position (STORE-43),
  `next_clock_ms` is the earliest of any row `expiry` (VIEW-38) and any
  date- or time-bucket boundary (VIEW-31) read by the export (`NULL` when
  neither applies), `authority_deps` encodes `(space, generation,
  policy_pos, grant_pos)` for every transitive `authority_spaces`
  dependency (XSPACE-57), and `export_key` encodes the source instance,
  the export's permanent identifier, and the canonical digest of bound
  parameters. Keeping watermarks inside the consumer space's own file makes
  a backup and a restore of the space self-contained (SERVER-46, XSPACE-14).

### The memory image

The memory image exists for handlers and joins, where following a reference
has to be a memory read. It is loaded one relation at a time.

```rust
// One consistent state of a space's loaded relations.
struct Root {
    positions: Positions,                       // see Positions
    relations: PMap<RelationId, Arc<RelationImage>>,
}

struct RelationImage {
    by_id: PMap<RowId, Slot>,     // identifier to slot
    header: HeaderColumns,        // id, part, owner, conf, integ, exist,
                                  // link, expiry, version: one column each
    fields: Vec<Column>,          // one column per field
    orders: PMap<IndexId, OrderedIndex>,  // built on first use
}

enum Column {
    Fixed(PVec<Arc<[u8]>>),       // chunks of CHUNK_ROWS values
    Var(PVec<Arc<VarChunk>>),     // per chunk: end offsets and bytes
    Ref { target: RelationId, slots: PVec<Arc<[Slot]>> },
}
```

`PMap` and `PVec` are persistent structures: an update returns a new value
that shares every unchanged part with the old one. A slot is a row's place
in its relation's columns. `CHUNK_ROWS` is a constant that measurement sets,
proposed at 256.

- **STORE-34.** A commit builds a new root that shares every unchanged
  chunk with its predecessor and copies only the chunks that hold a changed
  value. The work of building a root is proportional to the rows the batch
  changed.
- **STORE-35.** A reader on any thread takes a reference to a root and
  reads it without a lock. The sequencer never waits for a reader, and a
  reader never sees a partly applied batch.
- **STORE-36.** A reference column holds its target's slot beside its
  target's identifier while the target relation is loaded, so following a
  reference is an array index. A handler, an operator, and a check in a
  loaded relation make no call into SQLite, with one exception: the bytes
  of a large value that the space's cache does not hold are read from
  `blobs` (STORE-76). Those bytes are named by their hash and do not
  change, so the read gives what the image's root holds whatever has
  committed since.
- **STORE-37.** A slot is not reused while the relation stays loaded. A
  removed row's slot is marked empty, so a root taken before the removal
  still reads the row.
- **STORE-38.** A relation is loaded when an operator needs a pass over it
  or a join needs to follow references into it. A keyed lookup or a window
  in a relation that is not loaded is answered by a SQLite index and loads
  nothing. Loading reads the relation's table once at a durable position,
  off the sequencer's thread where no handler is waiting for it, and applies
  the batches committed meanwhile before the relation appears in a root.
- **STORE-39.** An ordered index of a loaded relation is built the first
  time a window reads it and is kept current by each commit after that.
- **STORE-40.** A relation that no handler, join, or maintained view has
  read for a grace period is dropped from the next root. Its memory is
  released when the last root that holds it is released.
- **STORE-41.** The memory a loaded relation uses is a stated function of
  its rows and field widths, is reported per relation, and is held once
  however many views and parameter bindings read the relation.
- **STORE-42.** Each space's memory is allocated from an accounted arena of
  its own, so what a space holds is measured from outside the store.
- **STORE-84.** A space has a memory budget, and the memory it holds is
  bounded by what its sessions and its handlers read, and not by what it
  stores. A relation is loaded only where its image (STORE-41), with what
  the space already holds, is within the budget. A relation that is not
  loaded serves every window, every lookup by a key, every first-row
  aggregate, and every text search from its indexes (STORE-38, SEARCH-43),
  so a pattern whose reads are all of those forms runs in a space whose
  relations are never loaded. An operator that needs a pass over a
  relation that cannot be loaded is refused with the reason class
  `budget` ([CALL-14](20-invocation-and-outcomes.md#what-an-outcome-holds)).
  That refusal is not `busy`: sending the request again does not help, and
  the compiler has already named the operator to the author (VIEW-11). The
  budget's default holds the memory bound of the large-store targets
  ([Targets and measurement](01-targets-and-measurement.md)).

### Positions

A _position_ is a point in a space's order of commits.

- **STORE-43.** The space partition has a 64-bit position that advances by
  one for each batch that writes it. Each user partition has its own
  position, which advances for each batch that writes that partition
  (DATA-25). A row's `version` is the position, in its own partition, of the
  batch that last wrote it.
- **STORE-44.** The batch number orders all batches. It is used inside the
  store and is never sent to a client, because it counts writes in
  partitions the client may not see.
- **STORE-45.** A read names the positions it ran at: the space partition's
  and those of the user partitions it read. A viewer is told the position of
  a user partition only when the partition is its own.
- **STORE-46.** A space has a _sequenced_ position, of the last batch run,
  and a _durable_ position, of the last batch synced. Reads, deliveries, and
  acknowledgments use the durable position. Nothing outside the sequencer's
  own turn reads a sequenced root that is not yet durable, in this space or
  from another
  ([XSPACE-14](12-across-spaces-and-servers.md#two-commits)).
- **STORE-95.** Each write of a row has an entry in `change_index` under the
  owner of the row. A change of owner, partition, or visibility class records
  both the departure and the arrival. The entry
  serves undo and every reader that needs the changed rows of one collection.
  The key of a row in another index is recorded only from the time when a
  reader names that index, because each such entry costs every later write of
  the relation. For an index that nobody has named, and for a position before
  it was named, the change index does not reach back (VIEW-59). An index that a
  later plan defines differently has to be named again. The server itself names
  none yet: undo and the groups of a list read by the owner.
- **STORE-70.** A space has a _generation_, stored in `meta`. It is raised
  when the space's file is restored from a backup
  ([Server host](11-server-host.md), SERVER-46). A position means something
  only within one generation: a session, a mirror, and a remote basis each
  name the generation with the position, and a position
  of an earlier generation is refused.
- **STORE-47.** A read that uses both the memory image and SQLite runs at
  one position. It opens a read transaction, reads the positions from
  `meta` inside it, and takes the root registered for those positions. The
  store keeps the root of every position an open read transaction can show.
- **STORE-48.** A read does not pass through the sequencer and creates no
  event, apart from a `skip` read that drops a withheld contributor and
  owes the durable audit record of [VIEW-10](07-queries-views-and-rules.md)
  and [LABEL-84](08-labels-and-policy.md).
- **STORE-88.** Alongside the durable root of STORE-46, an open space may
  hold a speculative _live root_ in memory while one or more sessions have
  unsealed high-frequency micro-frame chains
  ([CLIENT-113](09-client-and-rendering.md)). The live root layers each
  active burst's verified speculative overlay on top of the durable root by
  copying only changed chunks (STORE-34), maintaining for each edited `Text`
  field an arrival-ordered list of provisional slices `(principal, target,
  burst_id, span_token, base_offset, coord_start, len)` anchored to
  `durable_root`'s `Text` version (`base_version`), where each newly
  inserted UTF-16 code unit in an action is assigned an immutable monotonic
  per-action creation coordinate `coord` (`0, 1, ...`, never reused or
  shifted when earlier, prefix, or interior characters are deleted in the
  same burst, with coalesced edits preserving the left-to-right sequence of
  surviving `(coord_start, text)` slices and zero-width deleted
  `(coord_start, len)` tombstones), and `span_token =
  Trunc128(HMAC-SHA256(space_mint_secret, "cf-text-burst-v2\0" ||
  abi(principal, target) || retry_key))` is a 16-byte opaque token derived
  from the space's durable mint secret
  ([SPACE-6](21-spaces-and-membership.md)) over the canonical acting
  `principal`, `target`, and retry key (`burst_id` or `client_event_id`)
  that hides `principal` and `burst_id` while distinguishing equal retry
  keys across principals or targets and surviving a disconnect or server
  restart (CLIENT-114). Entering a micro-frame into the live root via
  `apply_provisional` writes zero bytes to SQLite, `batch_log`,
  `change_index`, or `outbox`. One-shot reads (VIEW-10), rules (VIEW-63),
  and every read from another space (XSPACE-14) read the durable root alone.
  Durable sequencer batches always run against the durable root; every
  committed `Text` edit (whether from an ordinary `event`, a sealed burst,
  or a replayed burst under `client_event_id = burst_id`) records in the
  retained edit history of STORE-79 and `batch_log` its derived
  `span_token`, its left-to-right `(coord_start, text)` slices and deleted
  `(coord_start, len)` tombstones, and any `(span_token, coord, side)`
  provisional-span anchor carried by its changes. Under `DATA-82`'s
  connected anchor-group ordering (ordering each anchor group as a
  contiguous unit against independent insertions at the same offset by the
  earliest committed member of the group, and placing each anchored child at
  `(coord, side)` of its target `span_token`), live sealing and every
  post-disconnect or post-restart commit permutation converge to the anchor
  tree's exact character order (preserving commit order across independent
  groups, and relocating any orphan-child slices and their DATA-84 anchors
  in place when their target `span_token` commits late), `Text.version`, and
  anchors and no durable commit ever depends on an unsealed micro-frame.
- **STORE-89.** When a session seals an open micro-frame burst with an
  ML-DSA-65 batch signature ([CLIENT-115](09-client-and-rendering.md)), or
  recovers an expired or disconnected burst as a single ordinary `event`
  with `client_event_id = burst_id` and `sealed_burst = None` (or via
  `ReplayBurst` ahead of a second invocation, CLIENT-116, CALL-2), admission
  first checks any `after_burst_id` ordering predecessor on `(principal,
  target)`: if that earlier rotated burst is not yet admitted or settled,
  admission returns `busy` so same-target bursts always run in creation
  order, whereas once `after_burst_id` settles—even if `after_burst_id`
  settled as `Refused`—an independently valid successor burst proceeds
  without `CLIENT-47` cancellation. The sequencer then checks `(principal,
  target, retry_key = burst_id)` in `events_retry` (STORE-15) and, if
  unrecorded, commits the burst's coalesced writes against the durable root
  in one transaction with one sync (STORE-26, STORE-80), recording the
  `events` row under `burst_id`, the burst steps or coalesced argument, and
  the signature in `batch_log` and advancing the durable root. When a
  burst's seal deadline passes without a valid signature
  ([CLIENT-116](09-client-and-rendering.md)), the space drops only that
  expired burst's overlay from the live root in memory (preserving any newer
  rotated burst on its own per-burst chain, and dropping all open bursts of
  the session when the session ends or equivocates) with zero SQLite reads
  and zero syncs.

### Durability

- **STORE-49.** At most one server process writes a space's file. While open
  in writer mode (STORE-57, STORE-90), it holds an operating-system writer
  lock beside the file and increments a writer epoch in `meta` when it
  acquires writer mode. A second writer fails to take the lock, and a
  transaction from a writer with a stale epoch fails.
- **STORE-50.** The database uses write-ahead journaling with
  `synchronous = FULL`. On macOS it sets `fullfsync` and
  `checkpoint_fullfsync`. On every platform the binding names the sync call
  it makes, and a test confirms on the reference machine that the call
  reaches stable media (TGT-10).
- **STORE-51.** An acknowledgment is sent after the sync of the transaction
  that holds the event's outcome has returned. What is durable at that
  moment is everything STORE-26 lists.
- **STORE-52.** The store checkpoints the write-ahead log itself, in passive
  mode, on a connection that is not the sequencer's, whenever the log passes
  a stated size and when the space parks. Automatic checkpointing is off, so
  no commit pays for a checkpoint. The log's size has a stated bound, and a
  test holds it across 100,000 commits.
- **STORE-92.** All spaces of a server share a disk, and a disk serves a
  limited number of requests a second. A large write goes to it in portions,
  so that a commit waits for one portion and not for the whole write. This
  holds for two writes:
  - Copying the log into the database file. A portion is at most 32 places in
    the file and at most 1 MiB. At most one such portion of the whole server
    is being written at a time.
  - The log of a commit that is larger than 1 MiB. A portion is 1 MiB.

  Before each portion the writer waits for the commits of up to 1 MiB, in any
  space, that wait for their sync at that moment. It does not wait for later
  ones, and for 50 milliseconds at most. Otherwise a space with many small
  commits could keep its log from being copied until the log is full, and its
  commits would then wait for the whole copy. A portion that the disk refuses
  fails the copy or the commit. Writing in portions makes nothing durable and
  replaces no sync. It needs `sync_file_range()`. On systems other than Linux
  the disk gets a large write all at once.
- **STORE-93.** The system reports a page that the disk did not take only once,
  and possibly to a later copy of the log than the one that wrote the page. After
  such an error the next copy starts at the beginning of the log again, and reads
  take every page that the log has from the log. An open connection can still
  have the page's old content in memory, so the store refuses its first write or
  copy after the error reached it, and all later ones. The server then closes the
  space and opens it again ([SERVER-64](11-server-host.md)), without the pages
  and rows that it had in memory. Until then a read can find the old content, and
  a commit that started before the store knew of the error can keep it. Other
  errors of a copy, such as a full disk, lose nothing and refuse nothing: the log
  keeps its pages, and commits go on until it is full (STORE-52).
- **STORE-94.** A transaction that finds 24,576 pages or more in the log copies
  what is left and empties it. While a read or a copy is running, it goes on
  instead, as long as the log cannot pass 36,864 pages with it. A batch of
  events may write 12,288 pages, the most that STORE-83 allows, so it goes on
  only below 24,576 pages. An ordinary step of a text index merge
  may write 512 pages and goes on below 36,352. A retry for a single term
  uses the batch budget. A transaction that passes its bound
  fails before it writes the page. At 12,288 pages or more, a queued
  event larger than 32 KiB, such as a batch of an import, waits outside the
  space's turn for a copy of the log, so that
  the events of other sessions go on. Later events of its own session wait behind
  it and keep their order, within the bounds that
  [XSPACE-66](12-across-spaces-and-servers.md) sets for events that wait. The
  event waits until a copy has left almost nothing, and for three copies at
  most: one that was already running, one of the rest, and one of what others
  wrote meanwhile. Then it copies what is left in its turn. If a read still
  keeps the log from being emptied, the event starts with the log as it is.
  While a copy runs, the space's maintenance waits too if the log is full,
  because merges of the text index would take the room from the small events, or
  if few reserved admissions are left, because a reservation waits for the copy.
  Merges also wait while a read runs and the log is full. The queue counts
  the bytes of the arguments, paired data, session values, evidence, dependency
  identifiers, client event identifier and signature, plus 512 bytes. The log
  never has more than 36,864 pages. A server refuses to open a longer one, so it
  can open each log that another version leaves behind. This holds for the events
  in a space's queue. Rules, merges and events on a branch do not wait outside
  the turn.
- **STORE-96.** A read keeps the log from being emptied until it has ended. A
  read that can take long and does not hold its space's turn can therefore be
  ended by a commit. Its result is then an error of its own, whatever it has
  gathered, and it can start again. A transaction tells such reads to end if it
  finds 18,432 pages in the log and they have run for 100 ms, and does not wait
  for them. A transaction without room lets no new read start, gives those that
  run 100 ms, tells them to end, and waits until they have. A read asks whether
  it has to end before each statement and after each 1,000 steps of one. A
  large event first waits outside the turn, for at most 30 seconds, until the
  reads have ended that run when it finds the log full. The history is not
  trimmed while such a read runs (STORE-64). Other reads are short or hold the
  turn. A commit without room waits up to 30 seconds for them and then fails,
  and nothing ends them, so a read that was ended gets through as one of these.
- **STORE-53.** Every connection sets a busy timeout. A read transaction
  lasts for one request, so no reader holds the log back indefinitely.
- **STORE-54.** The binding counts rows read, rows written, pages read,
  bytes written, transactions, and syncs where they happen. A figure the
  store reports is read from these counters and is never an estimate
  computed from the data.

### Parking and waking

A space parks when it has no session, no maintained view, no upgrade under
a follow in progress
([FOLLOW-17](25-releases-and-following.md#learning-of-a-release)), and no
rule due within a grace period.

1. The sequencer finishes its batch, so the durable position equals the
   sequenced position.
2. The store checkpoints the write-ahead log and restarts it, leaving the
   file in place. The log is truncated only for an export or an archive, so
   the first commit after a wake pays no sync to create it (T-STORE-2).
3. The store writes the space's entry in the server's directory of parked
   spaces: the time its next rule is due, and the spaces whose commits its
   rules watch.
4. The store closes every connection, releases every root, drops the
   space's arena, and releases the lock.

- **STORE-55.** A parked space holds no memory of its own and no open file.
  State the process shares among spaces, such as a plan loaded by its hash,
  may stay.
- **STORE-56.** A park writes nothing for a view. A view is answered by an
  index or by a derived relation, and both are already durable.
- **STORE-57.** `open_space` is the one place that wakes a space. A host
  does not open the file first. A writer wake takes the writer lock and
  increments the writer epoch (STORE-49), opens the database, reads `meta`,
  and loads nothing else until a request needs it (whereas a read-only wake
  defers writer acquisition under STORE-90). Neither mode compiles a plan,
  replays a log record, or rebuilds an operator.
- **STORE-58.** The pages a wake reads are bounded and are the same whatever
  the space's history holds.
- **STORE-59.** A wake that fails at any step leaves the space parked: no
  lock held, no connection open, nothing in memory. A retry starts from the
  beginning.
- **STORE-60.** A rule can come due in a parked space. The directory entry
  of step 3 is what the server host reads to wake it
  ([Server host](11-server-host.md)).
- **STORE-90.** When a parked space is opened solely to serve a read or an
  upstream probe/catch-up read ([XSPACE-60](12-across-spaces-and-servers.md))
  and has no queued write or dirty watermark of its own, `open_space` opens
  it in read-only mode: it reads `meta` and the requested index or
  `change_index` pages inside a read transaction without taking the writer
  lock, incrementing the writer epoch, or performing a sync. When a
  read-only open space receives its first writing turn (including a
  downstream consumer catching up under sustained demand such as a
  maintained subscription, a rule wake, or SERVER-63's budgeted hub turn,
  whereas a one-shot `read` or `subscribe` with `once` performs zero durable
  catch-up or watermark writes across the chain under XSPACE-60, promoting
  only a space that owes a durable `skip`-read audit record under VIEW-10 and
  LABEL-84), it promotes to writer mode by taking the exclusive writer lock,
  re-reading `meta` to verify positions, and bumping the writer epoch of
  STORE-49 before running the sequencer.

### Recovery

SQLite's journal makes each transaction atomic. The store adds the checks
around it.

| Crash point | State after reopening |
| --- | --- |
| After admission, before the batch's transaction | Nothing of the batch is durable. Its ingress identifiers are not reused. Senders send again. |
| Inside the batch's transaction | The store discards the unfinished transaction, including frames of the write-ahead log that are missing, partly written, or complete and damaged. Every earlier commit is readable. The synced record of STORE-62 tells such a transaction from damage to a commit that was acknowledged. The same holds after a refused transaction: its frames are removed from the log before the next transaction writes there, or when the space opens. |
| After the sync, before the acknowledgment | The outcome is recorded. A redelivery with the retry key returns it. |
| After the sync, before a rule's event ran | The event is in `events` with no outcome and is queued again in ingress order. |
| After the sync, before deliveries | A subscriber resumes from its cursor ([07](07-queries-views-and-rules.md#output-deltas)). |
| During a block reservation | The stored bound is the old one or the new one. Both are above every identifier handed out. |
| During a checkpoint | The log and the file are consistent, by SQLite's rules. |
| During a park, at any step | The space opens as after a clean close, or as after a crash while idle. |
| During the backfill of a derived relation | The backfill resumes from the progress it recorded in its last transaction. |
| During a trim | The history floor is the old one or the new one, and no record above the floor is missing. |

- **STORE-61.** The store has a named fault point at each row of this
  table. A test kills the process at each point, reopens the database, and
  checks that every acknowledged event is present, that no unacknowledged
  event is partly applied, and that the next event gets an unused ingress
  identifier.
- **STORE-62.** Damage to a commit that was synced is an error and is not
  skipped. A damaged or incomplete last commit that nothing shows to have
  been synced is discarded, and every earlier commit stays readable. Either
  of two things shows that a commit's sync returned:
  - The _synced record_ covers it. This is a small checksummed file beside
    the database, named with the suffix `-synced`. It holds the salts of the
    write-ahead log's current cycle and the end of the last synced commit.
    The store writes it after each commit's sync returns and before the
    acknowledgment. A log that has a header and ends before the recorded
    position is damaged too.
  - A later frame of the same cycle follows the commit's last frame in the
    log. The store syncs each commit before it writes the next.

  When the synced record is missing or fails its checksum, a complete damaged
  frame in a commit is an error. An incomplete last frame is discarded, and so
  is everything from a zero page number on, which is how the store marks a
  failed commit that it cannot cut from the log. A record that cannot be read
  is an error. A writer creates the record, and syncs it and its directory
  entry, before its first commit.

  A copy of a space's files holds the database, its log and the record from
  one moment. A log copied before a commit that the record covers looks
  damaged, and the store refuses it. Removing the record accepts such a log,
  without the commits it lacks.
- **STORE-91.** A commit writes the synced record without syncing it, so a
  commit still performs one sync. A checkpoint syncs the record after it has
  chosen the frames to copy and before it copies any of them, so the database
  file never holds part of a commit that recovery could discard. A commit
  whose record cannot be written has an unknown outcome, and reopening the
  store recovers it. When a refused or failed transaction has left frames in
  the log, the next transaction first moves the record back to the end of the
  last commit and syncs it, then cuts the frames and syncs the log. Two losses
  remain unreported:
  - Power fails before the operating system writes out the record, and the
    frames of the newest synced commits are damaged in a way that leaves no
    later frame as evidence or hides where a commit ended.
  - The log is missing or empty, or nothing of its last cycle can be
    recognized. A checkpoint also leaves the log empty.
- **STORE-63.** On open the store checks that the positions in `meta` and
  `partitions` equal those of the last record in `batch_log`. A full
  integrity check of the file runs on a schedule and not on a wake, because
  its cost grows with the file.

- **STORE-79.** Each committed edit of a text field is a row of
  `text_ops`, written in the batch's transaction with the row's new text,
  version, and `span_token` slice coordinates and tombstones (DATA-82,
  STORE-88). The store keeps a field's edits for at least the retention
  window of the batch log, and an edit stated against an earlier version
  than the oldest kept is refused as stale. Recovery needs nothing of this
  table that the batch log does not hold.
- **STORE-80.** Several edits to one text field in one batch write the
  row's text once. The row holds the whole text, and the cost of a commit
  grows with the text's length, which the shared-note workload measures.

### Retention

Every table that only grows has a rule that shortens it.

- **STORE-64.** The space has a _history floor_: the oldest batch whose
  record is kept. A trim advances the floor by age on SERVER-16's clock
  (never by batch count alone, and never past any batch $B > B_{\text{render}}$
  needed under STORE-31 by an open session's `render_seq` delivery no older
  than `render_validity_ms`, CLIENT-68, so another principal's private writes
  cannot take away the state that the record of a refusal holds, and never past
  the oldest batch that sent a request which has not expired and whose answer
  is not applied, since the answer runs in the plan that this batch records)
  and removes,
  in bounded transactions off the commit path, the `batch_log` records,
  `change_index` entries, and `events` rows older than the history window,
  the `blobs` rows nothing holds any longer, and any `signers` rows
  referenced by no retained `batch_log` record and no active session (never
  reusing a trimmed `signer_id`). The database uses incremental vacuuming,
  and a trim returns the pages it freed, so the file shrinks when its
  content does. No event and no query waits for a trim that it caused. A trim
  starts after the turn that finds old history, when nobody has used the space
  for a second. A space that is always in use gets one short trim each second.
  A trim that cannot go on comes again a minute later, also if nobody uses the
  space.
  The expiry of a request bounds how long it holds the floor,
  also in a space that no connector serves. An answer whose batch is gone does
  not run and settles alone. A row that waits for it takes the error of an
  expired request, so its view can ask again.
  The history window is 30 days unless the deployment states another. A
  removed row, an earlier value of a field and the rows of a removed instance
  leave the space's file when the window has passed. An open branch keeps the
  history that it began from, and the owner's list of branches says so.
- **STORE-65.** Both the retry window and `render_validity_ms`
  ([CLIENT-68](09-client-and-rendering.md)) are
  no longer than the history window, so an outcome is kept for as long as
  STORE-17 lets its event arrive, and the state that a delivery showed is kept
  for the record of a refusal (CLIENT-72) throughout `render_validity_ms`,
  independent of private activity in other partitions.
- **STORE-66.** An integrity record is removed from the dictionary when no
  stored row and no retained log record refers to it. Confidentiality
  classes are kept.
- **STORE-67.** A consumer that asks for changes from below the floor is
  told so, and reads the current state.
- **STORE-68.** A test runs each retention rule and checks the bound on the
  file's size at a steady write rate.

## Failure modes this design rules out

| Failure | Prevented by | Found by | Evidence |
| --- | --- | --- | --- |
| The identity of an event comes from a counter in memory, so a new action after a restart repeats an earlier identifier and replaces its row | STORE-13, STORE-16, STORE-20 | T-STORE-4 | B-076 |
| Each event is its own transaction and sync, and a batched commit exists that only seeding uses | STORE-24, STORE-26 | T-STORE-1, T-STORE-2 | C-106, A-061 |
| The space-partition rows and the user-partition rows of one event commit in separate transactions, and the user-partition changes never reach the views | STORE-26, VIEW-21 | T-STORE-3 | C-107 |
| A commit called durable syncs without flushing the drive's cache, and two stores are compared with different sync calls | STORE-50, STORE-51, TGT-10 | T-STORE-7 | C-108, A-014, A-067 |
| The write-ahead log is never checkpointed and grows to hundreds of megabytes, and no busy timeout is set | STORE-52, STORE-53 | T-STORE-8 | C-109 |
| One space imports, the disk gets a thousand page writes at once, and a commit in another space waits behind them | STORE-92 | T-STORE-32 | |
| A person saves into a space while a batch of an import waits there for the log to be copied, and waits as long as the batch | STORE-94 | T-STORE-34 | |
| Somebody reads a long view, the log cannot be emptied meanwhile, and a person who saves waits for the read | STORE-96 | T-STORE-36 | |
| The disk loses a page of the database file, a later copy hears of it, and the log is discarded because the copy after that one succeeds | STORE-93 | T-STORE-33 | |
| One row write touches five tables and stores the row's bytes several times, in a history table, in each index, and in a postings table | STORE-7, STORE-26, STORE-33 | T-STORE-2 | C-110, A-026 |
| History, postings, and log tables grow without bound | STORE-64 to STORE-68 | T-STORE-15 | C-111 |
| A table called a log holds counts and cannot rebuild what it logged | STORE-31, STORE-32 | T-STORE-14 | C-112 |
| The fields a view filters and orders on are inside an opaque row blob, so every read fetches and decodes whole relations, once per row across a foreign-function boundary | STORE-4 to STORE-6, STORE-36, STORE-38 | T-STORE-9, T-STORE-18 | C-113, A-012 |
| What derived state is durable, and what a wake costs as data grows, is not stated. A checkpoint holds base rows, so a wake runs the view again. | STORE-56 to STORE-58, VIEW-20, VIEW-60 | T-STORE-12 | C-114, C-129, A-009 |
| Three store implementations exist. Tests, the runtime, and benchmarks each use a different one, and the engine branches on which it has. | STORE-1 | T-STORE-20 | C-115 |
| A custom store is built before a measurement asks for it, changes memory before its write succeeds, and has crash windows no test covers | STORE-3, STORE-28, STORE-61 | T-STORE-13, T-STORE-19 | C-116, A-025, A-030 |
| The store assumes one process and does not detect a second writer, and no test injects a fault | STORE-49, STORE-61 | T-STORE-13, T-STORE-16 | C-117 |
| A reported byte count is an estimate | STORE-54 | T-STORE-2 | C-118 |
| An incomplete last log frame makes every earlier commit unreadable | STORE-62 | T-STORE-13 | B-079 |
| A power loss during a commit's sync leaves a complete but damaged last frame, and the space cannot be opened | STORE-62 | T-STORE-13 | |
| Recovery drops an acknowledged commit because its damaged frames look like an unfinished write | STORE-62, STORE-91 | T-STORE-13 | |
| A hand-built hash, keystream cipher, or witness check is added to the store. A witness with no key is counted on a digest anyone can compute. | STORE-2 | Review of any change to STORE-2 | B-080, B-085, B-086, B-087, C-116 |
| An encoder writes a field at its position while the decoder looks it up by identifier, or truncates a sequence number that does not fit its field | STORE-9, STORE-10 | T-STORE-17 | B-081, B-082 |
| Every decode failure reports the same message | STORE-11 | T-STORE-17 | B-083 |
| An allocation made by a handler survives the handler's fault | STORE-23 | T-STORE-6 | A-006 |
| The partition a row is routed to is copied into the row's label | STORE-8 | T-STORE-3 | A-008 |
| A caller opens the store before the component that decides how to wake, so the wake path depends on the caller | STORE-57 | T-STORE-12 | A-010 |
| A wake that fails part way leaves a space that looks open | STORE-59 | T-STORE-12 | A-016 |
| Parking closes the file and leaves loaded rows and operator maps in the heap | STORE-42, STORE-55 | T-STORE-12 | A-018 |
| Derived values and screen nodes are stored as rows at every commit | STORE-30 | T-STORE-2 | A-034 |
| A member's private row shares the space's sequence numbers, so others can count it | STORE-43 to STORE-45 | T-STORE-3 | A-052 |
| A label's meaning is held in memory only, and an authorized reader is refused after the database is reopened | STORE-12 | T-STORE-11 | B-071 |
| A file restored from a backup hands out an identifier a second time, so an outside reference resolves to another row | STORE-13, SERVER-48 | T-SERVER-14 | D-004 |
| A replay cannot reproduce an event that was accepted on evidence, because the record holds only its arguments | STORE-77 | T-STORE-22 | D-005 |
| An index led by confidentiality alone walks every row whose existence, key, or reference is withheld, or hides a row some of whose fields the viewer may read | STORE-73 | T-STORE-24 | D-022 |
| A reader follows an index whose changes nobody recorded, and takes no entries for no changes | STORE-95 | T-STORE-35 | Review |
| Catch-up reads one partition's changes at another partition's position | The `part` column of `change_index` | T-VIEW-7 | D-022 |
| A change to one small field of a row rewrites its large field into the table and the log, and a trim never shrinks the file | STORE-76, STORE-64 | T-STORE-23 | D-027 |
| The first commit after a wake pays a second sync to create the log | Parking step 2 | T-STORE-2 | D-027 |
| A row with two references has one link label for both | STORE-75 | T-DATA-5 | D-028 |
| Every signed event repeats a 1,952-byte ML-DSA-65 public key in `batch_log`, or an unsealed micro-frame writes unsigned rows into SQLite and forces a compensating transaction on disconnect | STORE-86, STORE-88, STORE-89 | T-STORE-30, T-STORE-31 | |
| Waking parked upstream spaces for a read bumps each space's writer epoch and forces a sync per space | STORE-90 | T-STORE-31 | |

## Tests

Every test here that checks a property of a running store checks it again
after the database is closed and reopened.

- **T-STORE-1. A batch equals its events.** Generated events are committed
  as one batch and one at a time. The rows, labels, refusals, outcomes, and
  rule firings are identical.
- **T-STORE-2. Counts at commit.** One hundred queued events perform one
  transaction and one sync, and so does the first batch after a park and a
  wake. Either batch may take a second sync if it restarts the write-ahead
  log (STORE-26), and never a third. The count is taken for the batch as a
  whole:
  the rows it writes to relation tables equal the sum of its handlers' own
  writes, and beside them it writes one log record in all and one `events`
  row for each event. Index entries and change-index entries are counted
  apart. Bytes written per row change are
  reported as STORE-33 says, from the binding's counters. No table outside
  STORE-26 is written.
- **T-STORE-3. Partitions.** An event that writes a space-partition row
  and a user-partition row is killed at every fault point. Both rows are
  present or neither is. Another user's position does not change. A view
  that reads the user-partition row receives its change.
- **T-STORE-4. A retry and a new action.** Two sends of the same content
  create two rows. Redelivering the first after a reopen returns its
  recorded outcome and writes nothing. A new action after a reopen leaves
  every earlier row in place. The process is killed at each point of
  admission and of block reservation, and no ingress identifier repeats.
- **T-STORE-5. Retry scope.** A retry key sent by another principal, or to
  another target, runs as a new action. An event older than the retry
  window is refused.
- **T-STORE-6. A fault leaves nothing.** A handler mints identifiers,
  increments an allocator row, enqueues an outbox entry, and then faults, or
  runs out of fuel, or is refused by the commit check, or writes a row that
  its table cannot hold. The next event sees the allocator and the ordinals
  as they were.
- **T-STORE-7. Sync.** On the reference machine, the sync the binding makes
  reaches stable media. On macOS the pragmas of STORE-50 are set on every
  connection.
- **T-STORE-8. Bounded log.** The write-ahead log stays under its bound
  across 100,000 commits, with read transactions of the length a request
  takes (STORE-53) open on other connections throughout.
- **T-STORE-9. Window reads.** A window of 50 through an index reads a
  number of rows and pages proportional to 50 at 100, 1,000, and 10,000
  rows, and decodes no row it does not return. The page after any row reads
  in proportion to its size too and sorts nothing: ascending and
  descending, with one key and two, where rows share a value across the end
  of a page, and where no row, some rows, or every row lacks the key.
- **T-STORE-10. Snapshots.** Readers on other threads read while the
  sequencer commits. Each reader's result equals the state at the position
  it names. No reader observes a position that is not durable. The
  sequencer's commit time is the same with zero and with 64 readers.
- **T-STORE-11. Reopen.** The label dictionary, policies, and grants give
  the same decisions after a reopen (T-LABEL-3).
- **T-STORE-12. Park and wake.** After a park the process holds no memory
  for the space, by the arena's accounting and by the process's own
  measure, and no file descriptor. A wake reads the same number of pages at
  three history sizes, and every row it decodes is counted. A wake that is
  made to fail at each step leaves the space parked.
- **T-STORE-13. Crashes.** The process is killed at each fault point of
  STORE-61 and the conditions there are checked. The write-ahead log is cut
  at every byte offset of its last frame, and every earlier commit is
  readable. Each frame of the last commit is damaged in turn. With the synced
  record from before that commit's sync returned, the commit is discarded and
  every earlier commit is readable. The open is refused, and the log is
  unchanged, with the record from after the sync, with a later commit in the
  log, and with no readable record.
- **T-STORE-14. The log rebuilds.** Applying prior values backward from
  the head to a position gives the rows and labels a snapshot taken at that
  position holds. Running the logged events forward from that position
  gives the head, across a plan upgrade in between. A tail batch whose
  dependency did not become durable is discarded on open, and one whose
  dependency did is kept. A position of an earlier generation is refused.
- **T-STORE-15. Retention.** Each rule of STORE-64 to STORE-66 runs. The
  file's size is bounded at a steady write rate. A consumer below the floor
  is told so.
- **T-STORE-16. Second writer.** A second process that opens the space
  fails. A transaction from a connection with a stale writer epoch fails
  and writes nothing.
- **T-STORE-17. The packed column.** Generated rows round-trip in both
  builds. The encoder rejects a value outside a field's range and a field
  the layout lacks. A decoder given a truncated or altered row reports
  which check failed. A row written under an old layout is read under a new
  one.
- **T-STORE-18. The memory image.** A two-hop walk over 2,000 loaded rows
  makes no call into SQLite. Building a root after a one-row write copies a
  bounded number of chunks at 100 and at 100,000 rows. Bytes held after a
  relation is dropped return to the level before it was loaded. Two views
  and ten parameter bindings over one relation hold it once. An operator
  that reads a large field of 100 loaded rows twice reads `blobs` 100 times
  and makes no other call into SQLite, and one that reads no large field
  makes none.
- **T-STORE-19. A failed write.** The transaction of a batch is made to
  fail. No reader sees the batch, no event is acknowledged, and the space
  reopens at its durable position.
- **T-STORE-20. One store.** The recomputation test of
  [Verification](14-verification.md) and every test in this list run
  against the file-backed store. The source tree holds no second store.
- **T-STORE-21. The image in the browser build.** The memory image's tests
  of T-STORE-18 pass in the WebAssembly build. That build links no SQLite
  binding.
- **T-STORE-22. Replay with evidence.** An event accepted on an approval
  bound to a content digest is replayed after a reopen. The replay writes
  the rows and labels the event first wrote, and no approval is asked for
  or consumed again.
- **T-STORE-23. Large values.** A row with a 16 KiB field has one of its
  other fields changed 1,000 times. The bytes written to the table and to
  the log do not grow with the large field, the memory image copies no
  other row's large value, and after the row is removed and the history is
  trimmed the file returns to a stated size. In paired worlds that differ
  only in whether a withheld row holds the same bytes, every observation
  of a viewer is the same. After a store format upgrade, resolve the plan
  by the hash in the deletion event and rewind to the preceding batch.
  Check the original plan bytes, large value and logged blob address.
- **T-STORE-25. Edits of a text field.** After a crash at each step of a
  commit that holds edits, the text, the version, the kept edits, and the
  anchors agree with each other and with the batch log. Fifty edits to one
  field in one batch write its row once. An edit against a version older
  than the oldest kept edit is refused, and one against the oldest kept is
  accepted.
- **T-STORE-24. Visibility classes.** A relation holds 5,000 rows whose
  existence, order key, or reference is withheld from a viewer and 50 the
  viewer may read. A window of 50 through each index reads a number of
  entries proportional to 50. A viewer who may read one field of a row and
  not another finds the row.
- **T-STORE-26. Bundles.** Two saved versions of a pattern that differ in
  one of five modules store six modules. A bundle whose stated hash for a
  module differs from the module's bytes is refused. Opening the space,
  waking it, an event to a verb of the pattern, and a subscription's first
  screen read no page that holds a module, by the count of pages read.
  After a kill between a save's compile and its commit, the space holds
  the earlier plan and the earlier bundle, or the new plan and the new
  bundle, and never one of each.

- **T-STORE-27. The size of a commit.** An event of the largest size,
  whose handler stores 1,000 records with their text, commits with one
  sync, and a restart finds every row and every text index entry. An
  event whose handler would change more pages than a commit may is
  recorded as refused with `commit-pages`, no row it wrote remains after
  a restart, the event before it in the same batch is committed, and the
  next batch commits.

- **T-STORE-28. Memory by what is read.** A space holds one relation of
  1,000,000 rows with 10 GB of large values. A session subscribes to a
  window, to the rows of one key, and to the first rows of 50 groups, a
  handler looks up 1,000 rows by a key, and a text search runs. The
  relation is not loaded, the space's arena stays within the budget
  throughout, and the same requests against 1,000 rows use the same memory
  to within a stated margin. An operator that needs a pass over the
  relation is refused as `budget`, and the space answers the next request.
- **T-STORE-29. An argument's bytes are written once.** An event carries a
  text of 1 MiB that its handler stores in a row. The bytes the commit
  writes to the table, to `blobs`, and to the log hold the text once. After
  a restart, replay of the log gives the same row. After the row is
  removed, the value stays while the log record is kept, and goes at the
  trim that removes the record.
- **T-STORE-30. Interned signers and sealed bursts.** One device ML-DSA-65
  key opens two sessions in one space—one acting as the person and one
  acting as the person's profile (IDENT-9, IDENT-11)—commits 100 signed
  discrete events across both sessions, and seals a burst of 32 text
  micro-frames. `signers` holds one row for the shared signing public key
  while `batch_log` records each event's distinct acting `principal` beside
  that `signer_id` without repeating the 1,952-byte key, the 32-frame seal
  writes the text row once with one sync and one batch signature, replaying
  the log after a reopen reproduces the exact rows, versions, and labels,
  and trimming `batch_log` past those batches after the sessions close
  removes the unreferenced `signers` row without reusing its `signer_id`.
- **T-STORE-31. Speculative live root, revert, and read-only wakes.** Session
  A streams 10 unsealed micro-frames into a space while Session B commits a
  signed discrete event to another row and a cross-space reader reads the
  space. The cross-space reader and SQLite hold Session B's commit and zero
  bytes of Session A's unsealed frames (`syncs` equals 1, for B alone).
  Session A's seal deadline expires: the live root drops A's overlay with
  zero SQLite reads and zero syncs, leaving B's durable row intact. A
  parked upstream space $C$ and consumer $B$ with stored
  `upstream_watermarks` are opened for a read-only probe (`syncs` equals 0
  and writer epoch unchanged on both); when $C$ has new matching rows, $C$
  stays at 0 syncs and unchanged writer epoch while $B$ promotes to writer
  mode once to commit its updated `interface_relation` and
  `upstream_watermarks` rows, which survive a close and reopen.
- **T-STORE-32. Portions.** A commit with a log above 1 MiB, and a copy of
  the log into more than 32 places, fail if the disk refuses a portion, and
  the earlier state stays. Without the fault both succeed, and the database
  file alone then holds the rows. Counters show that each sync of a small
  commit is announced, that one of a large commit is not, and that a copy into
  100 places takes three portions. A portion waits for a commit that waits for
  its sync, for no later one, and not longer than 50 milliseconds. The
  portions of several copies do not overlap, and each looks for commits after
  the one before it has ended.
- **T-STORE-33. A lost page.** A copy that a reader's snapshot ends early
  loses its pages, and the store reads them. The next copy hears of it, once by a
  sync and, on Linux, once by a portion that the disk refuses. The store then
  refuses a commit and a copy. While a connection keeps the index of the log
  open, the store closes and opens again. A read finds every row, and a commit
  succeeds. After one more copy the database file alone holds all rows. A copy in
  the background that ends with an error of the disk refuses the next write, and
  one that finds the disk full does not.
- **T-STORE-34. A copy of the log beside saves.** While the log is full and its
  copy is held, a small transaction commits. One session sends a large event
  and a small one, and another session sends a small one. The other session's
  event commits, and maintenance waits. A copy that was already running does
  not count as one that left almost nothing. A large event that follows one its
  session has to repeat is answered `busy` at once. After the copy has gone on,
  the first session's events commit in their order, and the log has room again.
- **T-STORE-35. One entry for a change.** A write of a row in a relation with
  three indexes adds one entry until a reader names another index, and two
  after that. A reader of that index gets no changes, and is told to read the
  index itself, from a position before it was named. The changed rows of an
  owner include a deleted row and one that went to another owner or class
  (STORE-95).
- **T-STORE-36. A long read beside saves.** While two reads keep a full log from
  being emptied, a small transaction commits, and both reads go on. A transaction
  without room ends a read that would never end by itself, inside one statement
  and between two, and the read returns the error of STORE-96 although the
  evaluation ignored the store's. The log is then empty. Such a read also ends
  before the log is full, without a wait of the transaction that ends it. The
  second try of the read gets through while commits do not stop. A read that
  starts inside of one that has to end does not wait for the commit. A
  transaction that passes its bound near the end of the log leaves the log within
  36,864 pages. A person's save into a space with a full log ends a long read and
  commits. A large event waits for a long read while the event of another session
  commits, does not end the read, and commits after it with the later events of
  its session in order.

## Interfaces to other modules

- [Core execution](04-core-execution.md) defines the entry points
  `open_space`, `submit`, `read`, `deliver`, and `park` that reach this
  module, which parts of this crate each build contains (CORE-16), the key
  encoding of STORE-4 (CORE-81, CORE-91), and fuel.
- [Data model](05-data-model.md) defines identifiers, owners, scopes,
  collections, and the `instances`, `bindings`, and `overrides` tables'
  content.
- [Queries, views, and rules](07-queries-views-and-rules.md) reads the
  indexes, the memory image, and the change index, and owns the content of
  derived relations.
- [Labels and policy](08-labels-and-policy.md) defines the row header's
  label columns, the dictionary, and the commit check of step 3.
- [Effects and agents](10-effects-and-agents.md) owns the `outbox` rows
  that STORE-26 writes and dispatches them after step 7.
- [Server host](11-server-host.md) owns the threads, the queue in front of
  the sequencer, and the directory of parked spaces.
- [Across spaces and servers](12-across-spaces-and-servers.md) owns the
  freshness fence and what a remote basis means, and reads the change
  index for mirrors.
- [Lifecycle and migration](13-lifecycle-and-migration.md) owns undo,
  branches, recovery by an owner, the cutover to a new plan, and layouts
  across a plan upgrade.

## Open questions

- **The size of a batch.** The bound on a batch's events and bytes decides
  how long an acknowledgment can wait behind other events. It is set by
  measurement of the burst target and of the bulk write of the large-store
  targets, which pull in opposite directions: a burst of small events wants
  a batch that fills and syncs quickly, and a bulk write wants events of
  megabytes.
- **Running the next batch during a sync.** STORE-46 allows one sequenced
  batch ahead of the durable position, and nothing reads it. Whether the
  sequencer starts another while the sync is in flight is decided by the
  sustained-load figures, and it makes STORE-28 discard more than one
  batch.
- **The retry window** has no chosen value.
- **A lifetime that a pattern declares.** The history window is one time for
  a whole space. A value whose label has an expiry stops being readable at
  that time (LABEL-64), but STORE-64 keeps its earlier copies until the
  window has passed. How an author declares a lifetime, and whether the
  history of such a value goes with it, is not designed.
- **Verifying a store after a deletion.** The store keeps no hash chain
  (STORE-2), so a deletion breaks none today. The signatures in the batch
  log do go with their records, and what was signed before the history floor
  can then no longer be checked. A scheme that makes the store verifiable has
  to say what remains of a deleted value, so that the rest can still be
  checked and nobody can recover or guess the value from what remains. A
  plain digest of a short value can be guessed.
- **When a relation is loaded.** STORE-38 loads on a pass or a join. A
  relation that receives many keyed lookups and is never scanned stays in
  SQLite. Whether a count of lookups should also load it is decided by the
  one-event figure on a woken space, and STORE-84 bounds it: a relation of
  a million rows is not loaded under the budget of the large-store
  targets, whatever its lookups.
- **A join into a relation that cannot be loaded.** STORE-38 loads a
  relation that a join follows references into. Where STORE-84 keeps it
  out of memory, the join reads each referenced row by a point read in
  SQLite. Whether that holds the two-hop target is decided by measurement.
- **The chunk size**, and whether variable-width columns need a different
  one.
- **Change-index entries for every declared index.** Each changed row
  writes one entry per index of its relation that a view, a mirror, or a
  resumable subscription can catch up through. Whether the plan should mark
  only some indexes for this is decided by the bytes written per row
  change.
- **Redelivery without a seek.** If the retry seek of STORE-18 shows in the
  one-event figure, a retry key that increases per client lets admission
  decide from memory.
- **What a relation costs before it holds a row.** Each relation is one
  table with an index on expiry, one on the owner, and one for each index
  the plan declares (STORE-6). Each is a B-tree of at least one page. A
  space holds one relation for each stored declaration of every plan
  installed in it, whatever the number of instances, so a space with many
  installed patterns holds many tables of few rows. SQLite reads the whole
  schema when a connection first runs a statement, so a wake reads every
  table and index definition in the file. STORE-58 bounds the pages a wake
  reads by the space's history but not by the number of installed plans.
  Keeping an index in both orders, or letting a window's index hold the
  row's columns, which STORE-7 rules out, multiplies the count. The bytes
  and the wake time per installed relation are not measured, and whether
  the small relations of one plan should share a table is not decided.
  One production backend keeps every table and index of a deployment in
  two tables, one of row versions and one of index entries keyed by index
  identifier and key bytes
  ([Comparison with a backend that reruns queries](comparison-with-a-rerun-backend.md#storage)).
  That is a working instance of the shared layout, with the cost that no
  field is a column and every read goes through the one generic index.
- **A declared index led by the owner.** Instances of one lineage in a
  space share the lineage's tables (LIFE-15). STORE-6 gives a declared
  index the key of visibility class, order key, and row identifier, so a
  window of one instance would pass over the index entries of every other
  instance of the lineage. A second form of a declared index, led by the
  visibility class and then the owner, would let that window seek. The
  form also decides what a registered key range holds (VIEW-35): a range
  on the owner-led form names its instance, and a range on the other form
  is matched by writes to every instance. Which forms a plan declares, and
  for which partitions, is to be stated in STORE-6 and PLAN-101.
