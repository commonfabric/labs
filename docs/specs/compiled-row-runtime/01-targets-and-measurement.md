# Targets and measurement

Module 01 of [the runtime](README.md). It states what the design
is held to: latency targets end to end and on the server, the counts of work
behind them, how a figure is taken, and the gate that decides whether work
continues. Review it with knowledge of performance work and of the benchmark
harness.

Every other module's design follows from the arithmetic here. A reviewer who
disagrees with a target should say so here first, because a different target
changes the design.

## End-to-end targets

The aim is an improvement of one to two orders of magnitude on workloads that
runtime overhead dominates. The gate is stated end to end, as median and 95th
percentile.

| Scenario | Measured from, to | Median | p95 |
| --- | --- | --- | --- |
| Cold open of an existing Home or room | Navigation, to an interactive first screen | 250 ms | 500 ms |
| First-time Home creation | Navigation, through durable creation, to a usable onboarding action | 500 ms | 1 s |
| Shared edit, second viewer | The author's gesture, to a second viewer seeing the committed result | 100 ms | 250 ms |
| Shared edit, local feedback | The author's gesture, to the author's own screen | One frame | 50 ms |
| Shared edit, durable confirmation | The author's gesture, to the author holding the durable outcome | 100 ms | 200 ms |
| Shared edit, convergence | The author's gesture, to all three viewers showing the result | 150 ms | 300 ms |
| Reviewed action, durable confirmation | The author's gesture on a `TrustedActionWrite` control, with wishes, links, file references, and member instances active, to the author holding the durable outcome | 75 ms | 140 ms |
| Reviewed action, second viewer | The author's gesture on that reviewed control, to a second viewer seeing the committed result | 85 ms | 160 ms |
| High-frequency burst edit, pending reflection | An edit during a typing or slider burst, to a second viewer's screen showing the pending change | 65 ms | 110 ms |
| High-frequency burst edit, pending reflection on loopback | The same, with no injected network delay | 12 ms | 25 ms |
| Unsealed burst edit, revert on a second viewer | Expiry of the seal deadline on the server, to a second viewer's screen returning to confirmed state | 35 ms | 65 ms |

What a first screen is: a Home shows the correct profile and selectable rooms,
and a room shows the latest messages in order, with author badges and a
working composer. The committed result of a shared edit includes whatever it
changes for the viewer: a tally, an ordering, or the contents of a page.

Conditions:

- CFC is enforced, the space's access-control list is enforced, and commits are
  durable on a file-backed store.
- The round-trip time between client and server is 50 ms, apart from rows
  explicitly labeled `on loopback`, which run and take their control with
  no injected network delay.
- The connection is already open and authenticated when the clock starts.
- A cold open starts with the space parked on disk on the server and with the
  client holding nothing about the content being opened. The client may hold
  the shell's code and caches for other content. A template the client has
  never received counts as unseen content, so the target covers delivering it.
- A shared edit starts with the views already open on three clients.
- The visible window is held fixed, and each target holds as unrelated history
  in the space grows.

## Server targets

Some computations run entirely on servers, where no client round trip hides
the server's cost. For these the aim is an improvement of at least a
hundredfold over the Cell runtime wherever it has a counterpart, and the gate
is the figures below, as median and 95th percentile.

A view is _maintained_ when it has a consumer and is kept current at each
commit, _parked_ when it keeps its state and the position it was computed at
but is not touched by writes, and _cold_ when nothing is kept for it. A space
is _parked on disk_ when the server holds nothing for it in memory and has no
file open for it.

Within one space:

| Operation | Median | p95 |
| --- | --- | --- |
| One event: its handler, its CFC check, and one incremental derivation step | 0.2 ms | 0.8 ms |
| The same, through the durable commit | 1.5 ms | 4.0 ms |
| One discrete signed event (non-reviewed): ML-DSA-65 verification, handler, CFC check, and one incremental derivation step | 0.25 ms | 0.8 ms |
| The same non-reviewed signed event (whose batch makes no SERVER-48 restore-journal change), through the durable commit | 1.5 ms | 4.0 ms |
| One reviewed gesture (`TrustedActionWrite`): ML-DSA-65 verification, labeled render-slice and disclosure recomputation, handler, CFC check, monotone-plane claim consumption, and both the space commit and the directory restore-journal sync (SERVER-48) | 2.8 ms | 6.5 ms |
| One high-frequency micro-frame: keyed-hash check, handler, CFC check, speculative `live_root` update, and provisional delta queued | 0.15 ms | 0.5 ms |
| A batch seal of 32 micro-frames: one ML-DSA-65 verification, coalesced row write, and one durable commit | 1.8 ms | 4.5 ms |
| Revert of an unsealed micro-frame chain at its seal deadline, with revert deltas queued | 0.10 ms | 0.40 ms |
| A burst of 100 concurrent events aimed at one pattern, until all are durably settled, with no commit rolled back for a conflict | 25 ms | 60 ms |
| A two-hop join or walk over 2,000 rows, with no state kept for it | 0.4 ms | 1.0 ms |
| The CFC check of a commit with 800 reads and 200 writes | 0.1 ms | 0.3 ms |

Reads on demand:

| Operation | Median | p95 |
| --- | --- | --- |
| Read a 50-row window of a maintained view | 0.1 ms | 0.4 ms |
| Read a board summary of about 200 rows from a maintained view | 1.5 ms | 4.0 ms |
| Read a parked view that has not changed | 0.02 ms | 0.1 ms |
| Bring a parked view up to date with 50 changes that concern it, among 10,000 commits that do not | 1.0 ms | 3.0 ms |
| Read a cold view once over 1,000 rows already in memory, writing nothing durable and retaining no heap after returning. A `skip` read that owes an audit record is a durable event and has that target (VIEW-10). | 1.5 ms | 4.0 ms |
| Wake a space parked on disk, and return a read or fire a rule | 15 ms | 40 ms |

Across spaces on one server:

| Operation | Median | p95 |
| --- | --- | --- |
| Read a mounted wish or foreign instance export whose published revision has not changed | 0.02 ms | 0.08 ms |
| A join across two spaces, or following a statement into another space | 0.3 ms | 1.0 ms |
| Hot one-hop derived view propagation in memory, from a producer space's published head to a consumer space's maintained view head and subscriber delta queued | 0.35 ms | 1.0 ms |
| Hot three-hop diamond propagation ($C \to \{B_1, B_2\} \to A$) at 10,000 rows per space, evaluating $A$ once while 10,000 parked consumers stay asleep | 0.80 ms | 2.2 ms |
| Hot fan-out from one producer commit to 100 open consumer spaces in parallel, while 10,000 parked consumers stay asleep | 3.0 ms | 8.0 ms |
| Hot cross-space membership revocation propagation in memory, from a 10,000-member space's published revocation head across two derived hops to subscriber removal deltas queued | 0.50 ms | 1.5 ms |
| A rule in one space fired by a commit in another, through both durable commits | 3.0 ms | 8.0 ms |
| Cold three-hop chain wake and incremental catch-up ($C \to B \to A$ parked on solid-state storage, 50 relevant changes across 50 distinct keys among 10,000 commits in $C$ updating 50 projected rows in $B$ and 50 projected rows in $A$, persisting those rows and updated watermarks on $B$ and $A$ under sustained demand) | 22 ms | 50 ms |
| Cold three-hop chain read once (`subscribe` with `once`, catching up $C \to B \to A$ transiently in read-only mode across those 50 distinct-key changes among 10,000 commits in $C$ with zero durable catch-up writes across all three spaces, apart from a `skip` read that owes a VIEW-10 audit record) | 18 ms | 42 ms |
| Read a summary and its labels from 100 spaces in parallel | 5 ms | 15 ms |
| The same when all 100 spaces start parked on local solid-state storage | 40 ms | 100 ms |

Across servers, with a 50 ms round trip between them:

| Operation | Median | p95 | Sequential round trips between servers |
| --- | --- | --- | --- |
| Read from a mirror of a remote projection, held under a current lease | 0.5 ms | 1.5 ms | None |
| A write on a remote server, until a local view or rule has been updated from it and committed | 30 ms | 65 ms | Half: one push |
| A read that reaches 1 to 20 spaces on remote servers, through several hops, from parked or cold views | 55 ms | 90 ms | At most one, with all requests sent together |
| The same when the remote spaces start parked on disk | 70 ms | 130 ms | At most one |
| A commit that depends on remote state being current | 55 ms | 100 ms | One, with all requests sent together, then the local durable commit |

Conditions:

- CFC is enforced on every path, and every committing path syncs to disk.
- Each operation has a count of work fixed by its plan: rows read, pages read,
  syncs, and sequential round trips between servers. Each target and each
  count holds unchanged as unrelated history grows from 100 rows to 10,000 and
  beyond.
- A space parked on disk starts with none of its own state in memory. State
  the process shares among spaces, such as a plan's code loaded by its hash,
  may already be present.
- The durable figures assume storage whose sync reaches stable media in about
  a millisecond, so the reference hardware is part of the target and is named
  in [Reference hardware](#reference-hardware).

## Search targets

A search runs on the server and is measured like the server targets, on
the search workload. Today's runtime has no search on the server, so these
targets have floors and no control (TGT-16).

| Operation | Median | p95 |
| --- | --- | --- |
| A 20-row window of a text search for three words over 100,000 rows of about 200 words each, of which up to 10,000 match, with no state kept for it | 8 ms | 20 ms |
| The same window of a maintained text search, after a commit that changes a searched field in a class the view reads | 8 ms | 20 ms |
| A 20-row window of a nearest search over 50,000 vectors of 768 dimensions, with the relation in memory | 10 ms | 25 ms |
| The same with the relation not loaded, through the vector index | 40 ms | 100 ms |
| One event that writes a searched field of about 200 words and the row's vector, through the durable commit | 2.0 ms | 5.0 ms |

Conditions:

- The conditions of the server targets hold.
- The rows the viewer may read are in 10 contribution classes, and 10 other
  classes hold as many rows that the viewer may not read.
- Vectors are given as values, or come from a test connector that returns
  fixed vectors, so no model's time is part of a figure.
- Each figure is taken at 10,000 and at 100,000 rows (TGT-32), and the
  entries or vectors the search read are printed beside it.

## Mixed-kind targets

A collection whose members are instances of plans its reader does not name
is held to the targets of the same collection with one plan. These figures
state that. Today's runtime has no such collection, so they have floors and
no control (TGT-16).

| Operation | Median | p95 |
| --- | --- | --- |
| Cold open of a list of 1,000 messages of 10 plans, from navigation to an interactive first screen of 50 messages | 250 ms | 500 ms |
| The same when the 50 messages are of 50 plans and the client holds none of them | 250 ms | 500 ms |
| Read a 50-row window of a maintained board of 10,000 topics, each of a different plan, ordered by a field of the interface | 0.1 ms | 0.4 ms |
| Wake that board from parked on disk, and return its first window | 15 ms | 40 ms |
| One event that changes a topic's title, through the durable commit, with the board's order updated | 1.5 ms | 4.0 ms |
| Adding a topic of a plan the space does not hold, where the process holds the verified plan by its hash, through the shape check and the durable commit | 2.0 ms | 5.0 ms |
| Shared edit of a topic of a plan the second viewer's client does not hold, from the author's gesture to the second viewer seeing the board's row change | 100 ms | 250 ms |

Conditions:

- The conditions of the end-to-end targets hold for the first, second, and
  last rows, and those of the server targets for the others.
- Each figure is taken with 1 plan, 10 plans, 100 plans, and one plan per
  member, and at 1,000 and 10,000 members (TGT-32). The first figure of
  each set is the same collection with one plan, and the others are printed
  beside it.
- The plan evaluations, the plans loaded on the server, the plans sent to
  the client, and the rows read are counted and printed beside each
  figure. A window over fields of the interface loads and evaluates no
  member plan (VIEW-78).
- Verifying a plan the process has not seen is measured and printed apart,
  and is not part of a figure.

## Shared-text targets

Taken on the "A shared note" workload: a text of 100,000 characters with
200 comments, and five people typing five edits a second each.

| Operation | Median | p95 |
| --- | --- | --- |
| A person's own keystroke shown in their editor | In the same frame, with no round trip | The same |
| An edit, durable on the server, with the anchors after it moved | 1.5 ms | 4.0 ms |
| One person's edit shown in another person's editor | 100 ms | 250 ms |
| A comment added on a selection, shown to both with its highlight | 100 ms | 250 ms |
| Cold open of the note to an editor that accepts typing | 250 ms | 500 ms |
| A caret shown in another person's editor | 100 ms | 250 ms |

- The rows written and the bytes written per edit are counted and printed,
  at 1,000, 100,000, and 1,000,000 characters and at 0, 200, and 5,000
  comments (STORE-80, DATA-86).

## Large-store targets

A space that mirrors a store kept elsewhere holds far more rows and far more
text than the other workloads. A large personal mail store is 215,000
messages with 1.6 GB of body text, and the design size is 1,000,000 messages
with 10 GB of text in one space. These targets state that the server targets
hold at that size, and add what only a store of that size is held to: a bulk
write, the memory the server holds, and the size on disk. They are taken on
the "A mirrored store" workload and measured like the server targets.
Today's runtime holds no such store, so they have floors and no control
(TGT-16).

Each row holds at 215,000 messages and at 1,000,000 messages.

| Operation | Median | p95 |
| --- | --- | --- |
| Read a 50-row window of a collection in a stored order: the 50 newest messages | 0.1 ms | 0.4 ms |
| Read a 50-row window of the rows that hold one value of a field, in a stored order: the newest messages of one sender | 0.1 ms | 0.4 ms |
| One event that creates a row, or that changes a row it finds by the value of a field, through the durable commit | 1.5 ms | 4.0 ms |
| Wake the space from parked on disk, and return the first of these windows | 15 ms | 40 ms |
| A 50-row window of a text search for three words, at 100,000 messages | 8 ms | 20 ms |
| The same search at 215,000 and at 1,000,000 messages | Twice its floor | Twice its floor |

The rows of the next table are bounds. The 95th percentile of the samples
holds each bound that is a time.

| What is bounded | Bound |
| --- | --- |
| Read the newest row for each value of a field, as a 50-row window in the order of those rows: the newest message of each of the 50 most recent conversations | 5 ms |
| A new row, from the admission of the event that creates it until the frame that holds it is handed to a subscriber's socket | 10 ms |
| A bulk write of rows with their text | At least 400 messages and 3 MB of text a second, which writes 215,000 messages in 10 minutes. The rate over the last tenth of the rows is at least half the rate over the first tenth. |
| What one event of a bulk write carries | At least 1,000 rows or 8 MB |
| The memory the server holds for the space while one session subscribes to the list of conversations and to one conversation | 200 MB |
| The size of the space's files, as a multiple of the bytes of text the space holds | 3. A design may take up to 5 where the record states the time the larger size buys. |
| One text value | At least 1 MiB |
| A bound of the server that a request reaches | The request is refused with the bound's name and its value, and the space returns the next request's result ([Invocation and outcomes](20-invocation-and-outcomes.md#what-an-outcome-holds)) |

Conditions:

- The conditions of the server targets hold. CFC is enforced on every path,
  every committing path syncs, and every row of the store is written by the
  workload's own verbs (TGT-14).
- Every figure is taken at 1,000, 10,000, 100,000, 215,000, and 1,000,000
  messages with their bodies. For every figure but the text search, the
  largest of the five is at most twice the smallest (TGT-42), and the rows
  read and the pages read are printed beside the figure and are equal at
  the five sizes.
- The text search gives its best rows up to the bound of
  [SEARCH-44](15-search.md), with the rows and the scores that scoring the
  rows SEARCH-46 names gives: every match, or a bounded number of the matches
  where more match than its bound. Where the query holds a word that few rows
  hold, the engine may leave the lists of the other words unread past the rows
  that word names (SEARCH-45). Where every word is in most rows, it scores no
  more rows than the bound of SEARCH-46, and it reads each word's list once to
  count the rows that hold the word, so that part of its work grows with the
  store. Its figure is held at each size to twice its floor at that size. The
  rows that match and the entries of the index read are printed beside it, and
  the entries read are those of the query's words in the parts the viewer
  reads.
- A read figure is also taken by a row client in another process on the same
  machine. That figure has an endpoint of its own (TGT-2), and it is at most
  twice its floor plus 1 ms.
- The memory is the resident memory of a server process that holds this one
  space, less that of the same process holding an empty space, taken from
  outside the engine (TGT-33).
- The bulk write is timed by one client that sends each event when the
  outcome of the one before it arrives, from the first event sent to the
  last outcome received.

The other workloads stop at 10,000 rows, and a search at 100,000. A store of
a million rows is the case in which an evaluation that loads a relation, or
that passes over it, misses every figure above while meeting the figures at
10,000 rows. These targets are what makes an index the only acceptable
answer to a window, a lookup by a value, and a search, and what bounds the
server's memory by what is read and not by what is stored.

## What the end-to-end budgets leave

At 50 ms per round trip, most of each budget is network time, so the number of
sequential round trips is the first design constraint.

| Target (median) | Network | Left for server and client |
| --- | --- | --- |
| Second viewer, 100 ms | 50 ms: one hop in, one hop out | 50 ms for the durable commit, fan-out, and render |
| Durable confirmation, 100 ms | 50 ms | 50 ms, including the sync to disk |
| Cold open, 250 ms | 50 ms for one round trip | 200 ms for waking the space, computing the first screen, and rendering it |
| Home creation, 500 ms | 50 to 100 ms | About 400 ms |

Four constraints follow:

1. **A first screen is one request and one response.** The response carries
   every template the client lacks, the rows, and their labels. The client
   never fetches a template and then its rows, or a row and then its children.
2. **An edit is one hop in and one hop out.** The server commits and sends the
   result to every viewer without a further exchange.
3. **Waking a space costs the same whatever its history.** No pattern is
   compiled or evaluated, and no log is replayed, to open a space.
4. **Local feedback does not wait for the server.** The client predicts the
   result of the author's own gesture.

## What the server budgets leave

The server targets are in the range where a single call, sync, or hop is a
large part of the budget.

| Target (median) | Arithmetic | What it forces |
| --- | --- | --- |
| One durable event, 1.5 ms | 0.2 ms of computation leaves 1.3 ms | One sync, on storage that completes it within that time |
| Burst of 100, 25 ms | 100 events at 0.2 ms is 20 ms, which leaves 5 ms | A few syncs for the whole burst. One per event would take 130 ms. |
| Two-hop join over 2,000 rows, 0.4 ms | 4,000 hops, 100 ns each | Following a reference is a memory read, not a keyed lookup in the store |
| Check of 800 reads and 200 writes, 0.1 ms | 1,000 items, 100 ns each | No per-row work beyond reading a label identifier |
| Parked view unchanged, 0.02 ms | 20 µs in total | A comparison of positions, with no read of rows |
| Catch-up of 50 among 10,000, 1.0 ms | 20 µs per relevant change | The 50 are found by an index, and the 10,000 are not scanned |
| Wake from disk, 15 ms | Open a file, read, return | No plan compiled, no log replayed, no operator rebuilt that the request does not use |
| Rule across two spaces, 3.0 ms | Two durable events at 1.5 ms is 3.0 ms | Nothing is left for the hand-off, so no tick or queue sits between the two commits |
| 100 spaces from disk, 40 ms | 0.4 ms per space in sequence, against 15 ms for one wake | Reading a summary from a parked space costs a few pages, or the reads run in parallel, or both |
| Read across servers, 55 ms | 50 ms of network leaves 5 ms | One round trip, so every remote request leaves at once |

Eight constraints follow:

1. **A warm space reads from memory.** Handlers, operators, and checks make no
   call into the store. The store is written at commit, and read when a
   relation is first loaded or when an index answers a read in a space that
   has nothing loaded.
2. **A burst is one batch.** Events queued together are ordered, run, checked,
   and written with one sync, and each still has its own outcome.
3. **A check costs per distinct label, not per row.**
4. **A parked view knows whether it is current without reading its inputs**,
   and finds the changes that concern it without reading the others.
5. **A read that is asked for once leaves nothing behind**: no subscription,
   no durable write, and no operator state.
6. **Waking a space reads a bounded number of pages**, and a rule can be due
   in a space that has nothing in memory.
7. **A read does not queue behind another space's writes.** Reading a space
   needs no event in that space's sequencer.
8. **A query that crosses servers has one remote stage.** Its number of
   sequential round trips between servers is fixed by its plan, and no
   response is needed to decide where the next request goes.

## Workloads

A target is measured on a named workload. Each workload is an existing
pattern, rewritten in [the pattern language](02-pattern-language.md), with a
fixed data set and a fixed sequence of actions. "A mixed list", "A
mixed board", and "Chat extensions" are the exceptions: they are written
for this specification,
to exercise a collection whose members are of kinds its reader does not
name.

| Workload | What it is | Targets it covers |
| --- | --- | --- |
| One vote | A cast and a recast in Lunch Poll at ten voters and ten options, with the tally and its labels, and three viewers in browsers | The four shared-edit targets |
| A room | Opening a FabriChat room and sending a message, at 30 and 120 messages. Message rows own state and embed sub-patterns, and one message is of a pattern the room's plan does not name. | Cold open, and the first-screen options |
| A Home | First-time creation and a cold open | Home creation, instantiation, and values from other spaces |
| A board | Creating a topic and loading a Topics board at 100, 1,000, and 10,000 topics, with a private backlink and two concurrent creates | Windows over large relations, backlinks, and history independence |
| Server operations | One benchmark per row of the server tables, in one process with no client | The server targets within one space and on demand |
| Many spaces | A join across two spaces, a rule fired across spaces, and a read of 100 spaces in memory and parked | The server targets across spaces |
| Two servers | Two server processes with an injected round trip: a mirror, a pushed delta, a read across 20 remote spaces, a fenced commit, and a revocation racing each | The server targets across servers |
| A mixed list | A chat of 1,000 messages that are instances of 10 plans exporting one interface, with one more plan installed while the chat is open. The plans supply the interface's title differently: one stores it, one computes it, one binds it to another instance's output, and one row has it overridden. Members carry different confidentiality and integrity labels and a nested field with a label of its own. Each member's view has a verb and a writable field. | The mixed-kind targets for a list, with the counts of T-DATA-12, T-DATA-9, and T-LABEL-13 |
| A mixed board | The Topics board at 1,000 and 10,000 topics, where every topic is an instance of a plan that exports the board's minimum (a title, a status, an order, and a text to show) and may be of a different plan: 1, 10, and 100 plans, and one plan per topic. The board lists, orders, filters, and searches by the minimum, a topic is opened, edited, and created, and one create is of a plan the space does not hold. | The mixed-kind targets for a board, and the board's own targets at each number of plans |
| A shared note | One Markdown text of 100,000 characters in space scope, edited by five people at once through the code editor, with 200 comments that each hold a range and a thread of replies, a list of the comments beside the text, and a verb that appends a line while people type | The shared-text targets |
| Chat extensions | [Module 16](16-chat-extensions-workload.md): a chat whose source names no message kind and no reaction kind, with ten message kinds, an eleventh compiled while it is open, reaction kinds passed as pattern references between two chats, and a note edited by several people at once, at 1,000 and 10,000 messages | None of its own. It passes or fails on counts and observations. |
| A search | The Topics board's topics at 10,000 and 100,000, with bodies of about 200 words, searched by words over titles and bodies and by meaning | The search targets |
| A mirrored store | A mail connector's store mirrored into one space: one row for each message, with its conversation, its sender, its subject, a snippet, its time, and its body, at 1,000, 10,000, 100,000, 215,000, and 1,000,000 messages. The bodies average 7.3 KB to 215,000 messages, which is 1.6 GB of text there, and 10 KB at 1,000,000, which is 10 GB. A connector appends messages in batches and sends changed messages again by their key. A reader subscribes to the 50 newest messages, to one conversation, and to the newest message of each of the 50 most recent conversations, and searches the subjects, bodies, and senders. About one message in eight joins one of the 5,000 most recent conversations and the others start one, and a sender is drawn from 3,000 so that the most frequent holds about one message in nine. The data is generated from a seed and no real store is read. | The large-store targets |

## How a figure is taken

These rules apply to every figure anyone reports for this engine, in a
benchmark, a pull request, or a document.

- **TGT-1. A read is reported three times**: the first read, the read after a
  write that changes its result, and the first read by another viewer of the
  same label classes. A repeated identical read is a fourth row and is
  labeled as one. A headline never rests on the fourth row.
- **TGT-2. A figure names its endpoint.** Each row's stated start event,
  end event, and network delay are authoritative: an end-to-end figure
  starts at the row's declared gesture, navigation, or server deadline
  expiry and ends when the stated viewers' screens or outcomes show the
  result. A server figure starts when the request enters the core and ends
  when the stated outcome exists, durable where the target says durable. Two
  figures are compared only when they share an endpoint.
- **TGT-3. A figure that ends at a screen is taken in a browser**, against a
  server in another process.
- **TGT-4. Delay is injected on a socket between processes.** No constant is
  added to a measured time, and no round trip is simulated inside one
  process.
- **TGT-5. Counts of work are taken by instrumentation outside the code under
  test.** The transport counts round trips and bytes. The store's binding
  counts rows read, pages read, and syncs. The core's entry point counts
  entries. The code under test does not report its own counts.
- **TGT-6. A 95th percentile is taken from at least 300 samples.** A median
  is taken from at least 30.
- **TGT-7. Each sample is a fresh instance of the operation.** A sample that
  repeats the previous sample's work with nothing changed is a repeated read
  under TGT-1.
- **TGT-8. A comparison alternates its arms** on one machine in one session,
  as [the performance investigation skill](../../../skills/perf-investigation/SKILL.md)
  prescribes.
- **TGT-9. A figure says whether its path runs compiled patterns**, with the
  executor and the labels that production would use. A figure taken with a
  hand-built plan, a stubbed check, or a seeded store that bypassed handlers
  says so in the same row.
- **TGT-10. A durable figure is taken on the reference hardware** with a sync
  that reaches stable media. On macOS that requires SQLite's `fullfsync`.
- **TGT-11. One script produces the whole results table at one commit.** No
  figure is copied by hand into a document, a description, or a README.
- **TGT-12. Results are written to a record under `docs/history/`**, which
  says for each figure what it exercises and what it leaves out. This module
  holds targets and never results for this engine.
- **TGT-13. A size is measured on the wire.** A byte count for a response or
  a delta is taken from the transport for the same selection and the same
  viewer in both arms.
- **TGT-14. A seeded data set is produced by the workload's own
  handlers.** Nothing else writes the rows a benchmark measures.
- **TGT-23. A report names what it ran.** It lists the patterns and plans
  that executed, the number of rows the measured state held as read back
  from the store after seeding, where the input data came from, the machine,
  the machine's load, the sample count, and whether the path was warmed
  before timing.
- **TGT-24. A figure is named for what it measures.** Its name says what the
  timed region includes and what it leaves out. A count of syncs is taken
  from sync calls and not from a difference of positions. A figure for growth
  across a run takes its baseline before the first phase. A figure named
  after a scenario runs that scenario's pattern.
- **TGT-25. Inputs are tracked.** A data set is a file in the repository or
  the output of a generator in the repository. The record names, for each
  figure, the committed file and the command that produced it.
- **TGT-26. The arms of a comparison do the same work.** They perform the
  same operations on the same data for the same viewer, select the same
  fields, use the same sync call, and run the same number of repetitions.
  The benchmark checks that the two arms return the same result.
- **TGT-27. A timed result is checked.** Each benchmark compares the result
  it timed with the recomputing evaluator's result on the same state. No
  figure is reported for a workload whose tests of meaning in
  [Verification](14-verification.md) do not pass.
- **TGT-28. An expected refusal is asserted by its code.** Any other error
  fails the run. A workload that holds confidential data includes a viewer
  who is refused part of the timed result.
- **TGT-29. Wall-clock time is asserted by the results script and not by a
  unit test.** A unit test asserts counts of work. A latency is asserted on
  the reference hardware, at the target's value, with a stated tolerance. A
  threshold is never looser than the target it is named for.
- **TGT-30. An assertion is able to fail.** A value that the code under test
  sets from a constant, or copies from its request, is not asserted as a
  result. Each assertion on a count is shown to fail under a change that adds
  the work it counts.
- **TGT-31. A viewer is a separate runtime.** In a figure that has viewers,
  each viewer is its own client process or browser tab and makes its own
  read, filtered for it, through the transport. In a figure across servers,
  each server is its own process. Requests that a figure calls parallel are
  in flight at the same time.
- **TGT-32. Scale is varied on the data the operation reads.** History that
  a target calls unrelated includes writes to the relations the view reads
  that do not change its result, as well as writes to other relations. A
  join benchmark has many rows on each side.
- **TGT-33. A cold figure starts cold.** It starts in a fresh server
  process, with the plan loaded from the store and the space parked by the
  production path after its patterns have run. The record says whether the
  operating system's file cache held the space's pages. Memory per parked
  space is taken on spaces parked that way, after a collection, by
  measurement outside the engine.
- **TGT-34. A burst is one sample.** The median of a burst comes from
  repeated whole bursts. The events of a burst are sent concurrently, from
  separate clients where the target has clients.
- **TGT-35. A count covers all of the work.** Rows read include rows decoded
  from any stored form, such as a derived relation. Entries into the core
  and runs of a function are counted. Bytes are bytes on the wire.
- **TGT-36. A results table shows each figure beside its target and marks a
  miss as a miss.** A target or a budget changes only by a change to this
  module that states the reason. It is never changed to make a run pass.
- **TGT-37. One record holds a figure.** Any other document links to the
  record and does not restate the figure. A statement that a gate passed is
  made in a record.
- **TGT-38. A target that assumes parallel workers is measured with parallel
  workers.**
- **TGT-39. Seeded values agree with each other.** Where seed data holds two
  encodings of one value, such as a time as text and as a count, both are
  computed from one source value.
- **TGT-42. A figure stated at several sizes is reported at each.** The
  results table has one row for each size, with the figure, its counts of
  work, and its floor at that size, and it prints the ratio of the largest
  figure to the smallest. A figure taken only at the smallest size, or only
  at the largest, is not a figure for the target. Each size is a store
  written to that size by the workload's own verbs, and not a larger store
  read in part.

## Protocol, memory, and wake bounds

These general bounds apply across the standard workloads rather than the
five large-store sizes:

| What is bounded | Bound |
| --- | --- |
| Wire overhead of one high-frequency continuation `micro` frame (CONN-6 envelope without `request_id`, `session_slot`, `burst_slot`, `burst_seq`, and 16-byte keyed hash, apart from `step_bytes`), and of a burst's opening `micro` frame (also binding the 32-byte `space_digest` of SPACE-1, 32-byte `plan_hash`, direct `DATA-17` target identifiers, `burst_id`, optional `after_burst_id`, and `created_at_ms` to `burst_slot`) | At most 36 bytes on a continuation frame, and at most 256 bytes on an opening frame, measured on encoded CONN-2 vectors for both instance and rotated row-bound targets |
| Wire bytes of one key-indexed ML-DSA-65 interaction signature (`session_slot`, framing, and 3,309-byte signature, with no repeated public key) | At most 3,328 bytes |
| Server memory per additional active viewer class on the open 10,000-row board workload with one 50-row sorted window subscribed per class and user-partition and `Home` wish bindings held fixed | At most 64 KiB in both the space's allocator arena and process resident memory across 16 additional viewer classes, printed beside floor F42 |
| Parked non-rule-backed `DerivedExport` spaces woken on the foreground commit turn of an upstream space (and while `background_catchup` is `measure-only`) | 0 wakes, 0 pages read, and 0 bytes written (pages read and syncs of SERVER-63's optional idle `budgeted` sweep are counted and reported apart) |

## Controls

A control is the same scenario on the Cell runtime, under the conditions in
this module, recorded at one commit before any engine figure is reported.

- **TGT-15.** Every end-to-end target has a control for each scenario
  the Cell runtime has a counterpart for (listing any row with no
  counterpart, such as unsealed burst deadline revert, with the reason, as
  TGT-16 does), taken through
  [the multi-runtime harness](https://github.com/commonfabric/labs/blob/5e8bce9c85831e663bc99cd9f3344c19f926c198/patterns/integration/multi-runtime-harness.ts)
  from the row's declared start event to its declared end event (TGT-2)
  with an injected 50 ms round trip (or 0 ms for a row explicitly labeled
  `on loopback`), enforced access control, a file-backed store, and a parked
  start.
- **TGT-16.** Every server target has a control for each operation the Cell
  runtime has a counterpart for. The record lists the operations it has no
  counterpart for.
- **TGT-17.** A control and the figure it is compared with share an endpoint
  under TGT-2. Where the control benchmark ends somewhere else, the benchmark is
  changed first.
- **TGT-40.** A control runs the Cell runtime. A model of the Cell runtime
  written for a benchmark is not a control, and a hand-written floor is
  named a floor. A control is recorded at the current `main` under the
  conditions in this module. A figure quoted from an older record, taken
  under other conditions, is not a control.

## Floors

A floor is the same operation written by hand, in Rust, with no engine: an
indexed query in SQLite, a pass over column arrays in memory, or one
transaction with one sync.

- **TGT-18.** Every read and write target has a floor, run to a median and a
  95th percentile in the native build and, for what a browser does, in the
  WebAssembly build. A target that combines operations, such as a cold open
  or a read across servers, has as its floor a stated sum of the floors of
  its parts and of its injected round trips. A floor for a rate, for
  memory, or for a size on disk is one figure at each size it is stated at.
  A target that bounds a size or a count the engine accepts, such as what
  one event carries, has no floor: a test asserts it. The implementation
  plan holds the table that maps every target to its floors, and it names
  each target that has none.
- **TGT-19.** Every engine figure is printed beside its floor.
- **TGT-20.** An engine figure more than five times its floor is investigated
  before anything is built on it. A target missed while its counts of work
  are as designed is a constant factor: near the floor it means the target
  needs a different design, and far from it the engine has overhead to
  remove.

### What hand-written code has measured

These figures are context for the arithmetic in this module. They are not
results for this engine, and the floors of the implementation plan's first
milestone replace them. They were taken in December 2026 on an Apple M5 Max
with 18 cores and 128 GiB, under Deno 2.9.8, while the machine was under
load, so the absolute times are higher than an idle run gives. The source is
"Measured floors and controls" in ledger C of
[the lessons record](../../history/development/2026-12-09-compiled-relational-runtime-prototype/lessons.md).

One read of a board: filter, left join, projection, the first 50 rows by an
order key, and a label check per row. All four methods return the same rows.

| Method | 4,222 rows | 100,000 rows |
| --- | --- | --- |
| JavaScript over column arrays, projecting every row and then sorting | 1.8 ms | 144 ms |
| JavaScript over column arrays, taking the first 50 before projecting | 0.046 ms | 0.52 ms |
| SQLite, one prepared query on one index, read a row at a time | 0.070 ms | 0.079 ms |
| A kept sorted order, sliced | 0.016 ms | 0.021 ms |

One commit of one row in SQLite, per transaction:

| Setting | Median |
| --- | --- |
| `synchronous=FULL` without `fullfsync` | 0.09 to 0.11 ms |
| `synchronous=FULL` with `fullfsync` | 3.93 to 3.96 ms |
| `synchronous=OFF` | 0.01 to 0.03 ms |

Three things follow for the targets. A full recomputation of a window over a
few thousand rows in memory is within the read targets when the window is
taken before the projection, so recomputing first is a sound default (D11).
An index answers the same read in a time that does not grow with the
relation. On that laptop a sync that reaches stable media takes about 4 ms,
which is more than the median target for a durable event, so TGT-10 and the
choice of reference hardware decide whether the durable targets can hold.

One further measurement bounds the design of the core's entry points. A call
into a WebAssembly function that encodes its argument and decodes its result
cost about 15 µs, measured as 125 ms for 8,447 calls. Two such calls per row
over 4,222 rows cost more than the whole read by any method in the table
above. The count "never one entry per row" in
[Counts of work](#counts-of-work) follows from this.

## Counts of work

Each operation has counts fixed by its plan. A count is a requirement in the
same way a latency is.

| Operation | Count that is fixed |
| --- | --- |
| Any event | Counted for its batch as a whole: rows written to relation tables equal the sum of the handlers' own writes, and beside them the batch writes one log record in all, one `events` row for each event, any first-use `signers` row (STORE-86), and any changed `upstream_watermarks` row (STORE-87). Index entries and change-index entries are counted apart and are proportional to the rows written. |
| A batch | One database transaction and one sync |
| A batch that changes a grant, a revocation, or a consumed claim, that reserves or records an effect attempt, or that reserves a block of identifiers | One more transaction and sync, in the directory ([SERVER-48](11-server-host.md#configuration-deployment-and-backup)) |
| A read of a window | Rows read are proportional to the rows returned |
| A parked view that is current | No row read |
| A parked view catching up | Rows read are proportional to the changes that concern it |
| A cold read | No durable write, no subscription, no state kept |
| A wake from disk | Pages read are bounded and do not depend on history |
| Any request | A bounded number of entries into the core, never one per row |
| A read across servers | The number of sequential round trips stated in the plan's interface |
| A relation with no consumer and no rule | Nothing per write beyond the row |
| A discrete non-reviewed signed event whose batch makes no SERVER-48 restore-journal change | One message from client to server, zero pre-flight round trips, one ML-DSA-65 verification, one database transaction, and one sync (a non-reviewed event that modifies the monotone plane, such as `~space/leave`, or reserves an identifier block or effect attempt takes the second sequential directory sync of SERVER-48) |
| A reviewed action (`TrustedActionWrite`) that commits | One message from client to server, zero pre-flight round trips, one ML-DSA-65 verification, labeled render-slice and disclosure recomputation reading only the action's declared bindings, one space transaction and sync, and one sequential directory restore-journal transaction and sync for the consumed gesture claim before outcomes or confirmed subscriber deltas release (SERVER-48) |
| A burst of up to 32 micro-frames sealed by a standalone `seal` (or by an `event` whose batch makes no SERVER-48 restore-journal change, including a piggybacked reviewed action refused under CLIENT-72 so no gesture claim is consumed) | Zero syncs during the unsealed micro-frames, one ML-DSA-65 verification, one database transaction, and one sync at the seal (or two syncs across the space and directory files when a piggybacked reviewed action commits and consumes its gesture claim under SERVER-48) |
| A hot multi-hop wave across a DAG of open spaces | At most one evaluation turn per dirty open space in the wave, and zero opens of parked spaces that hold only derived-export edges |
| The first response of a cold open | Bytes on the wire within the budget that [Client and rendering](09-client-and-rendering.md) states |

- **TGT-21.** Each count is the same at 100, 1,000, and 10,000 rows of
  unrelated history with the visible window fixed.
- **TGT-22.** A test asserts each count. A count that changes fails the test
  whether or not the latency moved.

## Reference hardware

The durable targets depend on storage whose sync completes in about a
millisecond and reaches stable media, which in practice is an NVMe drive
with power-loss protection. The implementation plan names one server
machine and its sync call, and confirms by test that the call reaches
stable media. Durable targets are judged on that machine only. A run on
other hardware whose sync reaches stable media, such as macOS with
`fullfsync`, is durable and may take several times as long, and its figure
is reported as durable on other hardware. A run whose sync does not reach
stable media is reported as not durable.

## The gate

Work past Gate A of
[the implementation plan](../../history/plans/compiled-row-runtime/README.md), which
follows the milestone for many spaces, starts only if all of these hold. The
plan says which milestone each condition closes.

- The recomputing evaluator and the incremental one agree on every workload,
  the paired-worlds test finds no observation that differs, a batch agrees
  with its events committed one at a time, and the two builds of the core
  agree ([Verification](14-verification.md)).
- For every read target, the read after a write and another viewer's first
  read hold it as well as the repeated read does.
- Every target in this module holds at median and at the 95th percentile,
  under the stated conditions. The targets across servers need a second
  server host, which is built later than the rest. They are decided at the
  gate of the milestone that builds it, and nothing that depends on a
  second server is built before that gate holds. The large-store targets
  are decided at the gate of
  [the large-store lane](../../history/plans/compiled-row-runtime/large-store-lane.md),
  and the signed-interaction and speculative-burst targets and wire bounds
  (D52) are decided at the gate of
  [M8](../../history/plans/compiled-row-runtime/m8-client.md), which builds the
  client and session-signing slice. Every other target (including the
  single-server multi-hop wave, revocation, and zero-parked-wake targets of
  D50 and D51) is decided at the plan's Gate A.
- For every target decided at Gate A, each figure holds as unrelated history
  grows by a factor of ten and of one hundred with the visible window fixed,
  and every count of work for those operations holds under TGT-21 (while the
  history-scaling and work-count checks for across-server, large-store, and
  D52 signed-interaction and burst operations are decided at M10's, the
  large-store lane's, and M8's gates respectively).
- The workload patterns are written in the language with nothing encoded
  around it.

Missing the gate is a result. It is recorded under
`docs/history/development/performance/`, and this specification is revised or
archived.

If indexed rows alone account for most of the gain, that part is carried
forward, and the compiler, the store, and the renderer are evaluated
separately.

- **TGT-41.** How much of the gain indexed rows explain is measured by a
  matched comparison before the gate is decided. Each of the four workloads
  is run from the same events to the same visible endpoint, with the same
  authorization checks and the same durability, in two arrangements that
  differ only in storage: the rows in indexed tables as
  [Store and commit](06-store-and-commit.md) lays them out, and the same
  rows as one encoded document per entity with no index beyond its
  identifier. The gate's record states both figures for each target, and
  the difference is what indexing explains.

## Failure modes this design rules out

| Failure | Prevented by | Found by | Evidence |
| --- | --- | --- | --- |
| A headline read time is the median of repeated identical reads, which a result cache answers, while the first read scans the relation | TGT-1, TGT-7 | T-TGT-2 | B-115, B-166, C-168, C-179, A-011, A-243 |
| A 95th percentile is reported from seven samples, where it is the maximum, with no warm-up stated | TGT-6, TGT-23 | T-TGT-7 | B-115, C-169 |
| A latency "at 50 ms round trip" is a constant added to a time measured in one process | TGT-3, TGT-4 | T-TGT-4 | C-170, C-180, C-183, A-208 |
| "Servers" and "viewers" are objects in the benchmark's process, and "parallel" requests run one after another | TGT-31 | T-TGT-8 | C-144, C-145, C-177, C-183 |
| A count of round trips, rows, or bytes is incremented or set by the code being measured, or is an estimate | TGT-5, TGT-30, TGT-35 | T-TGT-3, T-TGT-9 | C-171, C-172, C-190, B-123 |
| A count of rows read stays at the window size while the store scans the whole relation, or while a saved state of the whole relation is decoded | TGT-5, TGT-35 | T-TGT-3, T-TGT-9 | C-172, A-009, B-092 |
| A ratio against the Cell runtime compares different workloads that end at different points | TGT-2, TGT-17, TGT-26 | T-TGT-1 | B-116, C-173, C-176 |
| The two sides of a comparison perform different operations, or one side is computed and the other captured | TGT-13, TGT-26 | T-TGT-10 | B-119, B-120 |
| A control is a model written for the benchmark, or a figure quoted from an older record taken under other conditions | TGT-15, TGT-16, TGT-40 | T-TGT-1 | C-173, C-174, A-068 |
| A storage comparison uses a sync that reaches stable media on one side and one that does not on the other | TGT-10, TGT-26 | T-TGT-5 | A-014, A-067, C-108 |
| A figure for a named pattern is taken on a hand-built plan, an inline stand-in, or a path with no executor attached | TGT-9, TGT-24 | T-TGT-1 | C-175, C-181, C-182, B-121 |
| A burst is timed as sequential calls with no view evaluated and no viewer, or as one commit of rows built before the clock started | TGT-2, TGT-31, TGT-34 | T-TGT-8 | C-176, C-177, B-116 |
| A cold open runs in a warm process on a hand-built plan with no browser, and the scale is varied on data the screen does not read | TGT-3, TGT-32, TGT-33 | T-TGT-11 | C-180, C-187 |
| Memory per parked space is taken on spaces that never ran a pattern | TGT-33 | T-TGT-11 | C-184, A-018 |
| A test of history independence writes the unrelated history to a relation the view does not read | TGT-21, TGT-32 | T-TGT-3 | C-179, C-127 |
| The seeded state is smaller than the scale the report states, or its source is misreported | TGT-23 | T-TGT-12 | B-124, B-126 |
| The data set is a file on one machine | TGT-25 | T-TGT-1 | C-178, B-129 |
| Seeded rows bypass the handlers, so they carry labels, issuers, and identities that real rows do not, and no viewer is refused | TGT-14, TGT-28 | T-TGT-6 | C-091, B-137 |
| Any exception counts as a correct refusal | TGT-28 | T-TGT-10 | B-122 |
| No benchmark compares what it timed with a recomputation, and performance is compared before the tests of meaning pass | TGT-27, the gate | T-TGT-10 | C-186, B-130 |
| A unit test asserts a wall-clock threshold and fails by noise, or asserts a threshold several times looser than the target | TGT-22, TGT-29 | T-TGT-3 | B-128, C-185, C-188 |
| An assertion checks a constant that the code under test wrote | TGT-30 | T-TGT-9 | C-190 |
| A missed target is presented against a looser figure, or a budget is raised to pass | TGT-19, TGT-36 | T-TGT-1 | C-189, A-065, A-347 to A-352 |
| One quantity appears with different values in a plan, a README, a description, and a record, and a plan states that its own gate passed | TGT-11, TGT-12, TGT-37 | T-TGT-1 | B-117, B-118, C-198, C-199, A-446 to A-463 |
| A figure cannot be reproduced at the commit it is reported for | TGT-11, TGT-23, TGT-25 | T-TGT-1 | C-191 |
| A target that depends on one worker per space is measured in one process on one thread | TGT-38 | T-TGT-8 | A-066 |
| The scenarios the targets name are not measured: a browser, three live viewers, a real transport, a real flush, a fresh process, concurrent writers | TGT-3, TGT-15, TGT-31, the workloads | T-TGT-1 | C-187, A-353 |
| Seed data gives two encodings of one instant that disagree | TGT-39 | T-TGT-12 | B-127 |
| A sync does not reach stable media, so "durable" figures are several times too low | TGT-10 | T-TGT-5 | C-108, A-014 |
| A per-row call across the boundary of the core dominates a read | The count for "any request", TGT-35 | T-TGT-3 | C-046, A-012, A-020 |
| The decision to go on depends on how much indexed storage explains, and no measurement isolates it | TGT-41 | T-TGT-13 | D-012 |
| A figure from a laptop whose sync reaches stable media is reported as not durable | Reference hardware | T-TGT-13 | D-027 |
| A pattern with wishes, links, blobs, membership, or reviewed actions falls off the incremental engine onto a full-relation scan, or adds a pre-flight nonce round trip | D50, D52, counts for reviewed actions and waves | T-TGT-15 | |
| An upstream commit wakes thousands of parked spaces that hold no rule trigger, or evaluates a diamond consumer twice in one wave | D51, counts for a hot multi-hop wave | T-TGT-15 | |

## Tests

- **T-TGT-1.** The results script runs every benchmark at one commit and
  writes one table. It fails if a row lacks a floor or its stated sum of
  floors, a control where one exists, or its counts. A row for a target
  that TGT-18 gives no floor names the test that asserts it.
- **T-TGT-2.** For each read benchmark, the harness asserts that the sample
  set contains first reads, reads after a write, and reads by another viewer,
  and reports them separately.
- **T-TGT-3.** For each operation in [Counts of work](#counts-of-work), a
  test runs it at three history sizes and asserts equal counts.
- **T-TGT-4.** The transport's injected delay is verified by timing an empty
  round trip.
- **T-TGT-5.** The sync is verified on the reference hardware by a
  power-loss or device-level check that the implementation plan specifies.
- **T-TGT-6.** For each workload, every row of the seeded state has an
  event of the workload's own handlers in the batch log that wrote it,
  under TGT-14.
- **T-TGT-7.** The harness refuses to print a 95th percentile from fewer
  than 300 samples or a median from fewer than 30, and prints the sample
  count and the warm-up in every row.
- **T-TGT-8.** For each benchmark with viewers or servers, the harness
  asserts that each is a distinct process or browser tab, and that a burst's
  events were in flight together, from timestamps the transport records.
- **T-TGT-9.** For each count in [Counts of work](#counts-of-work), a
  variant of the workload that adds one unit of that work, such as one more
  round trip, one more sync, or a scan of the relation, makes the count's
  assertion fail.
- **T-TGT-10.** Each benchmark's timed result equals the recomputing
  evaluator's on the same state. In a comparison, the two arms' results are
  equal. A benchmark that expects a refusal fails when an unrelated error is
  injected.
- **T-TGT-11.** A cold benchmark asserts that the server process was started
  for the sample, that no file of the space was open before the request, and
  that the space was parked by the production path after its patterns ran.
- **T-TGT-12.** Each benchmark reads back the size of its seeded state and
  fails when it is smaller than the scale its row states. Seeded times given
  in two encodings are equal.
- **T-TGT-13. The matched comparison.** The results script runs each
  workload in the two arrangements of TGT-41 and fails when
  the two runs differ in their events, their endpoint, their authorization
  checks, or their sync calls. Each figure is printed with the hardware it
  was taken on and whether its sync reached stable media.
- **T-TGT-14. Sizes.** The benchmark of each target that is stated at
  several sizes writes a store of each size through the workload's verbs,
  reads back the number of rows and the bytes of text it holds, and fails
  when either is below what the row states. For a target held to a ratio,
  it fails when the ratio of TGT-42 passes the target's bound, and when
  the rows read or the pages read differ between two sizes. A variant
  whose window is answered by a pass over the relation makes it fail. For
  the text search, it fails at any size where the figure passes twice its
  floor, or where the search reads an entry of the index that is not an
  entry of one of the query's words. For the rows that bound a size or a
  count, it sends one event of 1,000 rows and one of 8 MB, and stores and
  reads back one text value of 1 MiB, and fails when any of them is
  refused. It sends a request past a bound, and fails when the refusal
  lacks the bound's name or its value, or when the next request is not
  returned.
- **T-TGT-15. Signed interactions, speculative bursts, and multi-hop waves.**
  A reviewed action on a pattern that uses a wish, an outside link, a file
  reference, a member instance, and `TrustedActionWrite` is run at 100,
  1,000, and 10,000 rows: the transport counts one client message and zero
  pre-flight round trips, rows read at commit do not grow with the
  relation, and sync counts record both the space file and the directory
  restore journal for a committed reviewed action and for `~space/leave`
  (two syncs each under SERVER-48), versus one space sync and zero
  directory writes when a piggybacked reviewed `send` is refused under
  CLIENT-72 while its burst commits. A burst of 32 micro-frames followed by
  a standalone `seal` performs zero syncs before the seal and one ML-DSA-65
  verification and one sync at the seal, and the encoded CONN-2 vectors for
  opening and continuation micro-frames (for both instance and row-bound
  targets) and for key-indexed signatures hold the protocol bounds table.
  With 16 additional viewer classes subscribed to one 50-row sorted window
  each on the open 10,000-row board workload (holding user-partition and
  `Home` wish bindings fixed), both the space's arena and process resident
  memory grow by at most 64 KiB per additional viewer class. In a hot
  diamond ($C \to \{B_1, B_2\} \to A$) with 1,000 parked non-rule-backed
  derived-export consumers also bound to $C$ and `background_catchup` set to
  `measure-only`, a commit in $C$ evaluates $A$ once and performs zero wakes,
  zero page reads, and zero writes on the 1,000 parked files.

## Open questions

- The reference hardware is the machine that
  [M0.6](../../history/plans/compiled-row-runtime/m0-controls-and-floors.md)
  records, with its measured sync. What it is on shared cloud storage is
  the next question below.
- Whether the 95th percentile of the durable event (4.0 ms) can hold on
  shared cloud storage is not known.
- The size of the cap on machine-paced input, and the rate of the bound per
  principal, are decided in [Labels and policy](08-labels-and-policy.md) and
  change the burst target's conditions.
