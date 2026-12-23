# Client replica

Module 30 of [the compiled row runtime](README.md). It specifies what an
engine client keeps on its own device between sessions: a SQLite file that
holds rows the server sent, the positions they are current at, label
entries, plans, and unsettled events. It says how a client starts from that
file, how it catches up, how it asks to hold more than it shows, what it
does with no connection, what may be kept for which principal, and how the
file is bounded and changed when a plan is upgraded. Review it with
knowledge of SQLite, of browser storage, of the platforms' key stores, and
of CFC's rules on copies of labeled data.

## Scope

[Client and rendering](09-client-and-rendering.md) specifies a client that
holds confirmed rows in memory and starts every page load with nothing.
[Connection and compatibility](17-connection-and-compatibility.md)
(CONN-22) lists what a client may keep between sessions and leaves open
what it shows before a session opens. This module specifies the kept copy
and replaces those open questions.

It leaves to other modules:

- the table layout of a relation, to
  [Store and commit](06-store-and-commit.md);
- how a view is evaluated, to
  [Queries, views, and rules](07-queries-views-and-rules.md);
- every label decision, to [Labels and policy](08-labels-and-policy.md);
- the messages of an open session, apart from the fields this module adds,
  to [Client and rendering](09-client-and-rendering.md);
- the states of an event, to
  [Invocation and outcomes](20-invocation-and-outcomes.md).

It covers engine clients only (CONN-1). A row client keeps what its own
program chooses under CONN-22 and uses none of this module.

### Where the implementation stands

The native engine implements a subset of the design below. Its rendered
mounts share a session with rows-format reads. The native store can keep
the signed server description, verified plans, confirmed output windows
and explicitly prepared ordinary calls across a restart. Both the deployment and the
device must enable output retention. A stored window confers no authority
to submit a gesture.

The store keeps an output window only when each label in it, including the
labels of existence, has no confidentiality or only clauses of a single
expiry (LABEL-4). It keeps no window with a redacted enforcer or a field
without a label. The earliest expiry and the lifetime of CONN-5 limit how
long it keeps a window. A delivery that makes a window ineligible removes the
copy.

Only the contents of records are encrypted, and not the pages that REPLICA-42
names. Query identifiers, plan hashes, sizes, generations, positions and
deadlines can be read from the file. Over the budget, the store removes
windows that no running client shows: first those too large to fit, then the
least recently used. When live windows alone fill the budget, it does not
keep a new or growing window.

The server uses `replica` only to permit output retention. It serves no kind
of hold, extent, flag `held` or message `released`, and its `welcome` states
no bounds on holding or on the queue. The client applies bounds of its own to
the queue: 32 calls, including failures that the person has not dismissed,
and 1 MiB or the replica's budget, whichever is smaller. It puts no bound on
the age of a queued call. The permission to queue a verb while disconnected
lasts as long as the retention lifetime.

A reader can keep the public server description even when the deployment
offers no output retention. The client checks the signature, deployment,
origin and original lifetime on each offline lookup. The writer can skip
this copy under load and discards it before evicting output windows.
A new session always discovers the deployment again.

Within a native reader's rendering core, subscriptions to the same space,
instance, plan and partition can share immutable row data. Each subscription
keeps its own membership, support roles, class dictionary, order, deadlines
and positions. The core checks a complete frame before publishing changed
rows. Two rows with the same identity but different values or field labels
can coexist. This sharing applies to confirmed in-memory render snapshots.
Named data windows and on-disk holds use separate storage.

| Part | Where | State |
| --- | --- | --- |
| The client core's state: label dictionary, plans by hash, one snapshot per subscription with confirmed rows, support rows, and positions, and pending events | `runtime/core/exec/src/client/` | The native client can save and reverify static plan graphs. The core keeps snapshots, predictions and session authority in memory. The WebAssembly exports have no replica entry |
| Unsettled events kept across a page load | `runtime/client/src/host/pending-events.ts`, `records.ts` | Kept in IndexedDB, per deployment, principal, and tab |
| Browser rows and positions kept across sessions | `runtime/client/src/boot/retention.ts` | In memory, and used by its own test only. Each page load starts with new rows and positions |
| A subscription that states positions | `runtime/core/server/src/queue/worker.rs`, `exec_core/projection.rs` | The server rebuilds the window as it was at the stated positions from the batch log and sends the difference. It sends a whole `first` where the positions are below a floor, of another generation, or ahead of the store, and for a view of a collaborative text, the member list, a wish, or a control |
| The refresh after a commit | `runtime/core/server/src/directory/routing.rs` | A held view is computed again only when it reads the written instance or depends on it |
| A journal of sent events on disk | `runtime/core/client/src/journal.rs` | A directory with mode `0700` per principal. Ordinary row clients need no engine |
| Native output windows | `runtime/core/client/src/replica.rs`, `runtime/core/store/src/replica.rs` | SQLite stores encrypted labeled output per deployment and reader. A bounded one-shot preload can supply a smaller window offline. The native engine can also reconstruct a single public text-only notice from a verified layout and one complete row |
| Reopening a named export | `runtime/core/server/src/directory/routing.rs` | The server can confirm an unchanged complete window with fresh dictionaries and an empty delta. A restore gap that needs reporting requires a full first delivery |
| Native queued calls | `runtime/core/client/src/journal/queued.rs` | One sender checks the recorded outcome of uncertain calls and confirms dependency receipts in the same generation before sending. Reviewed actions stay online |

For retained outputs the session registers each subscription before sending
its request. The writer applies a delivery to its own confirmed windows.
It commits the eligible images, their positions and withdrawals in one
SQLite transaction. Deliveries wait for the writer in memory, up to 16 MiB.
A delivery over that limit removes the stored copies of the windows that it
updates, and those windows stay online until their next subscription. A
hidden view or a full host inbox does not delay a withdrawal. A one-shot
preload has no live subscription.

Native clients sharing a reader's database register live output windows.
An offline read registers its window in the read transaction. The writer
publishes changes to the set of live subscriptions before processing their
deliveries. Under pressure, it can reclaim dormant windows and the claims
of exited processes. A claim never extends a label deadline or prevents a
withdrawal. The lock slot used for this purpose lasts only for the open
database.

The native host implements the removal notice of REPLICA-56 through the
SQLite change counter. A session that uses the replica watches the original
login across reconnects. Sign-out ends the session even if another client
immediately creates a new login with the same key. Retiring an output epoch
leaves the login intact.

The application can also observe pending calls and undismissed failures for
this login. Each observer samples the change counter independently and
rereads the list on a change, an expiry or a clock rollback. An update
replaces the list and exposes only event IDs, addresses, statuses and
prerequisite IDs. A successful receipt can arrive between samples. The
list cannot establish the outcome of a missing event. Durable instance
identities and individual hold and event notices remain design work.

The native web host can save an encrypted archive under a mounted root's
plan hash, including its static imports. The root comes from a live
interface lookup. The receiving core verifies the complete graph against
the expected hashes before advertising held plans in a subscription.
It can skip the archive under pressure. No saved window or queued call
depends on these bytes. Dynamic child mounts still require a live release.

The native store does not persist private relation inputs. A changed output gets a new baseline. Weak demand, local evaluation
and offline prediction over input holds remain design requirements.
See the [native host guide](../../../scripts/native-ui/README.md#replica-integration)
for the supported client surface.

## Design

### One file per principal and deployment

- **REPLICA-1.** An engine client keeps a _replica_: one SQLite database
  for each pair of a deployment and a _reader_. The deployment is named by
  the identity in its server description (CONN-3). The reader is the
  session's principal together with a digest of what else decides the
  session's reads: its chain of delegations, its stated scope, and its
  `reads-for` delegation (CONN-8). Two sessions with the same principal and
  different scopes have different replicas. Nothing in one replica is read
  by a session of another reader. Every client instance of a reader on a
  device uses the reader's one replica (REPLICA-53).
- **REPLICA-2.** The replica is SQLite on every platform (D10). A native
  client links the core's native build, which has the SQLite binding
  (CORE-16), and keeps the database as a file in the application's private
  directory. The browser build includes SQLite compiled to WebAssembly and
  keeps the database in the origin private file system, through
  synchronous access handles opened by one dedicated worker at a time
  (REPLICA-49). The model, the tables, and the protocol are the same in
  both. The differences are listed in
  [Platforms](#platforms).
- **REPLICA-3.** A relation's rows are kept in the table layout of
  [Store and commit](06-store-and-commit.md#the-schema): the same columns, the
  same row header with its label columns (LABEL-3), and the indexes the
  plan declares. The executor reads a replica through the one store
  interface of STORE-1 and has no branch on whether it runs in a server or
  in a client. A replica has none of the server's other tables: no batch
  log, no change index, no retry index, no outbox, no signer table, and no
  mint secret (DATA-19).
- **REPLICA-4.** The replica has these tables of its own.

  | Table | Holds |
  | --- | --- |
  | `holds` | One row per hold (REPLICA-8): its space, instance, view, parameters, extent, plan hash, kind, generation, positions, whether it is complete, when the server last confirmed it, and when the client last used it |
  | `held_output` | For an output hold: the view's rows in window order, each with its labels |
  | `held_by` | For each hold, the rows of relation tables it accounts for, so a row is removed when its last hold is |
  | `instances` | One row per client instance that has used the replica: its identifier, and the hold identifiers it has live (REPLICA-53) |
  | `labels` | Label entries as the server sent them, redacted for this reader (CLIENT-20), under numbers local to the replica |
  | `plans` | Verified plans by hash, with their templates and functions |
  | `events` | Unsettled events of this replica's client instances (REPLICA-33) |
  | `session_rows` | Session-scope rows, per client instance (REPLICA-36) |
  | `meta` | The replica's format, its reader, its deployment, and its byte count |

- **REPLICA-5.** A label number in a `first` or a `frame` is local to a
  session (CLIENT-20). When the core applies a message it maps each number
  to the replica's own number for an equal entry and adds an entry the
  replica lacks. No session's number is written to the replica. An entry is
  removed when no kept row refers to it. A hidden atom is kept as the
  commitment the server sent in its place (CLIENT-89).
- **REPLICA-6.** Each applied `first` or `frame` is one SQLite transaction
  that writes its rows, its label entries, and the new positions of every
  hold it changed. After a crash the replica holds, for each hold, the
  rows of the positions it states: exactly those rows where one client
  instance writes the replica, and rows that are never older where
  several do (REPLICA-55). The host may defer the sync of a transaction,
  and a sync that never happened costs a catch-up from the earlier
  positions and nothing else.
- **REPLICA-7.** Only confirmed rows are written to relation tables and to
  `held_output`. A prediction, a remote provisional overlay (VIEW-93), a
  presence entry (CLIENT-96), and a streamed value are never written to the
  replica (CLIENT-42). The visible state is the replica's rows with pending
  writes applied in memory (CLIENT-43). A pending event is kept as its
  record in `events` (REPLICA-33) and never as a change to a row, and its
  prediction is made again from that record after a restart.
- **REPLICA-51.** Nothing a person sees waits for a write to the replica.
  The core applies a message to its memory image and returns the change
  list first, and runs a prediction against the memory image. The write to
  SQLite follows and may be many messages behind. The replica is read when
  a client starts and when a hold that is not in memory is opened, and at
  no other time on the path of a gesture or a frame. The one write a send
  waits for is the event's own record (REPLICA-33), and its prediction is
  shown before that write. T-REPLICA-13 runs with the file layer slowed
  and measures that the time from a gesture to its change list does not
  change.

### Holds

A _hold_ is something the server keeps the client current on, and the unit
that is kept, caught up, and evicted.

- **REPLICA-8.** Every subscription of an engine client that has a replica
  is a hold. A hold is one of two kinds.

  | Kind | What the server sends | Where the view is evaluated |
  | --- | --- | --- |
  | Output hold | The rows of the view's window and extent, and their support rows (CLIENT-49) | On the server, as VIEW-45 to VIEW-48 state |
  | Input hold | The view's _input set_: the rows of each relation the view reads for the stated parameters when its window is unbounded, cleared for the reader | In the client, by the same executor over the replica's tables |

  A subscription with no added field is an output hold whose extent is its
  window, which is what CLIENT-34 specifies.
- **REPLICA-9.** A view under an input hold is evaluated in the client for
  any window, order, or parameter the plan lets the mounted view take
  within the same input set, with no `window` message and no wait. The
  result equals what the server would send the reader for the same window
  at the same positions. A test compares the two for every view of the
  conformance workloads (T-REPLICA-4).
- **REPLICA-10.** The server grants an input hold only where local
  evaluation gives the reader exactly the server's result. It refuses one,
  and the client takes an output hold, where any of these holds:
  - a row or a field of the input set is withheld from the reader, so a
    strict read would be refused and a `skip` read would owe an audit
    record (LABEL-40, VIEW-10);
  - the view reads another space, a wish, a search index, or a value the
    server computes from rows outside the input set;
  - the input set is over the bounds of REPLICA-17.

  When a commit makes the first of these true for a granted input hold, the
  server changes the hold to an output hold in the frame of that commit.
  The frame tells the client no more than a refusal of the strict read
  would (LABEL-33). This requirement is proposed and is a row of
  [Rulings needed](#rulings-needed).
- **REPLICA-11.** The changes to an input hold are found by a seek in the
  change index over the key ranges of the input set, and are checked for
  delivery to the reader's viewer class when released (VIEW-49). The server
  maintains no view state for a view that only input holds read.
- **REPLICA-12.** A hold is _live_ while a session has its subscription
  open, and _dormant_ when the replica keeps its rows and positions and no
  subscription is open. A dormant hold costs the server nothing. Ending a
  session, closing a view, and a `released` message (REPLICA-28) each make
  a hold dormant and remove no row.

### Several instances of one reader

A person may have several tabs, several windows of an application, or
several terminal clients open at once as the same reader. They share one
replica.

- **REPLICA-53.** A _client instance_ is one running core with its host: a
  tab's worker, a native process, or a window that has a core of its own.
  Every instance of a reader on a device opens the reader's one replica.
  Each instance has its own session, its own subscriptions, its own
  sequence of messages (CLIENT-14), and its own memory image, and the
  server treats two instances as it treats any two sessions. Sessions may
  share a connection (CONN-24) where the instances have a process in
  common that owns it, and have one connection each otherwise. An instance
  has an identifier that a reload or a restart of the same tab or
  terminal keeps. While it runs it holds a lock named by that identifier:
  an operating system file lock on a native client, and a browser lock in
  a browser. An instance whose lock another can take is gone. An
  instance that finds the lock of its identifier held, as a duplicated
  tab does, takes a new identifier. Each instance records in `instances`
  the holds it has live, and a hold is live (REPLICA-12) while any
  running instance has it live.
- **REPLICA-54.** One write transaction is applied to a replica at a time.
  On a native client the instances open the file with SQLite's own
  locking and its write-ahead log, so a read does not wait for a write. In
  a browser one worker holds the file and applies the transactions of
  every instance (REPLICA-49). No instance waits for another's write
  before it shows anything (REPLICA-51).
- **REPLICA-55.** Each instance's frames arrive in order, and the frames
  of two instances reach the replica in any order. The replica takes the
  newer state and never an older one over it, by these rules, which
  every write transaction applies.
  - _A hold's own record._ Two instances with the same space, instance, view,
    parameters, extent, and kind share one row of `holds`. An instance that
    applies a `frame` from positions $a$ to positions $b$ reads the positions
    $p$ the hold states. Where $b$ is not later than $p$ in any partition, it
    writes nothing for the hold. Where $b$ is at or after $p$ in every
    partition and later in one, and $a$ is at or before $p$ in every
    partition, it applies the frame and sets the positions to $b$. This is
    correct because what is written is the values of rows and the rows
    removed, and never an operation on an earlier value, so the changes from
    $a$ to $b$ applied to the state at $p$ give the state at $b$. Where $b$ is
    as in the second case and $a$ is later than $p$ in some partition, it
    writes the hold whole from its memory image at $b$, as it would apply a
    `first`. A `first` at $b$ is written where $b$ is at or after $p$ in every
    partition and later in one. In every other case the instance writes
    nothing for the hold. A position is compared with a position of the same
    partition and generation only (CLIENT-15).
  - _A row of a relation table._ A row may be accounted for by several
    holds, which advance apart. A row is put only where its `version`
    (STORE-43) is later than the version of the row the table holds. A
    put that is not written still adds the hold's entry in `held_by`. A
    delta that states an operation on an earlier value and not the
    value, as a delta of a collaborative text may, is written as the
    row's resulting value from the memory image.
  - _A removal._ A row that a frame removes from a hold, whether it was
    deleted, left the hold's extent, or left the reader's reach, loses
    that hold's entry in `held_by`, and is deleted from its table when
    no hold accounts for it. A `first` removes in this way each row the
    hold accounted for that the `first` lacks.
  - _A read._ An instance that opens a hold loads the rows the hold
    accounts for in `held_by`, and no other row of the tables. A row
    that another hold still accounts for, and that this hold's frames
    removed, is therefore not read for this hold.

  A hold's rows in `held_output`, and the set of rows it accounts for,
  are therefore exactly those of the positions it states. The value of a
  row of a relation table may be later than the positions of a hold that
  accounts for it, and is never earlier. A view drawn from the replica
  in the state `stored` may for that reason show values of two
  positions. It does so only until its hold is caught up, and a catch-up
  from the stated positions gives the state at the new positions
  whatever later values the table held.
- **REPLICA-56.** After a write transaction commits, the instance that
  made it posts a _notice_ to the other instances of the reader. A notice
  names what changed by identifier: holds that advanced, were added, or
  were removed, events that reached an outcome, entries added to the list
  of REPLICA-37, and the removal of the whole replica. It carries no row
  and no value. An instance that gets a notice reads the replica for
  what it shows from it: a view in the state `stored`, a pending event of
  another instance's queue it is sending (REPLICA-57), and the list of
  REPLICA-37, which every instance shows. A notice is an aid and nothing
  depends on its arrival: an instance reads the replica's change counter
  before it reads a hold and at an interval. The one exception is the
  removal of the replica (REPLICA-40). The instance that removes it
  posts the notice before it deletes the key, and each instance that gets
  it drops the reader's rows from memory and ends its session. An
  instance the notice did not reach finds the replica or its key gone at
  its next read or write and does the same. How notices travel is in
  [Platforms](#platforms).
- **REPLICA-57.** The unsettled events of an instance are sent by one
  instance at a time. The right to send a queue is a lock named by the
  queue's instance identifier, apart from the lock of REPLICA-53. An
  instance takes the lock of its own queue when it starts. An instance
  that finds, in `events`, the queue of an instance that is gone takes
  that queue's lock and sends its events as REPLICA-35 states, in their
  order, as events of its own session, each with the identifier it was
  recorded with. An instance that starts again and finds its queue's lock
  held shows those events as waiting and takes the lock when it is free.
  With this, an unsent event is sent by one session, and an uncertain
  event is resolved once (REPLICA-32). Session rows are not taken over:
  they stay for their instance (REPLICA-36).
- **REPLICA-58.** Eviction (REPLICA-43) and the removals of REPLICA-40
  are write transactions like any other. Eviction treats a hold as live
  while any running instance has it live, and removes of it only the
  part of its extent that is outside the window of every such instance
  (REPLICA-43). A removal that REPLICA-40 requires is made whatever
  instances have the hold live, and the notice tells them. Two
  instances that show the same view each receive its deltas from the
  server. The server computes the view once for their viewer class
  (VIEW-44), so the added cost is the bytes sent twice.

### Starting from the replica

- **REPLICA-13.** A client that starts with a replica mounts its views from
  the replica's rows before any session opens. The core loads the plans by
  hash, evaluates the views of input holds, reads the rows of output holds,
  and returns a change list. It sends nothing and waits for nothing. On a
  native client the first screen is drawn from this change list. In a
  browser the page is loaded from the build's files, which a service
  worker serves by digest (CONN-20, CONN-25), so the same start needs no
  response from the server.
- **REPLICA-14.** A mounted view has one of three states, which the host
  can read and a pattern cannot.

  | State | Meaning |
  | --- | --- |
  | `stored` | Drawn from the replica. No session has confirmed its positions since the client started |
  | `current` | A session has caught the hold up, and the hold is live |
  | `absent` | The replica holds nothing for it, and the view waits for a `first` |

  A view in the state `stored` is shown and is interactive: a gesture on it
  is predicted and queued as REPLICA-30 states. A trusted surface is drawn
  in the state `current` only, because it reads confirmed rows of a
  delivery whose `render_seq` the session holds (CLIENT-51, CLIENT-68).
- **REPLICA-15.** A client that holds a replica does not ask for a filled
  change list (CLIENT-59) and does not make the first-screen request of
  CLIENT-79 for a view it holds. A client with no replica, or with nothing
  held for the view it opens, opens as CLIENT-57 states.

### Catching up

- **REPLICA-16.** After `welcome`, the client sends one `subscribe` for
  each hold it wants live, mounted holds first. Each states the hold's
  kind, its extent, the plan hash the rows were delivered under, the
  generation, and the positions (CONN-15, SERVER-18). The subscribes are
  pipelined after `open` (CONN-8), so catching up is one round trip. The
  server answers each in one of four ways.

  | Response | When | What the client does |
  | --- | --- | --- |
  | A `frame` with the hold's changes, which may be none | The positions are within the history the store keeps, and REPLICA-21 allows it | Applies it in one transaction. The hold is `current` |
  | A `first` | The positions are below the history floor or the change floor (STORE-64, STORE-67), the generation differs (CONN-16), the plan changed in a way REPLICA-47 names, or REPLICA-21 requires it | Replaces the hold's rows with the `first` in one transaction, and runs its pending events again (CLIENT-45) |
  | `refusal` | The reader may not read the view (LABEL-33), or a bound was reached (READ-20) | For a bound, takes a smaller extent. Otherwise removes the hold and its rows (REPLICA-40) |
  | `busy` | The space is over its memory budget (CLIENT-25) | Keeps the hold dormant and in the state `stored`, and asks again after the stated time |

- **REPLICA-17.** The server does at most the smaller of two amounts of
  work to answer a `subscribe` with positions: the changes since the
  positions, or the hold's rows. Where finding the changes would cost more,
  it sends a `first`. A hold whose instance, and every instance the view
  depends on, has no commit since the stated positions is answered with an
  empty `frame` after a constant number of reads, and no row of it is read.
  The server keeps, for each loaded instance, the position of the last
  batch that wrote it.
- **REPLICA-18.** The server keeps nothing between sessions about what a
  client holds (CONN-15). Everything it needs to catch a hold up is in the
  `subscribe`. Catching up records the identifiers of the hold's rows for
  the new session, so that an event can name them (CLIENT-18).
- **REPLICA-19.** The identifiers a client holds for a dormant hold are
  not known to a new session. Before the client sends an event that names
  a row, it makes live the hold that holds the row, and the event follows
  the response. An event that names a row the response removed is refused
  as an event that names a missing row is (CLIENT-18).
- **REPLICA-20.** A client whose replica holds a later position than the
  server offers within one generation reports it and keeps the replica
  unchanged, as CONN-16 states. A generation that differs removes every
  hold of the space, and the pending events of the space follow CONN-16.
- **REPLICA-21.** The server answers positions with changes only where
  the reader's own access to the space has not changed since the stated
  positions, and otherwise sends a `first`, computed for the reader as it
  is now. Access is unchanged when all of these are at or before the
  stated positions: the version of the reader's entry in the member
  relation and of the `everyone` entry (STORE-43), the latest grant or
  revocation in the monotone plane that names the reader (LABEL-51), and
  the policy position (LABEL-5). The server finds each by a seek, once
  for a space and a session, whatever the number of holds. A reader that
  left and joined again has a later entry. A grant to another principal,
  another member joining or leaving, and a change of another reader's
  role do not prevent catching up by changes. A session's delegations and
  scope are part of the reader (REPLICA-1) and need no check here. No
  token is exchanged, and the server keeps nothing for a client.
- **REPLICA-52.** Within a catch-up by changes, a removal is sent only for
  a row that was deliverable to the reader before the change, judged by
  the label the row had then, which the batch log keeps with its prior
  values (STORE-31). A row the reader could not read and that has since
  been removed or changed is not named. Every row that is put is checked
  for delivery to the reader as it is now. With REPLICA-21, a reader had
  at the stated positions the access it has now, so a client that states
  positions or a hold it never had is sent only what the reader could
  have read then and may read now. A `first` names no row the reader may
  not read, so a reader whose access fell is not told which rows it lost,
  and one whose access began later learns nothing of rows removed before.
  Both requirements are proposed, and T-REPLICA-6 holds them to equal
  bytes.
- **REPLICA-22.** While a hold is live, a delta that removes a row because
  the reader may no longer read it (CLIENT-21) removes it from the replica
  in the transaction that applies the frame.

### Holding more than is shown

A client holds more than its windows only where its host asks. Nothing is
held ahead for a client that does not ask, and a pattern cannot make a
client hold anything.

- **REPLICA-23.** A `subscribe` and a `window` may state an _extent_: a
  number of rows before and after the window, or `whole`. The server keeps
  an output hold current over the extent, and the client mounts the window
  from it. Moving the window inside the extent sends nothing. A `window`
  message moves the extent when the window comes within a stated distance
  of its end, and the server answers with the difference (CLIENT-23).
- **REPLICA-24.** A `subscribe` may state the flag `held`: the client
  mounts nothing for it. This is how a client holds an instance that a
  link or a list item leads to before the person opens it. A held
  subscription is sent no filled change list, no `stream`, no provisional
  overlay, and no `presence`, and its session is in no room on its account
  (CLIENT-94). Its confirmed deltas may be sent after those of mounted
  subscriptions and combined, and each still states its positions.
- **REPLICA-25.** A plan carries _holding hints_, which the compiler writes
  from what the author declares: for a list, a number of pages or `whole`,
  and whether the view is worth an input hold; for a link or an
  application of another instance, that its target is worth holding. A
  hint asks for nothing by itself. The host decides which hints it follows
  from its platform, its storage budget, and the person's settings, and
  sends the fields of REPLICA-23, REPLICA-24, and REPLICA-8. A row client
  ignores hints. How an author writes a hint is an open question for
  [Pattern language](02-pattern-language.md).
- **REPLICA-26.** `welcome` states the bounds on holding for the session
  (CONN-9): the largest extent in rows, the largest input set in rows and
  in bytes, the number of held subscriptions, the bytes all holds of the
  session may total, and the number of reads per minute that may wake a
  parked space. The server enforces each. A request over a bound gets a
  `refusal` that names the bound and its value (READ-20), and the client
  asks for less. The holds of a session count against its subscriptions.
- **REPLICA-27.** Holding is charged where the work is. The rows a hold
  loads count against the space's memory budget (STORE-84). View state is
  kept per viewer class and window and never per viewer (VIEW-44), so the
  same extent held by many readers of one class is computed once. An input
  hold costs the server the rows it sends and no view state (REPLICA-11).
- **REPLICA-28.** What a client holds beyond its windows gives a space no
  reason to stay awake and gives a remote space no demand lease. The
  consumers that keep a view maintained and a space open
  (VIEW-40, XSPACE-58) are mounted subscriptions and rules. A held
  subscription, the part of an extent outside its window, and an input
  hold whose view is not mounted are _weak_: the server serves them while
  something else keeps the space open and its memory is within budget.
  When it stops, because the space parks or memory is short, it sends
  `released` for the subscription with the positions the client holds.
  The hold becomes dormant, the client keeps its rows, and a later
  `subscribe` catches it up. Weak demand is shed before any mounted
  subscription is answered `busy`.
- **REPLICA-29.** A client fills a hold in a parked space with a read
  (`once`, READ-10) that states the hold's fields. The read wakes the
  space, returns rows and positions, and leaves no subscription. Such
  reads are bounded by the rate of REPLICA-26, which a deployment may set
  to zero, and are answered `busy` over it. A hold filled this way is
  dormant from the start.

### With no connection

- **REPLICA-30.** With no session, a gesture runs as CLIENT-43 to CLIENT-51
  state, against the visible state: the replica's rows and the writes of
  earlier pending events. A handler that writes only session-scope rows is
  final (CLIENT-52). A handler the client can predict is predicted and
  shown. A handler the client cannot predict (CLIENT-50) is queued and
  shown as waiting. A view under an input hold is evaluated again over the
  predicted rows, so a list, a count, and an order all show the gesture.
- **REPLICA-31.** A trusted action is not taken with no session. Its
  evidence names a confirmed delivery within `render_validity_ms`
  (CLIENT-68), which a stored view does not have. No `micro` frame is sent
  with no session: edits of a text field are queued as edit events
  (CLIENT-81). An effect that leaves from a handler's commit (D14) happens
  when the event commits, and the client shows nothing as sent before
  that.
- **REPLICA-32.** A queued event is one of two kinds, and the client
  records which.

  | Kind | Meaning | On a new session |
  | --- | --- | --- |
  | Unsent | No byte of the event has left the device | Sent in order. Its creation time is the time of sending, because no server has seen its identifier (STORE-17) |
  | Uncertain | Some byte of it was sent and no outcome arrived | Follows CONN-15 and CALL-10: resent with the same identifier inside the retry window, and resolved by `outcome` or `Unknowable` otherwise |

- **REPLICA-33.** The complete logical invocation of each queued event
  (CALL-10) is written to `events`, with its kind, its dependencies
  (CLIENT-44), the plan hash it was predicted under, the client instance
  that made it, and a line of text that names the action for the person.
  The write is synced before the first byte of the event is sent. No
  signature is stored: an event is signed for the session that sends it
  (CONN-26). The record is removed in the transaction that applies the
  event's outcome.
- **REPLICA-34.** The queue is bounded in events, in bytes, and in the age
  of its oldest unsent event. `welcome` states the bounds and the client
  keeps the last it was told. At a bound the client takes no further
  gesture that would send an event and says why. It never drops a queued
  event to make room.
- **REPLICA-35.** On a new session the client catches up the holds its
  queued events read or name (REPLICA-19), runs each prediction again on
  the caught-up rows (CLIENT-45), and sends the events of each client
  instance in their order with their dependencies (CLIENT-47). REPLICA-57
  says which instance sends a queue. The server
  runs each as an ordinary event at its place in the space's order.
  Nothing is merged: an offline event is decided by its handler against
  the rows the space holds when it runs. Each event ends in one outcome of
  [the five](09-client-and-rendering.md#the-protocol):

  | Outcome | What the client does |
  | --- | --- |
  | Committed | Applies it. Predicted identifiers are replaced by the server's (CLIENT-46) |
  | Refused | Removes the event and each event that depends on it (CLIENT-48), returns session-scope writes (CLIENT-54), and adds each to the list of REPLICA-37 |
  | `plan-changed` | The handler is gone or no longer accepts the arguments (LIFE-14), or its verb runs through another handler (CALL-8). As for a refusal, after loading the new plan (CLIENT-26) |
  | `busy` | Keeps the event as uncertain, because it may have committed (CALL-7). Waits and sends again in order (CLIENT-24). The rate of SERVER-24 paces a long queue |
  | `fault` | As for a refusal |

  An edit of a text field stated against a version older than the store
  keeps is refused as stale (STORE-79) and is listed with its text.
- **REPLICA-36.** Session-scope rows are written to `session_rows` for the
  client instance that owns them, and are loaded when that instance starts
  again, so a draft survives a reload and a refused send returns its draft
  after a restart (CLIENT-54). They are never sent except as CLIENT-53
  states. After a plan upgrade a field keeps its value where its
  identifier and type are unchanged and takes its default otherwise
  (LIFE-11).
- **REPLICA-37.** An event that was queued with no session and then
  refused, and an event that became `Unknowable`, is kept in a list the
  person can read, with its line of text and its reason, until the person
  dismisses it. No queued event leaves the replica without an outcome
  applied or an entry in that list.

### What may be kept

- **REPLICA-38.** The replica is a copy of rows that were delivered to the
  reader's own session, kept on the device that received them. It gives
  the reader nothing the session did not give. It is kept because a
  delivery to a cleared viewer's client is taken to permit a copy at rest
  on that client. That is a statement about CFC, and it is a row of
  [Rulings needed](#rulings-needed). Until it is ruled, a deployment
  setting that is off by default turns the keeping of rows on, and plans,
  the server description, and unsettled events are kept regardless
  (CONN-22).
- **REPLICA-39.** A row whose label carries an expiry (LABEL-4) is kept
  with the expiry and is neither shown nor read after it, by the time the
  host passes (CLIENT-4). A policy may declare that rows under a label are
  not kept at rest. Such a row is held in memory, is delivered again on
  each start, and a hold that contains one is never `stored`. The form of
  that declaration is part of the ruling.
- **REPLICA-40.** A client stops showing and removes kept rows as follows.

  | Cause | What is removed |
  | --- | --- |
  | A delta removes a row the reader may no longer read (REPLICA-22) | The row |
  | A `refusal` for a hold other than for a bound (SPACE-15, LABEL-33) | The hold and its rows |
  | `closing` with the reason `authority` (IDENT-20) | The whole replica of that reader, apart from its unsettled events |
  | The server refuses the reader's session for its authentication, its authority or its features (CONN-7), or a new session offers no retention that covers the kept rows (CONN-5) | The whole replica of that reader, apart from its unsettled events |
  | The principal is removed from the device, or the person signs out | The whole replica and its key |
  | No session has confirmed a hold for longer than the lifetime `welcome` last stated | The hold and its rows |
  | The space's generation changed (REPLICA-20) | Every hold of the space |

  No other failure to connect removes a row. A server that is unreachable,
  busy or unavailable has said nothing about the reader's access.

  The sixth row bounds how long a device that is never connected again
  shows rows after a revocation it could not be told of. The lifetime is
  measured by the device's clock.
- **REPLICA-41.** The replica protects against two things: another reader,
  another origin, or another application on the device reading the rows,
  and a client that follows this specification going on showing rows after
  the reader's access ended. It does not protect against a client that
  does not follow this specification, which could copy any row at the
  moment it was delivered. No requirement of this module is relied on for
  confidentiality against the device's own owner.
- **REPLICA-42.** A replica is encrypted at rest with a key that is not in
  the same store as the file, where the platform has such a place. The
  pages are encrypted by the core's file layer with the repository's
  authenticated-encryption implementation, under the conditions STORE-2
  sets for adding encryption to a store. The server's store is not
  changed. Removing the key removes the replica. A replica is excluded
  from a device backup that leaves the device, or is unreadable there
  because its key does not leave.

### Bounds and eviction

- **REPLICA-43.** The host gives each replica a budget in bytes. The
  replica counts its own bytes. Over the budget, the core removes whole
  holds in this order until it is under: dormant holds that were never
  mounted, least recently used first; other dormant holds, least recently
  used first; the part of a live extent outside its window. A hold is
  removed whole, with its positions, and never in part, because its
  positions state all of its rows. A plan is removed when no hold, no
  event, and no session row refers to it. The database uses incremental
  vacuuming, so the file shrinks (STORE-64).
- **REPLICA-44.** Unsettled events, the list of REPLICA-37, and session
  rows are never evicted. Where they alone exceed the budget, the client
  takes no further gesture that would send an event (REPLICA-34).
- **REPLICA-45.** A replica that cannot be opened, fails SQLite's
  integrity check, or states a format the core does not read is discarded
  and the client starts as one with no replica. Before a client discards
  one, it reads the `events` table where it can and keeps the unsettled
  events, whose records are in the published encoding of CONN-2 so that a
  later build reads them (CONN-21). Where it cannot, it tells the person
  that unconfirmed actions may have been lost.

### Plan upgrades

- **REPLICA-46.** A plan is kept by its hash and is never changed
  (CONN-22). A hold states the hash of the plan its rows were delivered
  under. All instances of a pattern in a space run one plan (D20), so one
  hash covers every hold of that pattern in the space.
- **REPLICA-47.** When the plan of a hold's instance changed since the
  hold's positions (LIFE-13), the server's response carries the new plan
  (CLIENT-26). For each relation the client holds, the client compares the
  two plans by field identifier (LIFE-10). A relation whose fields and
  types are unchanged keeps its table and its rows, and the hold is caught
  up by changes, which include the rows the upgrade's own event wrote. Any
  other relation's table is dropped and made again under the new plan, and
  its holds are filled by a `first`. The client runs no migration function
  on its replica. An output hold whose view's row type changed is filled
  by a `first`.
- **REPLICA-48.** A queued event that was predicted under the earlier plan
  is sent as it is and is matched to its handler by identifier (LIFE-14).
  A client that starts with no session draws stored views under the plan
  they were delivered under.

### Platforms

| | Browser | iOS and macOS applications | Terminal and other native clients |
| --- | --- | --- | --- |
| Core | The WebAssembly build with SQLite, in a dedicated worker | The native build, linked in the process | The native build, linked in the process |
| File | The origin private file system, by synchronous access handles | A file in the application's container | A file in a directory of mode `0700` under the user's data directory, as the event journal is today |
| Several instances | One worker holds the file, chosen by a browser lock, and applies the writes and serves the reads of every tab of the reader (REPLICA-49) | Each process opens the file. SQLite's file locking and write-ahead log order the writes (REPLICA-54) | The same. Several terminal clients run at once |
| Instance and queue locks | Browser locks, named by the reader and the instance | Operating system file locks on files beside the replica | The same |
| Notices | A broadcast channel of the origin, named by the reader | A local socket beside the replica, or the file's change counter read at an interval | The same |
| Key | Kept by the page only where the person's unlock supplies it (open question). Otherwise the file is not encrypted, and the browser profile and the device's disk encryption are what protect it | The keychain, for this device only, readable after first unlock. The file has the platform's file protection as well | The platform's secret service where there is one. Otherwise the file is not encrypted, has mode `0600`, and the client says so once |
| Loss of the file | The browser may delete an origin's storage under pressure, and some delete it after a period without a visit. The client asks for persistent storage when its queue first holds an unsent event | Not deleted by the system | Not deleted by the system |
| Unsettled events | In `events`, written through the worker that holds the file | In `events` | In `events` |
| Starting with no network | A service worker serves the build's files | The application's own binary, and for a web view the application's own files (CLIENT-119) | The binary |
| Widgets and extensions | None | Do not open the file. The application writes a widget a snapshot of public values (CLIENT-127 to CLIENT-131) | None |

- **REPLICA-49.** In a browser, one worker at a time holds a replica's
  file, decided by a lock the browser grants and named by the reader. It
  opens the file with the file layer that keeps its access handles open,
  which needs no cross-origin isolation of the page. Every other instance
  of the reader sends its write transactions and its reads of the replica
  to that worker over a message channel of the origin, and the worker
  applies them one at a time under the rules of REPLICA-55. Each instance
  is still a client instance as REPLICA-53 states, with its own core,
  memory image, and session. The hop to the holder is on no path a person
  waits on apart from the two REPLICA-51 names: a start, and the record
  of an event before it is sent. When the holder goes, its lock is
  released, another instance takes it and opens the file, and each
  instance sends again every transaction the earlier holder did not
  acknowledge, which REPLICA-55 makes safe to repeat. An instance that
  waits for a holder takes the lock itself. The channel is confined to
  the origin, whose pages are all the one build (CONN-20), and a request
  on it is served from the replica of the reader it names only by a
  holder that has opened that reader's replica. Opening the file from
  several workers at once is an open question.
- **REPLICA-50.** The size ceiling of the browser build (CLIENT-12,
  CORE-17) is measured with SQLite included. The build's files are kept by
  digest after the first load, so a start from the replica transfers none
  of them.

## Comparison with Zero

This section records where the design follows Zero and where it differs.
It describes Zero as its public documentation does at the time of writing.

| | Zero (Rocicorp) | This design |
| --- | --- | --- |
| Rows kept across a reload | Yes: IndexedDB in a browser, SQLite in React Native. A query restarts as `cached` and becomes `complete` | Yes: SQLite on every platform. A view restarts as `stored` and becomes `current` |
| Queries over kept rows in the client | Yes, by its own query engine over the kept rows | Yes for an input hold, by the server's executor over the server's table layout |
| What the server keeps per client | A client view record per client group, which names the rows the client has | Nothing between sessions. Positions come from the client, and the changes come from the store's history |
| Holding ahead | `preload`, and a time each query stays synced after its last use, up to ten minutes | Extents, held subscriptions, and input holds, bounded per session, shed first under load, dormant at no cost |
| Writes with no connection | Rejected | Predicted, kept across a restart, bounded, and each ends in an outcome or in a list the person reads |
| Labels on kept rows | Row permissions decide what is synced | Each kept row has its label, a reader has its own replica, and a revocation removes rows |

The design departs from Zero in three places. It keeps no record of each
client on the server, because CONN-15 restores nothing of an earlier
session and a space parks to no memory: the cost is that a client away for
longer than the history window gets its holds again whole (REPLICA-16). It
bounds holding by a budget and sheds it first, where Zero keeps a query
alive for a time, because a held view must not keep a space from parking
(REPLICA-28). It accepts writes with no connection, where Zero rejects
them. Zero's stated reason is that no engine can resolve offline conflicts
for an application. This design does not resolve them either: a handler
decides each event when it runs, a refusal removes the events that depend
on it, and the queue is bounded so that the list a person must read stays
short (REPLICA-34, REPLICA-37). Whether that is enough is an open
question.

## Failure modes this design rules out

| Failure | Prevented by | Found by | Evidence |
| --- | --- | --- | --- |
| A second principal on one device reads the first one's kept rows | REPLICA-1, REPLICA-40 | T-REPLICA-9 | |
| A session with a narrower scope reads rows that a wider session of the same principal kept | REPLICA-1 | T-REPLICA-9 | |
| A crash between writing rows and writing positions leaves rows that the stated positions do not describe, and a catch-up skips or repeats a change | REPLICA-6 | T-REPLICA-2 | |
| Two instances of one reader write frames out of order, and an older value replaces a newer one or a removed row is put back | REPLICA-55 | T-REPLICA-14 | |
| An event queued by a tab that was closed is never sent, or two instances both send it | REPLICA-57 | T-REPLICA-14 | |
| A person signs out in one tab and another tab goes on showing the reader's rows | REPLICA-56 | T-REPLICA-14 | |
| One instance evicts a hold that another has mounted | REPLICA-58 | T-REPLICA-14 | |
| A label number of an earlier session is read under a later session's numbering | REPLICA-5 | T-REPLICA-3 | |
| A prediction or a provisional overlay is written as a confirmed row and survives a refusal | REPLICA-7 | T-REPLICA-2 | |
| A client claims positions or a hold it never had and is told the identifiers of rows removed before its access began | REPLICA-21, REPLICA-52 | T-REPLICA-6 | |
| A client that evaluates a view itself shows a result where the server would refuse, or skips a row without the audit record | REPLICA-10 | T-REPLICA-4 | |
| A view held ahead keeps a space awake, holds a lease on another space, or puts its person in a presence room | REPLICA-24, REPLICA-28 | T-REPLICA-7 | |
| Holding ahead by many clients exhausts a space's memory and mounted views are answered `busy` | REPLICA-26, REPLICA-28 | T-REPLICA-7 | |
| An event that waited longer than the retry window runs twice, or is refused though it was never sent | REPLICA-32 | T-REPLICA-8 | |
| An event is sent before it is durable, the process ends, and nobody knows whether the action ran | REPLICA-33 | T-REPLICA-8 | |
| An action taken with no connection is refused later and the person is never told | REPLICA-37 | T-REPLICA-8 | |
| A device that never reconnects shows a removed member the space's rows indefinitely | REPLICA-40 | T-REPLICA-10 | |
| The budget is met by dropping unsent events | REPLICA-44 | T-REPLICA-11 | |
| A plan upgrade leaves rows in a table of the earlier layout | REPLICA-47 | T-REPLICA-12 | |
| A new build cannot read the earlier build's replica and unconfirmed actions are lost without notice | REPLICA-45 | T-REPLICA-11 | E-002 |

## Tests

Each test runs twice: in a browser with the WebAssembly build, and in a
process that links the native build. Both run against a server in another
process.

- **T-REPLICA-1. Starting from the replica.** A client mounts a list and a
  detail view, and its process ends. With the server stopped, a new process
  draws both views with the rows it had, in the state `stored`, with no
  byte sent. With the server running, both become `current` after one
  round trip, and the bytes received are proportional to the changes made
  in between and not to the windows. A hold of an instance nothing wrote
  is confirmed with no row read on the server, counted.
- **T-REPLICA-2. One transaction per message.** The client's process is ended
  at each point between receiving a frame and syncing it, by fault injection
  in the file layer. After each, with one instance writing, every hold's rows
  equal a fresh read at the positions the hold states. With a pending event
  and a provisional overlay on screen, no table of the replica holds a row of
  either.
- **T-REPLICA-3. Labels across sessions.** Two sessions in turn deliver
  rows whose label entries have different session numbers for equal
  labels, and the same number for different labels. Every kept row reads
  back with the label it was delivered with, and the kernel in the client
  gives each prediction the verdict of a client with no replica.
- **T-REPLICA-4. Local evaluation.** For every view of the conformance
  workloads that is granted an input hold, the client's result for a
  generated sequence of windows, orders, and commits equals the server's
  for the same reader at the same positions. A commit that adds a row
  withheld from the reader changes the hold to an output hold in the same
  frame, and the bytes sent to the reader equal those of a world in which
  the strict read was refused. A view that reads another space is not
  granted one.
- **T-REPLICA-5. Below the floor.** A client stays away until the store
  trims past its positions. It receives a `first` for each hold, rows that
  were removed in between are gone from every table, and no error is
  shown. The same holds across a restore that raises the generation, with
  the pending events treated as CONN-16 states.
- **T-REPLICA-6. Access changes while away.** While a client is away, its
  reader loses access to some rows, to a whole space, and gains access to
  others. On return the client is sent a `first` for each hold and holds
  exactly what a new client of that reader is sent. While another client is
  away, a different principal joins the space and a third leaves: that client
  is caught up by changes. In two worlds that differ in a row the reader could
  not read at either time, every byte sent to the reader is equal. A reader
  that states positions from before its access began, and one that left and
  joined again in between, is each sent a `first`. A reader whose access is
  unchanged states positions and a hold it never had: it is sent no removal
  for a row it could not read then, where the two worlds differ in such a row
  that was removed in between.
- **T-REPLICA-7. Holding ahead.** A client holds an extent of 500 rows
  around a window of 50 and scrolls through it with no message sent. It
  holds ten linked instances and opens one with no wait. A request over
  each bound of `welcome` is refused with the bound. When the last mounted
  subscription of a space ends, the space parks at the time it would with
  no held subscription, each hold gets `released`, and no lease on another
  space outlives the mounted view. With the space's memory at its budget,
  held subscriptions are released and no mounted subscription is answered
  `busy`. A held subscription is sent no `presence`, and the room shows no
  entry for its session.
- **T-REPLICA-8. Events with no connection.** With the server stopped, a
  person makes ten gestures, of which two depend on the first, one cannot
  be predicted, and one writes only session-scope rows. The process is
  restarted. All are shown as before. With the server running after longer
  than the retry window, each unsent event is sent once and commits once.
  With a conflicting commit made in between, the first is refused, its two
  dependents are removed, the draft is returned, and the three are in the
  list. An event cut off while being sent is resolved through `outcome`
  and is never sent a second time outside the retry window. A trusted
  action cannot be taken while stopped.
- **T-REPLICA-9. Readers.** On one device a person, a profile of that
  person, and a session of the person with a narrowed scope each open the
  same space. Each replica holds only what its own sessions were sent,
  shown by reading each file. Signing the person out removes that file and
  its key and leaves the others.
- **T-REPLICA-10. Removal.** A member is removed while its client is
  connected: the rows leave the replica in the frame's transaction, and
  the file holds none of them after a vacuum. A delegation is revoked: the
  replica is removed and its unsettled events are kept. A device that
  stays disconnected past the stated lifetime shows nothing of the hold at
  its next start. A row past its label's expiry is not shown. A row under
  a label declared not kept is in no table.
- **T-REPLICA-11. Budget and damage.** With a small budget, holds are
  removed in the stated order, each whole, and unsettled events and
  session rows are never removed. A file with a damaged page, and a file
  of an unknown format, are discarded, and the unsettled events are sent
  after it. A build that replaces another reads the earlier build's
  events.
- **T-REPLICA-12. A plan upgrade while away.** While a client is away its
  space moves to a plan that adds a field to one relation, leaves a second
  unchanged, and migrates values in a third without changing its layout.
  On return the first relation's table is made again and filled, the
  second and third are caught up by changes, and every view equals a new
  client's. A queued event whose handler the new plan keeps commits, and
  one whose handler it lacks is listed.
- **T-REPLICA-13. Platforms.** With the origin's storage deleted, the
  client starts as a new one. On each platform that has a key store, the
  file read without the key yields no row. The time from start to a drawn
  screen from the replica, and the WebAssembly build's size with SQLite,
  are reported. With every write to the file delayed, the time from a
  gesture to its change list and from a frame to its change list is what
  it is with no delay (REPLICA-51).
- **T-REPLICA-14. Several instances.** Three instances of one reader, as tabs
  in the browser run and as processes in the native run, hold overlapping
  extents of one list, a shared input hold, and a view each of their own. A
  generated schedule delays each instance's writes by a different amount while
  commits put, change, and remove rows. After every write transaction, each
  hold's `held_output` equals a fresh read at the positions the hold states,
  no row of a relation table is older than the positions of a hold that
  accounts for it, and no hold accounts for a row that a frame at or before
  its positions removed. After all three catch up, every table equals a fresh
  read. The instance that holds the file in the browser run is ended while the
  others have writes outstanding: another takes the file, no write is lost,
  and none is applied to a worse effect by being repeated. An instance with
  three unsent events is ended and does not return: one other instance sends
  each once, and with both others started at the same moment still one sends
  them. That instance returns while its queue is being sent and sends nothing
  of it. With a small budget, eviction in one instance removes nothing inside
  a window another has mounted. A person signs out in one instance: the others
  stop showing the reader's rows and end their sessions, both with the notice
  delivered and with it dropped.

## Interfaces to other modules

- [Core execution](04-core-execution.md) includes the SQLite binding in
  the browser build and adds the entry by which a host opens a replica.
- [Store and commit](06-store-and-commit.md) gives the table layout, the
  history floor, and the change index this module reads through.
- [Queries, views, and rules](07-queries-views-and-rules.md) evaluates a
  view over a replica as over a store, and treats weak demand apart from a
  consumer.
- [Labels and policy](08-labels-and-policy.md) holds the two rulings this
  module needs.
- [Client and rendering](09-client-and-rendering.md) gains the fields
  `extent`, `held`, and the hold's kind on `subscribe` and `window`, the
  message `released`, and the states of a view. It places the replica in
  the native host of an application that draws in web views, and keeps a
  widget from opening it.
- [Lifecycle and migration](13-lifecycle-and-migration.md) gives the
  comparison of two plans by field identifier.
- [Connection and compatibility](17-connection-and-compatibility.md) names
  the feature `replica`, which covers every field and message this module
  adds, states the bounds in `welcome`, and lists what is kept.

## Rulings needed

Two items are rows of
[Rulings needed](08-labels-and-policy.md#rulings-needed) and are open.
Each is built as proposed, behind a setting that is off by default
(REPLICA-38).

| Item | Why it needs a ruling |
| --- | --- |
| A copy at rest on the viewer's device | REPLICA-38 keeps a delivered row on the device of the session that received it, and REPLICA-39 lets a policy forbid that. The specification has to say whether a delivery permits such a copy, for how long after access ends an unreachable copy may be shown, and how a policy states that rows are not kept |
| A view evaluated by its reader's client | REPLICA-10 sends a reader the input rows of a view and lets the client compute the result, only where no input row is withheld from the reader. The specification has to say whether the change from local evaluation to evaluation on the server, when a withheld row arrives, reveals more than the refusal of a strict read does |

## Open questions

- **Access that changes with no grant.** REPLICA-21 reads the member
  relation, the grants, and the policy position. A label that names
  principals or expires changes what a reader may read with none of those
  moving. REPLICA-52 covers each row as it changes. Whether any such
  change needs a whole `first` has to be shown or ruled out with the
  kernel's rules for those labels.
- **A policy position that moved.** It sends every returning client of
  the space a `first`. It moves when declared labels change, which is
  expected at a plan upgrade only. A condition per viewer class would
  cost less and is not specified.
- **A key from the person's unlock in a browser.** Without one, a
  browser's replica is not encrypted. Whether the shell can derive a key
  when the person unlocks their identity, and what a tab does before the
  unlock, depends on how the shell holds keys
  ([Identity and delegation](22-identity-and-delegation.md)).
- **Opening the file from several tabs at once.** REPLICA-49 has one
  worker hold the file. SQLite's WebAssembly build has a second file
  layer that takes and releases its access handles around each operation
  so that several workers take turns, and one browser has an access mode
  that is not exclusive. The first needs cross-origin isolation of the
  page, which limits what the shell embeds. The cost of each per
  transaction, the rate of contention with several tabs applying frames,
  and the behavior of each of the three browsers are not measured. Until
  they are, the single holder stands.
- **One core for several surfaces.** REPLICA-58 sends two instances the
  same deltas. One core that serves every tab or window of a reader
  would have one session, one memory image, and one queue. It needs an
  owner that outlives a tab. An application with web views has one, its
  own process, and CLIENT-122 specifies one core there. For the tabs of a
  browser the question is open. The replica's tables do not change for
  it.
- **Showing another instance's pending events.** REPLICA-7 writes no
  prediction to a row, so one tab does not show what another has pending.
  It could, by reading the other's records in `events` and predicting
  them itself. Whether a person expects that is not known.
- **The cost of SQLite in the browser build.** REPLICA-50 measures it. If
  the build exceeds its ceiling, the alternatives are a second file loaded
  after the first screen, or a browser replica that keeps output holds
  only. Neither is chosen.
- **How an author writes a holding hint** (REPLICA-25), and whether the
  compiler can propose them from a view's shape.
- **Search over an input hold.** A text index could be built in the
  client from held rows (D21). Embedding vectors would have to be sent.
  Until this is decided a view that searches is an output hold
  (REPLICA-10).
- **Files.** A row holds a blob reference and not the bytes (EFFECT-57).
  Whether a client keeps blobs, under which budget, and how their labels
  are kept is not specified.
- **Whether a bounded queue is enough for writes with no connection.**
  REPLICA-34 has bounds with no defaults. A long queue behind one refused
  event is removed with it, and what a person can do with that list has
  not been tried with people.
- **The numbers.** The lifetime of an unconfirmed hold, the bounds of
  REPLICA-26 and REPLICA-34, the default budget, and a target for the
  time from start to a drawn screen are configuration with no default.
- **Catching up from the batch log or the change index.** The server on
  `compiled-row/v2` rebuilds the earlier window from the batch log. An
  input hold needs the change index (REPLICA-11). Whether an output hold
  moves to it as well is decided by a count of work.
