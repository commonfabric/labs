# Harness runs and records

Module 28 of [the compiled row runtime](README.md). It specifies what
surrounds [the agent harness](26-agent-harness.md)'s loop: the commands of
its binary, sessions, the one protocol by which another program starts and
follows work, profiles, the worker that serves requests from patterns, and
the records a run leaves. Review it with knowledge of the programs that
drive the harness: CFS, the Weavers, the console, and operations.

## Scope

In scope: the binary's commands, the session, the host protocol and its
events, who may connect, profiles, the caller's record, the worker, the
store, the schemas of records, the export, the audit, the console, and
diagnostics.

Out of scope: the loop ([26](26-agent-harness.md)), tools and the protocol
by which a host supplies them ([27](27-tool-providers.md#host-tools)), and
how a pattern asks for an agent's work
([Effects and agents](10-effects-and-agents.md#the-agent-harness)).

## Design

### Commands

- **RUN-1.** The binary has these commands:

  | Command | What it does |
  | --- | --- |
  | `cf-harness describe` | Prints the capability description (RUN-2) and starts nothing |
  | `cf-harness run` | Opens a session, runs one turn from its arguments, prints the result, and closes the session |
  | `cf-harness serve` | Serves the host protocol on a Unix socket or on standard input and output, and optionally the worker (RUN-12) and the console (RUN-20) |
  | `cf-harness export` | Writes a session's records as files (RUN-16) |
  | `cf-harness audit` | Checks an export against the audit's clauses (RUN-17) |
  | `cf-harness auth`, `config`, `models`, `whoami` | Read and change the harness's home (RUN-19) |

  `run` is a client of the same code `serve` runs. No command starts a
  session by another path.
- **RUN-2.** The capability description lists, by name, the features of the
  host protocol, the loop's tools, the built-in providers, the gateway
  adapters, the enforcement modes, and the schemas of records with their
  revisions (AH-CAP-1, AH-CAP-2). A client decides what it may use from
  those names. No version number is compared
  ([D22](README.md#decisions)).

### Sessions

- **RUN-3.** Every unit of work is a _session_: a profile, a snapshot, a
  handle table, and turns. Its turns are serial, and a turn started while
  another runs is refused (AH-INT-2). One turn is one run
  (AGENT-7). A batch run is a session of one turn. A job is a session
  that goes on after the connection that opened it has closed.
- **RUN-4.** Sessions, turns, requests, and events have identifiers that do
  not change (AH-INT-1). Opening a session may carry an idempotency key,
  and a second opening with the same key returns the first session and
  starts nothing.
- **RUN-5.** A session is restored only under the authority it was opened
  with. The workspace, the mounts, the policy, the model, the credential's
  owner, and each provider's entry are checked against the snapshot, and a
  difference refuses the restore (AH-INT-4, AH-ART-4).

### The host protocol

- **RUN-6.** A message is one JSON object: a request with an identifier, a
  method, and parameters; a response with the request's identifier and a
  result or an error with a class; or an event. On a Unix socket and on
  standard input and output there is one message per line. A page speaks
  the same messages over a WebSocket. A reader skips a field it does not
  know, and a method it does not know is refused with the class
  `unsupported`.
- **RUN-7.** The methods:

  | Method | What it does |
  | --- | --- |
  | `describe` | Returns the capability description |
  | `session.open` | Opens a session from a profile's name or a profile, an optional idempotency key, and the caller's record |
  | `session.get`, `session.list` | Return a session's state, or the sessions the connection may see |
  | `session.close` | Ends a session. Its records stay |
  | `turn.start` | Starts a turn from prompt parts with their roles and evidence |
  | `turn.message` | Adds a message to a running turn, which the model receives with its next request |
  | `turn.cancel` | Cancels a turn (AGENT-18) |
  | `events.read` | Returns a session's events from a position |
  | `events.follow` | Sends a session's events from a position as they are recorded, until stopped |
  | `export` | Writes a session's records to a directory the connection may write |

- **RUN-8.** Every event of a session has a position, and positions rise by
  one. An event is durable before it is sent. A client that reconnects
  follows from the position after the last it holds and misses nothing
  (AH-INT-3). The parts of a model's response in progress are the one
  exception: they are sent to the clients that follow at that moment, are
  not stored, and are replaced by the event that holds the whole message
  (AGENT-25).
- **RUN-9.** The kinds of event are: a session opened and closed; a turn
  started, completed, failed, and canceled; a change of status, including
  `awaiting` with what is awaited; a model request started, a part of a
  response, and a complete message; a tool call started, its progress, and
  its outcome; a child started and completed; a decision of the gate or of
  the check of a label; and usage. One set serves `run`, a job, and a
  page.
- **RUN-10.** An event shows a host what the model was shown, and never the
  raw record of a tool's output. A client that follows may state a ceiling
  of its own, and an event whose label is above it is sent with its content
  withheld. Raw records are reached by `export` alone.
- **RUN-11.** Opening a session may carry a _caller's record_: one JSON
  object of at most 16 KiB that the harness stores with the snapshot and
  never reads. A caller puts its own identifiers there. The snapshot's
  fields that the harness does read, among them the credential's owner and
  the prompt parts' roles and evidence, are fields of the protocol and not
  of the caller's record.

### Who may connect

- **RUN-12.** `serve` on a Unix socket creates the socket readable and
  writable by its owner alone, and requires on every connection a secret it
  wrote to a file beside the socket with the same mode. On standard input
  and output the client is the process that started the harness. The
  console's WebSocket is served on a loopback address and requires the
  same secret. A connection sees the sessions it opened and those opened
  with a key it presents.

### Profiles

- **RUN-13.** A _profile_ is data: the model and gateway entry; the limits;
  the ceiling and the enforcement mode; the providers, each with its entry,
  its trust kind, and the tools allowed; the loop tools offered; the child
  profiles a run may start; the mounts and the network posture; and what a
  run owes. `serve` reads named profiles from a file, and a connection that
  the configuration allows may send a profile with `session.open`.
- **RUN-14.** A profile is checked against its schema, every provider it
  requires is opened and asked for its health, and every tool it allows is
  matched to a descriptor, before the session is accepted (AH-INV-4,
  TOOL-10). A profile that fails is refused with a class and the field at
  fault.

### The worker

A pattern asks for an agent's work by a request to the harness's sink
([EFFECT-48](10-effects-and-agents.md#the-agent-harness)).

- **RUN-15.** With `serve --requests ADDRESS`, the harness follows the view
  that lists requests
  ([READ-14](19-interface-and-reads.md)). For each request it may take, it
  claims the request by a verb, opens a session whose idempotency key is
  the request's key, renews the claim while the session runs, and writes
  the result by a verb (TOOL-14). A request delivered twice opens one
  session. The claim, the lease, and the result are rows of a pattern, and
  the harness holds no queue of its own.

### Records

- **RUN-16.** The store is one SQLite file under the work root, written by
  one process, which holds a lock on it. It holds sessions, turns, the
  event log (AGENT-45), and handle tables. Large outputs and attachments
  are files beside it (AGENT-48).
- **RUN-17.** Every record and every message of the host protocol and of
  the host tools protocol is a type of the records crate. A JSON Schema is
  generated from each type and committed, and a test fails when a
  generated schema differs from the committed one. A program in another
  language generates its readers and writers from the committed schemas.
  Each record names its schema and the schema's revision.
- **RUN-18.** `export` writes one directory for a session, and a
  subdirectory for each child: the snapshot, the events in order, the
  transcript read from them, the decisions of the gate, the handle table,
  the usage, the terminal report, and the files of outputs. A file appears
  under its final name only when it is complete (AH-ART-2), and nothing is
  written outside the directory (AH-ART-3). The export holds everything
  AH-ART-1 and AH-CFC-16 list.
- **RUN-19.** The audit reads an export and nothing else. It checks the
  clauses the audit of today's harness checks, AUD-1 to AUD-25, and a
  clause for each requirement of module 26 that an export can show. It
  links no crate of the harness other than the records crate.
- **RUN-20.** A closed session's records are removed after the age the
  configuration states, with their files, and are exported first where the
  configuration says so. Removing one is an event of the store.

### The harness's home and its keys

- **RUN-21.** The harness's home holds its configuration, its model
  credentials in a file only its owner may read, and the skills it
  acquired. The agent's key, the delegations, the deployment's identifier,
  and the target are given by the settings
  [the launch path](../../plans/compiled-row-runtime/launch-path.md#the-agent-harness)
  names, with the same names. A credential is written under a lock and
  never appears in a record.

### The console

- **RUN-22.** The console is a set of static files the binary serves with
  `serve --console`. Its pages are a client of the host protocol and reach
  nothing of the harness by another path: no file of the store, no record
  on disk, no module of the harness.

### Diagnostics

- **RUN-23.** A failure names the boundary that failed: the gateway, the
  configuration, the sandbox, a mediator, a tool, a child, the store, or
  the host (AH-DIAG-1). `run` exits with 0 for completed, 1 for failed, 2
  for arguments it could not use, and 3 for canceled, and prints a failure
  as one JSON object on standard error.
- **RUN-24.** A session that runs with reduced assurance says so in its
  snapshot and in its terminal report: a mode weaker than enforcing, a
  provider that is unvouched, a sandbox with general network access
  (AH-DIAG-2).

## Failure modes this design rules out

| Failure | Prevented by | Found by | Evidence |
| --- | --- | --- | --- |
| Six programs start a run by six paths, three of them inside the harness's process | RUN-1, RUN-6 | T-RUN-1 | G-061 |
| A batch run, a chat session, and a job each have their own states, stores, and events | RUN-3, RUN-9, RUN-16 | T-RUN-1, T-RUN-2 | G-063, G-067 |
| Another repository keeps hand copies of the protocol's constants and of the records' fields, and they drift | RUN-17 | T-RUN-8 | G-064 |
| A product's manifest is the only manifest type | RUN-11 | T-RUN-7 | G-007 |
| A client that reconnects has lost the events sent while it was away | RUN-8 | T-RUN-3 | G-064 |
| A job submitted twice runs twice | RUN-4, RUN-15 | T-RUN-4 | G-063 |
| A stored session is attached to another workspace or another credential by editing its metadata | RUN-5 | T-RUN-5 | G-064 |
| The console reads the harness's files and imports its modules, so neither can change without the other | RUN-22, RUN-10 | T-RUN-10 | G-062 |
| An operator's page shows content above what its viewer may see | RUN-10 | T-RUN-6 | G-093 |
| The audit can check only the implementation it shares source with | RUN-19 | T-RUN-9 | G-092 |
| Any local process can drive the harness | RUN-12 | T-RUN-11 | G-022 |
| A request from a pattern is run by a second queue the engine does not hold | RUN-15 | T-RUN-12 | G-044 |

## Tests

Each test runs through
[the conformance kit](29-harness-targets-and-conformance.md#the-conformance-kit).

- **T-RUN-1. One path.** The same profile and prompt, started by `run`,
  by `session.open` and `turn.start` on a socket, and by a request from a
  pattern, produce event logs that are equal apart from identifiers and
  times, and exports that are equal apart from the same.
- **T-RUN-2. Serial turns.** A second `turn.start` while a turn runs is
  refused with a class. A `turn.message` during a turn reaches the model
  with its next request and is an event.
- **T-RUN-3. Following.** A client follows a session, disconnects after an
  event at a position it records, and reconnects after 500 more events. It
  receives each of the 500 once, in order. The same holds after the harness
  restarts.
- **T-RUN-4. Idempotency.** Two `session.open` requests with one key
  return one session, and the scripted gateway receives the requests of one
  turn. The same holds when the second arrives after a restart.
- **T-RUN-5. Restore.** A stored session whose snapshot is edited to name
  another workspace, another credential's owner, or a wider mount is
  refused on restore, and no model request is sent.
- **T-RUN-6. A follower's ceiling.** A client that follows with a ceiling
  receives, for an event above it, the event's kind and position and
  nothing of its content, and the bytes it receives are the same in two
  worlds that differ only in that content.
- **T-RUN-7. The caller's record.** An object of the caller's is in the
  snapshot and the export, byte for byte. One over 16 KiB refuses the
  session. A field of it that has the name of a protocol field has no
  effect.
- **T-RUN-8. Schemas.** Every message the kit sent and received in a full
  run, and every file of an export, validates against the committed
  schemas. The generated schemas equal the committed ones.
- **T-RUN-9. The audit.** The audit passes on the export of each scenario
  of the kit, and reports the expected clause for each of a set of exports
  with one defect introduced.
- **T-RUN-10. The console.** The console's pages, loaded from the binary,
  show a session's events over the WebSocket. A search of the pages'
  source finds no import outside the pages' own directory and the generated
  types.
- **T-RUN-11. The socket.** A connection without the secret is refused. The
  socket and the secret's file are readable by their owner alone.
- **T-RUN-12. The worker.** A handler of a fixture pattern asks for a run.
  One harness claims it, a second harness started beside it does not, and
  the result is a row the pattern reads. With the first harness killed
  while it runs, the second takes the request after the lease ends, and the
  pattern holds one result.
- **T-RUN-13. Exit and failure.** `run` exits with the status of RUN-23 for
  each terminal state, and a failure at each boundary names that boundary
  and shows the model nothing of the operator's detail. A session in
  `observe`, one with an unvouched provider, and one with general network
  access each say so in the snapshot and in the terminal report.
- **T-RUN-14. A profile refused.** A profile with a field outside its
  schema, one that requires a provider that reports itself unreachable, and
  one that allows a tool no provider describes are each refused before the
  session exists, with a class and the field at fault, and no model request
  is sent.

## Interfaces to other modules

- **To [The agent harness](26-agent-harness.md).** The store and the
  session are what the loop runs in. One turn is one run.
- **To [Tool providers](27-tool-providers.md).** A profile's entry for a
  provider, and the types of the host tools protocol.
- **From [Effects and agents](10-effects-and-agents.md).** EFFECT-48 for a
  request from a pattern, and EFFECT-10 for the key a request delivered
  again reproduces.
- **From [Interface and reads](19-interface-and-reads.md) and
  [Store and commit](06-store-and-commit.md).** READ-14 for following the
  view of requests, and STORE-22 for a claim that one claimant wins.
- **To [Surfaces](24-surfaces.md).** CFS and the Weavers reach the harness
  through the host protocol and the committed schemas, and through nothing
  else.

## Open questions

- **A page's sign-in.** RUN-12 gives the console the socket's secret. A
  console that several people use needs each of them to be a principal, and
  a ceiling per person (RUN-10) needs to come from who they are.
- **The pattern that holds requests.** RUN-15 needs a pattern with a view
  of requests, a verb that claims, and a verb that records a result. Which
  pattern that is, and whether it ships with the engine, is for M9 to
  state.
- **One store for several harness processes.** RUN-16 gives one process
  the store. Two harnesses on one machine use two work roots. Whether they
  should share one is open.
- **Requests across spaces.** A person's requests in several spaces are
  listed through their home space
  ([XSPACE-9](12-across-spaces-and-servers.md)). Whether a worker follows
  one view there or one view in each space is open.
