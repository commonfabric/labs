# Harness runs and records

Module 28 of [the runtime](README.md). It specifies what
surrounds [the agent harness](26-agent-harness.md)'s loop: the commands of
its binary, sessions, the one protocol by which another program opens a
session and follows its work, profiles, the worker that serves requests
from patterns, and the records a run leaves. Review it with knowledge of
the programs that drive the harness: CFS, the Weavers, the console, and
operations.

A _caller_ is a program that drives the harness, as the agent harness
specifications use the word. Session, turn, run, and step have the senses
[module 26](26-agent-harness.md#sessions-turns-and-runs) gives them.

## Scope

In scope: the binary's commands, the session, the control protocol and its
events, who may connect, profiles, the caller's record, the worker, the
store, the schemas of records, the export, the audit, the console, and
diagnostics.

Out of scope: the loop ([26](26-agent-harness.md)), tools and the protocol
by which a program supplies them
([27](27-tool-providers.md#external-tools)), and how a pattern asks for an
agent's work
([Effects and agents](10-effects-and-agents.md#the-agent-harness)).

## Design

### Commands

- **RUN-1.** The binary has these commands:

  | Command | What it does |
  | --- | --- |
  | `cf-harness describe` | Prints the capability description (RUN-2) and sends no model request |
  | `cf-harness run` | Opens a session, runs one turn from its arguments, prints the result, and closes the session. With a session's identifier, it resumes that session's run or starts its next turn (RUN-25) |
  | `cf-harness serve` | Serves the control protocol on a Unix socket or on standard input and output, and optionally the worker (RUN-15) and the console (RUN-22) |
  | `cf-harness export` | Writes a session's records as files (RUN-18) |
  | `cf-harness audit` | Checks an export against the audit's clauses (RUN-19) |
  | `cf-harness auth`, `config`, `models`, `whoami` | Read and change the harness's home (RUN-21) |

  `run` is a client of the same code `serve` runs. No command starts a
  session by another path.
- **RUN-2.** The capability description lists, by name, the features of the
  control protocol, the loop's tools, the built-in providers, the gateway
  adapters, the enforcement modes, the fields of a profile that may
  repeat, and the schemas of records with their revisions (AH-CAP-1).
  Given a profile, `describe` also opens the profile's providers, and
  lists apart from each other the tools a session of that profile would be
  offered, the tools that do not run in the sandbox, the child profiles
  with what AH-DEL-2 names for each, and the model's native tools
  (AH-CAP-2). A caller decides what it may use from those names, and a
  method or a field the harness does not list is refused when used
  (AH-CAP-3). No version number is compared
  ([D22](README.md#decisions)).

### Sessions

- **RUN-3.** Every unit of work is a session, and a caller starts a turn in
  it. Its turns are serial, and a turn started while a run is in flight is
  refused (AH-INT-2). A batch run is a session of one turn. A job is a
  session that goes on after the connection that opened it has closed.
- **RUN-4.** Sessions, turns, runs, requests, and events have identifiers
  that do not change (AH-INT-1). Opening a session may carry an
  idempotency key. A second opening with the same key and prompt label
  returns the first session and starts nothing. Starting a turn may carry a
  key too. Both operations check the declaration before returning a stored
  result. An absent declaration differs from an empty one.
- **RUN-5.** A session is restored only under the authority it was opened
  with. The workspace, the mounts, the policy, the model, the credential's
  owner, the prompt declaration and each provider's entry are checked
  against the snapshot. A difference refuses the restore (AH-INT-4,
  AH-ART-4).
- **RUN-25.** When `serve` starts, and when `run` is given a session's
  identifier, each stored session concerned that has a run in flight is
  restored, and its run is resumed as AGENT-47 says or, where the configuration
  says a run is not to be resumed, fails with the class `interrupted`. A session
  whose log cannot be read is marked failed and is not resumed (AH-ART-5). A run
  in flight whose session is refused a restore (RUN-5) fails with the class
  `interrupted`, and the failure names what differs. A provider that cannot be
  reached is no difference: the run stays in flight, and the next request that
  names the session tries the restore again. A `run` given the session's
  identifier tries it too, in the process that serves the home where there is
  one, and where the run still cannot be resumed, the command is refused with
  the reason. A `run` that states no prompt reports the terminal state of the
  run that was in flight when the harness received the command's request, even
  where that run ends at once. With none in flight then, the command fails. A
  child's run is resumed by its parent alone, so a `run` given a child's
  identifier is refused.

### The control protocol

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
  | `connect` | Presents the secret of RUN-12 and the keys of the sessions the connection asks to see. On a socket it is the first request, and a connection whose first request is another is closed with no response |
  | `describe` | Returns the capability description |
  | `session.open` | Opens a session from a profile's name or a profile, an optional idempotency key, and the caller's record |
  | `session.get`, `session.list` | Return a session's state with its calls in flight, or the sessions the connection may see |
  | `session.close` | Ends a session. A run in flight is canceled first, as `turn.cancel` does, and the session closes after its terminal state is durable (AH-INT-5). Its records stay |
  | `turn.start` | Starts a turn from prompt parts |
  | `turn.message` | Adds prompt parts to a run in flight, which the model receives with its next request |
  | `turn.cancel` | Cancels the run in flight (AGENT-18) |
  | `events.read` | Returns a session's events from a position |
  | `events.follow` | Sends a session's events from a position as they are recorded, until stopped. Every event and notice sent for it names the request that started it |
  | `events.stop` | Ends the follow a request started. No event of that follow is sent after the response |
  | `export` | Writes a session's records to a directory the connection may write |

  A prompt part of `turn.start` and of `turn.message` is the part of
  AGENT-50: a role, bytes, a label, and evidence.

  A caller authorized to supply a profile may declare
  `prompt_confidentiality` on `session.open`. The declaration covers the
  entire prompt. It uses the kernel's confidentiality clauses. The wire
  reader also accepts `promptConfidentiality`. A caller that declares a
  label repeats it on every `turn.start` and `turn.message`. A named
  profile may instead supply a fixed label for the session. A conflicting
  declaration is refused. Resuming a run without adding prompt parts keeps
  its recorded label. A supplied run manifest must agree with that label.
- **RUN-8.** Every stored event of a session has a position, and positions
  rise by one. A stored event is durable before it is sent, so no caller
  holds a position the store does not. A caller that reconnects follows
  from the position after the last it holds and misses nothing
  (AH-INT-3). A _notice_ is sent to the callers that follow at that moment
  and is not stored and has no position: a part of a model's response in
  progress (AGENT-25), that a tool call started, and a tool's progress.
  Everything a notice said is in a stored event that follows it or in
  `session.get`.
- **RUN-9.** The kinds of stored event are: a session opened and closed; a
  turn started, with its prompt parts; prompt parts added to a run in
  flight; a run completed, failed, and
  canceled; a change of status, including `awaiting` with what is
  awaited; a model request's attempt; a complete message of a model; a
  tool call's outcome, with the record of AGENT-51; a tool described again
  (TOOL-18); a child started and
  completed; a decision of the gate or of the check of a label; a
  replacement of context; and usage. One set serves `run`, a job, and a
  page.
- **RUN-10.** An event shows a caller what the model was shown, and never the
  raw record of a tool's output, an address, or the handle table (AH-CFC-19). An
  event's _label_ is the label of the prompt part or of the model view it holds,
  and an event that holds neither has none of its own and is tested by the
  conversation's label. A caller that follows may state a ceiling of its own,
  and an event whose label is above it is sent with its content withheld. The
  outcome of a tool call is also withheld where the conversation's label is
  above the ceiling, because the event names the tool and the input that the
  model chose from the conversation. An
  event of a decision says what was decided and not what it was decided on
  (AGENT-34). A terminal report as a caller is sent it names each resource of
  TOOL-6 by its kind, how long it is kept, and how it is removed, and not how it
  is found. It does not say what the run read, and it holds a failure's class,
  boundary, and message and not the operator's detail (AGENT-14). A session's
  state as `session.get` returns it holds the session's ceiling, which the
  profile states, and no other label. Raw records are reached by `export`
  alone.
- **RUN-11.** Opening a session may carry a _caller's record_: one JSON
  object of at most 16 KiB that the harness stores with the snapshot and
  never reads. A caller puts its own identifiers there. The
  fields that the harness does read, among them the credential's owner in
  the snapshot and the prompt parts of a turn (AGENT-7), are fields of the
  protocol and not of the caller's record.

### Who may connect

- **RUN-12.** `serve` on a Unix socket creates the socket readable and writable
  by its owner alone, and requires on every connection a secret, presented by
  `connect` (RUN-7). The harness makes one secret for each connection entry of
  its configuration (RUN-26) and writes each to a file of its own beside the
  socket, with the same mode. On standard input and output the caller is the
  process that started the harness. The console's WebSocket is served on a
  loopback address and requires the secret of an entry, presented the same way.
  A connection sees the sessions it opened those opened with a key it presents,
  and the children of both.
- **RUN-26.** The process that starts the harness captures typed commands
  on standard input and output or through `cf-harness run`. The subject is
  the issuer of the session's delegation. An operator running without a
  delegation speaks for themselves. A request from a pattern carries the
  evidence of the press that started the run (RUN-15).
  A socket entry supplies context even when the caller attaches evidence.
  The entry lists the owners whose stored model credentials its sessions may
  use, none where it states none, and a session that names another owner is
  refused when it is opened. A label
  a caller states for a prompt part is joined with the default label the
  configuration gives the connection, so a caller can raise a part's label and
  cannot lower it.

### Profiles

- **RUN-13.** A _profile_ is data: the model and gateway entry; the limits; the
  ceiling and the enforcement mode; the providers, each with its entry, its
  trust kind, whether the session requires it, and the tools allowed; the loop
  tools offered; the child profiles a run may start; the mounts, the working
  directory, and the network posture; the skills; and what a run owes. `serve`
  reads named profiles from a file, and a connection that the configuration
  allows may send a profile with `session.open`, together with every child
  profile it names that the file does not hold. The snapshot holds those child
  profiles, so a child started after a resume uses the profile the session was
  opened with.
- **RUN-14.** A profile is checked against its schema, every provider it names
  is opened and asked for its health, and every tool it allows is matched to a
  descriptor, before the session is accepted (AH-INV-4, TOOL-10). A profile that
  fails its schema, a working directory outside the mounts, a required provider
  that does not open or is not healthy, and an allowed tool no provider
  describes each refuse the session with a class and the field at fault, which
  is a member of the failure. A mount or a working directory whose path holds a
  `..` component is outside every root. A provider the session does not require
  and that does not open is left out, with its tools, and the snapshot says so.
  A provider that fails after the session is accepted fails the run in flight
  (AGENT-14), and the next turn opens it again.

### The worker

A pattern asks for an agent's work by a request to the harness's sink
([EFFECT-48](10-effects-and-agents.md#the-agent-harness)).
[Surfaces](24-surfaces.md#the-agent-harness) has a worker follow a view
that lists requests and claim one by a verb. What connects the sink to
that view is a row of
[What this asks of the engine](26-agent-harness.md#what-this-asks-of-the-engine),
and this section is built on its proposal.

- **RUN-15.** With `serve --requests`, the harness holds a chain of
  delegations for each person it serves, opens an engine session for each, and
  follows that person's `requests` with `all` and `includeRemoved` on the server
  ([EFFECT-85](10-effects-and-agents.md)). It reads the request from the
  space that the list names
  ([READ-14](19-interface-and-reads.md)). It takes no request of a person it
  holds no chain for. The configuration lists the profiles that a person's
  requests may name. A request gets the one that it names, or the first where it
  names none. Two harnesses that act for one person can list different profiles
  and do not know each other's. So a request that names a profile outside the
  list waits for a stated time, in which another harness can claim it. After
  that time the harness claims it and records a failure, and sends no model
  request. For each request it takes:

  1. It claims the request by a verb whose guard on the row's version
     admits one claimant ([STORE-22](06-store-and-commit.md)). The claim
     names the harness's own key, and the claim's event identifier is
     derived from the request's key and the harness's key, so two
     harnesses that act for one person send two events and one of them
     commits.
  2. It opens a session whose idempotency key is the request's key, and starts
     the turn the request holds. A request delivered twice opens one session.
     The snapshot keeps the request's count of rule firings (VIEW-70). Each
     Fabric session that the run, a resumed run or a child opens states that
     count. A snapshot without it has zero.
     A part with a caveat is quoted, including when the requester wrote it
     or a delegate wrote it for the requester. The worker presents no command
     evidence for that part. A part without a caveat is a direct command
     where its label holds the evidence of a press
     (LABEL-129) with the requester as its subject and the digest of this
     part's bytes. The worker then presents its own evidence with the part
     (AGENT-50): its own name as the kernel, the subject and the surface of
     the press, and as the capture a digest of its subject, surface and event.
     This request's session accepts evidence for these surfaces and for no
     others. Before the command the worker puts a part of its own with the
     names of the control and its surface, quoted and cut to 80 characters
     each. It says that the requester did not give the texts without such a
     part before them, because the pattern that asks for the run can be another
     one than the pattern with the control. The server leaves out the evidence of a press that did
     not start this request (LABEL-129). The capture authorizes one turn, so
     only one of two requests that the same press started holds a command. A
     harness knows only the captures in its own store, so where one press
     starts two requests, two harnesses that serve one person can each start a
     turn with it. The same holds for one request where a second harness claims
     it after the lease of the first one has ended: the turn of the second one
     holds the command too, and a part of its prompt says that an earlier run
     may have acted. A part whose label names another person or an outside
     source, or holds another person's evidence, is quoted material, and every
     other part is context. The labels that a request states for its parts count
     only on the space instance, where the engine stored them (EFFECT-85). In a queue of another pattern, every part of such a request,
     its schema and the names of its inputs are quoted material with the label
     that the engine gives the field, and none is a command. The schema of the
     result is the pattern's text. It is a part of the prompt with the request's
     response label, and none of its words are in a message with the
     instructions' authority (AGENT-15).
  3. It renews the claim's lease while the run is in flight. Each renewal
     is a verb whose guard admits only the claimant the row names. A
     harness whose renewal is refused, or whose renewal has not committed
     by the time its lease ends, cancels the run. The run fails with the
     class `superseded`, and the harness starts no call and sends no
     model request for it after that time. Where the row reads as
     canceled by its requester (EFFECT-55), the harness cancels the run
     as a request to cancel does ([AGENT-18](26-agent-harness.md)), and
     the run ends `cancelled`. It never claims a canceled request.
  4. It writes the result the run supplied with `submit_result` by a
     verb, whose event identifier is derived from the request's key, so a
     result is written once. The verb's guard admits only the claimant the
     row names, so a harness that has lost its claim cannot write a
     result, whether or not it has learned of the loss.

     For a failed or canceled run, the same verb records the class and
     caller's message (EFFECT-62). Both carry the conversation's limits.
     The operator's detail stays in the run log. A missing profile gives
     `configuration` even though no run started.

  The outbox in the space that asked holds the claim, lease and result.
- **RUN-27.** A harness that restarts resumes the run of a request it had
  claimed (RUN-25), after it has read that its claim still holds. Where the
  requester has canceled the request, the run and its children end `cancelled`
  and send no model request. The harness first restores the session and asks
  its providers about each call that was sent
  ([AGENT-18](26-agent-harness.md)). Where the session cannot be restored, or
  another claimant has held the request since, no provider is asked, and the
  record says that each such call was sent and that its effect is unknown. A
  harness learns this from the request's row while the row is within the view
  it follows. A harness that restarts also checks a canceled request on
  the server list if its own run is still in flight. Where another
  claimant holds the request, the run fails with the class `superseded` and
  makes no further call. A second harness that takes a request whose lease has
  ended starts a new run from the request's prompt: it does not hold the first
  one's log. The effects of the interrupted run stand, the request's row records
  each claimant, and the new run's first prompt says, as context, that an
  earlier run may have acted.
- **RUN-28.** Where a request asks for progress
  ([EFFECT-63](10-effects-and-agents.md)), the worker writes each message
  that the run reports with `report_progress` to the request's row, by a
  verb whose guard admits only the claimant the row names. It sends at
  most one such event in each interval its configuration states, always
  with the latest message, so a run that reports often writes few rows.
  A write of progress that is refused cancels nothing: the run goes on,
  and the next renewal decides whether the claim still holds.

### Records

- **RUN-16.** The store is one SQLite file under the work root
  (AGENT-52), written by one process, which holds a lock on it. It holds
  sessions, turns, the event log (AGENT-45), and handle tables. Large
  outputs and attachments are files beside it (AGENT-48).
- **RUN-17.** Every record and every message of the control protocol and of
  the external tools protocol is a type of the records crate. A JSON
  Schema is generated from each type and committed, and a test fails when
  a generated schema differs from the committed one. A program in another
  language generates its readers and writers from the committed schemas.
  Each record names its schema and the schema's revision.
- **RUN-18.** `export` writes one directory for a session, and a
  subdirectory for each child: the snapshot, the events in order, the
  transcript read from them, the decisions of the gate with the labels
  and evidence they were made on, the handle table, the usage, the
  terminal report, and the files of outputs. A file appears under its
  final name only when it is complete (AH-ART-2), and nothing is written
  outside the directory (AH-ART-3). The export holds everything AH-ART-1
  and AH-CFC-16 list. The last file written is the _seal_ of the root
  session: the signature of a key derived for that session over the
  session's identifier and a chain of the path and the SHA-256 digest of
  every other file, held as the JSON Web Signature
  [IDENT-1](22-identity-and-delegation.md) defines, with the signer's
  identifier beside it.
- **RUN-19.** The audit reads an export and nothing else. It checks the
  AUD clauses listed below, and requirements of modules 26 to 28 that an
  export can show, each under its own number. It verifies the seal against
  the files it read, and against the signer a caller names where one is
  named. A failure names the first clause that does not hold. The result
  counts the gaps that `observe` recorded (AGENT-33) in the session and its
  children, by check, by the kind of subject, and by tool where the subject
  is a call. The audit links no crate of the harness other than the records
  crate.

  - **AUD-1.** The snapshot, its profile and each terminal report state
    one model, one set of providers, one enforcement mode and one list of
    reduced assurances.
  - **AUD-2.** No decision is recorded under the disabled mode. Decisions
    carry neither a reason nor a warning. A refusal or gap names its class.
  - **AUD-3.** An outgoing call has one transfer decision, each gate has its
    call, and an outcome has the provider or the child it came from. The
    descriptor states the effect class. The class of `delegate` is no
    narrower than the widest of the child's provider tools. The audit uses
    the decision's own revision. It rechecks the recipient, labeled inputs,
    release and command evidence against the call. An input with no label
    leaves the transfer incomplete. Its record still covers every known
    input, including the prompt, conversation and applicable mounts.
    A file under `outputs/`
    that no event and no handle names is counted in the audit's result and
    is no failure, since a process can end between storing a file and
    recording its event.
  - **AUD-4.** A refused call or model request has no raw outcome and no
    attempt, and the model is shown the refusal's class.
  - **AUD-5.** Handles and their referents are unique. Each came from an
    outcome, a caller's request, or the `delegate` call that named it, and
    is used only after the outcome that returned it.
  - **AUD-6.** Model messages, calls, outcomes and the transcript pair one
    to one, in order.
  - **AUD-7.** A mode that does not enforce is disclosed as a reduced
    assurance.
  - **AUD-8.** The conversation's label never falls, and an assumed label
    stays marked.
  - **AUD-9.** The raw record behind each message, prompt part and outcome
    is present. A terminal report lists the resources and the sources of the
    run's outcomes, and no others.
  - **AUD-13.** An unvouched provider is disclosed and absent under
    `enforce-strict`. Under an enforcing mode, an unvouched provider and
    one labeled by origin each have a default label.
  - **AUD-14.** General network access is disclosed as a reduced
    assurance, and nothing else is disclosed as that. A decision compares
    the labels of its own check, each once, and one on a model request
    compares the conversation's label.
  - **AUD-15.** A child's enforcement mode is no weaker than its parent's.
  - **AUD-20.** A view the model was shown with no cut stated is the whole
    view the provider returned, and a stated cut agrees with that view in
    its text and sizes. A view ends with the loop's fixed note for each
    attachment left out. The comparison is not made where the view held an
    identifier the loop removed, or where the view was too large for its
    event, whose record then keeps the shown text in its place.
  - **AUD-21.** Each verdict follows from the labels it records, and the
    labels are those of the outcome. Under an enforcing mode, a tool that
    changes something ran under a mediator.
  - **AUD-22.** A direct command has its binding: kernel name, surface,
    subject, value digest and capture. A capture has one binding, in one
    turn, and a note of the loop carries no authority.
  - **AUD-23.** A child's ceiling is within that of a parent that
    enforces.
  - **AUD-24.** A handle's label has all the confidentiality its referent
    was returned with, and no integrity one of those labels lacks. A
    child's handle has at least the label the parent had returned for it
    when the child started.

  The audit does not check these numbers:

  - **AUD-10 to AUD-12.** These numbers name no clause.
  - **AUD-16.** That a set of runs holds at least one refusal by label is
    a property of the set. One session that needed no refusal is not at
    fault. The kit's scenarios show the refusals.
  - **AUD-17.** The posture a deployment publishes is read from the
    deployment, which an export does not hold.
  - **AUD-18.** That separate sessions ran under one posture is a property
    of the set. Within an export, AUD-15 and AUD-23 relate a child's
    posture to its parent's.
  - **AUD-19.** Which ceiling a shell renders under is decided outside the
    harness, and no record of a session states it.
  - **AUD-25.** A label that appears across a followed link shows only in
    the cells. An export holds the labels the server returned, and neither
    the cells nor their links.

  An export also cannot show the comparison that allowed a model request:
  the request's decision is recorded only where the request was refused or
  is a gap, and the snapshot lists native tools without their recipients.

  _Open question._ The audit checks the transfer at the harness boundary.
  Whether the record should also state the labels a mediator compared
  when applying a change inside the fabric needs a ruling.
- **RUN-20.** A closed session's records are removed after the age the
  configuration states, with their files, and are exported first where the
  configuration says so. Removing one is an event of the store. The skills
  the session acquired go with it, except content that another session also
  acquired.

### The harness's home and its keys

- **RUN-21.** The harness's home holds its configuration, its model credentials
  in a file only its owner may read, and the skills it acquired. The agent's
  key, the delegations, the deployment's identifier, and the target are given by
  the settings [the launch
  path](../../history/plans/compiled-row-runtime/launch-path.md#the-agent-harness)
  names, with the same names. A gateway's entry may instead name an environment
  variable that holds an API key. A credential is written under a lock and never
  appears in a record. A model service's response that repeats the credential it
  was sent fails its attempt, is not sent again, and is neither stored nor
  shown. A credential shorter than 16 bytes is a placeholder and is not looked
  for in a response. `config init` writes the first configuration and the first
  profile of a home that has neither. The gateway's address and the model's name
  are its arguments (AGENT-6). The profile's ceiling and the gateway's
  label name the person of the Fabric entry, or are public without one. The
  profile's limits are
  stated, and it has no mount, no network and no provider other than a Fabric
  entry the caller names. The command writes no secret, changes no file that
  exists, and prints the commands that lead to a first run. `config person`
  names that person in both labels of files that exist.

### The console

- **RUN-22.** The console is a set of static files the binary serves with
  `serve --console`. Its pages are a caller of the control protocol and
  reach nothing of the harness by another path: no file of the store, no
  record on disk, no module of the harness.

### Diagnostics

- **RUN-23.** A failure names the boundary that failed: the gateway, the
  configuration, the sandbox, a mediator, a tool, a child, the store, or
  the caller (AH-DIAG-1). `run` exits with 0 for `completed`, 1 for
  `failed`, 2 for arguments it could not use or a session or turn the harness
  refused, and 3 for `cancelled`, and prints a failure as one JSON object on
  standard error.
- **RUN-24.** A session that runs with reduced assurance says so in its
  snapshot and in its terminal report: a mode weaker than enforcing, a
  provider that is unvouched, a sandbox with general network access
  (AH-DIAG-2).

## Failure modes this design rules out

| Failure | Prevented by | Found by | Evidence |
| --- | --- | --- | --- |
| Six programs start a run by six paths, three of them inside the harness's process | RUN-1, RUN-6 | T-RUN-1 | G-061 |
| A batch run, a chat session, and a job each have their own states, stores, and events | RUN-3, RUN-9, RUN-16 | T-RUN-1, T-RUN-2 | G-063, G-067 |
| Another repository keeps hand copies of the protocol's constants and of the records' fields, and the copies come to differ | RUN-17 | T-RUN-8 | G-064 |
| A product's manifest is the only manifest type | RUN-11 | T-RUN-7 | G-007 |
| A caller that reconnects has lost the events sent while it was away | RUN-8 | T-RUN-3 | G-063 |
| A job has its own idempotency rule, and a chat session has none | RUN-4 | T-RUN-4 | G-063 |
| A stored session is attached to another workspace or another credential by editing its metadata | RUN-5 | T-RUN-5 | G-064 |
| The console reads the harness's files and imports its modules, so neither can change without the other | RUN-22, RUN-10 | T-RUN-10 | G-062 |
| A page for operators receives raw records because it shares the harness's process | RUN-10 | T-RUN-6 | G-062 |
| The audit can check only the implementation it shares source with | RUN-19 | T-RUN-9 | G-092 |
| A caller that can reach the harness can give its own text a command's authority | RUN-12, RUN-26 | T-RUN-11, T-AGENT-19 | AH-CFC-3 |
| A request from a pattern is run by a program that embeds a second runtime to write the result | RUN-15 | T-RUN-12 | G-044 |

## Tests

Each test runs through
[the conformance kit](29-harness-targets-and-conformance.md#the-conformance-kit).

- **T-RUN-1. One path.** Compare a command of `run` and a request from a
  pattern each with the same profile, prompt and role given by `session.open`
  and `turn.start` on standard input. The logs and exports agree apart from
  identifiers, times and the source of the capture.
- **T-RUN-2. Serial turns.** A second `turn.start` while a run is in flight
  is refused with a class. A `turn.message` during a run reaches the model
  with its next request, as context where it carries no evidence, and is
  an event. A `session.close` during a run cancels the run, leaves no
  process, and the last event is the session's closing.
- **T-RUN-3. Following.** A caller follows a session, disconnects after an
  event at a position it records, and reconnects after 500 more events. It
  receives each of the 500 once, in order. The same holds after the harness
  restarts, and no position the caller held before the restart names
  another event after it. Two follows on one connection each receive their
  session's events under their own request's identifier, and after
  `events.stop` for one, only the other's arrive.
- **T-RUN-4. Idempotency.** Two `session.open` requests with one key
  return one session, and the scripted gateway receives the requests of one
  turn. The same holds when the second arrives after a restart. Changing
  the declaration on a retry or a follow-up fails before a model request.
- **T-RUN-5. Restore.** A stored session whose snapshot is edited to name
  another workspace, another credential's owner, or a wider mount is
  refused on restore, and no model request is sent. A store with one event
  removed from the middle of a log marks that session failed and resumes
  nothing.
- **T-RUN-6. What a caller is sent.** A caller that follows with a ceiling
  receives, for an event above it, the event's kind and position and
  nothing of its content, and the bytes it receives are the same in two
  worlds that differ only in that content. No message of the control
  protocol other than the response to `export` holds an address, how a
  resource is found, what a run read, the operator's detail of a failure, a
  label a decision compared other than the session's ceiling, or an entry of the
  handle table.
- **T-RUN-7. The caller's record.** An object of the caller's is in the
  snapshot and the export, byte for byte. One over 16 KiB refuses the
  session. A field of it that has the name of a protocol field has no
  effect.
- **T-RUN-8. Schemas.** Every message the kit sent and received in a full
  run, and every file of an export, validates against the committed
  schemas. The generated schemas equal the committed ones.
- **T-RUN-9. The audit.** The audit passes on the export of each scenario
  of the kit, and reports the expected clause for each of a set of exports
  with one defect introduced. For a prompt from a caller and for a request
  of a pattern, the gaps it counts in a run under `observe` are the calls
  that the same run is refused under `enforce-explicit`. An export holds
  everything AH-ART-1 and AH-CFC-16 list, and writing one creates no file
  outside its directory. With `export` killed partway, no file under a
  final name is incomplete.
  A closed session older than the configured age is removed with its
  files, after an export where the configuration asks for one (RUN-20).
- **T-RUN-10. The console.** The console's pages, loaded from the binary,
  show a session's events over the WebSocket. A search of the pages'
  source finds no import outside the pages' own directory and the generated
  types.
- **T-RUN-11. The socket.** A connection without the secret is refused,
  and so is one whose first request is not `connect`. The
  socket and the secret's file are readable by their owner alone.
- **T-RUN-12. The worker.** A handler of a fixture pattern asks for a run.
  Two harnesses that hold the same person's chain both try to claim it,
  one claim commits, and the result is one row the pattern reads. A
  request of a person neither harness holds a chain for is not claimed.
  A request runs with no authority to change anything, whether its
  prompt names no author, the requester or another person. The last is
  quoted material and the others are context. With the claiming harness
  killed during its run and restarted, the run resumes and one result is
  written. Restarted after the second harness has taken the request, it makes no
  further call. With the first harness left running and its renewals
  held back until its lease ends, it cancels its run as `superseded`, the
  kit's tool counts no call from it after that time, the second harness
  claims the request, a result the first one then sends is refused, and
  the row holds the second one's result. With it killed and not restarted, the
  second harness takes the request after the lease ends, its first prompt
  says an earlier run may have acted, and the pattern holds one result and
  both claimants. One harness that lists two profiles serves a request that
  names none with the first and a request that names the second with the second.
  A request that names a third is left to a harness that claims it in the stated
  time. If none does, the pattern reads an error and the gateway receives
  nothing for it.
- **T-RUN-13. Exit and failure.** `run` exits with the status of RUN-23 for
  each terminal state, and a failure at each boundary names that boundary
  and shows the model nothing of the operator's detail. A session in
  `observe`, one with an unvouched provider, and one with general network
  access each say so in the snapshot and in the terminal report, and the
  mode is in both.
- **T-RUN-14. A profile refused.** A profile with a field outside its schema,
  one that requires a provider that reports itself unreachable, and one whose
  working directory is outside its mounts, and one that allows a tool no
  provider describes are each refused before the session exists, with a class
  and the field at fault, and no model request is sent. A profile whose provider
  is not required and does not open gives a session without that provider's
  tools, and the snapshot says so.
- **T-RUN-15. Capabilities.** `describe` returns the lists of RUN-2 and the
  scripted gateway receives nothing. With a profile, it lists the session's
  tools, the tools that do not run in the sandbox, the child profiles with the
  tools, the powers outside the sandbox, the network posture, the skills, the
  limits, and the return schema of each, and the model's native tools, each
  apart from the others. A method the description does not list is refused with
  the class `unsupported`.
- **T-RUN-16. A first run.** For each gateway adapter, an empty home, `config
  init`, a stored credential and `run` complete a turn at the scripted gateway,
  and `config check` accepts the files. With either file present, `config init`
  writes nothing and the file is unchanged.
- **T-RUN-17. A canceled request.** The requester cancels a request while its
  model request is open. The gateway sees the connection close, the run ends
  `cancelled`, no tool call is sent and no result is recorded. A request
  canceled before its claim commits starts no run. A result that reaches the
  row after the cancellation is refused. With the harness killed during a run
  that has a child and restarted after the cancellation, both end `cancelled`
  with no further model request. With a tool call sent before the kill, the
  provider is asked to cancel it, and an outcome it holds is recorded. Where the
  provider holds none, the record says that the effect is unknown, and so it
  does, without asking, where another worker has claimed the request since.
- **T-RUN-18. A press gives a command.** A control with fixed words, one that
  discloses a text, one that shows a disclosed value among its words and one
  with a text field each start a run. The run makes a
  changing call, also where the text goes through a list and a condition or
  where the handler of a rule copies it. A second press of the same control
  starts a second such run. The same pattern with an edited text, with a
  part of what the control shows, with a field that does not declare a command,
  with a request that a later event or the answer of the first run starts, with
  a second request that the same press starts, and with a run for another person
  cannot change anything outside the fabric. It can still change a row
  that the server permits it to write. A command that one instance stores
  and that a rule of another instance reads after a later event, in the same
  space and in another space, is background for its run. The evidence arrives
  unchanged at another server that reads the text.

## Interfaces to other modules

- **To [The agent harness](26-agent-harness.md).** The store and the
  session are what the loop runs in.
- **To [Tool providers](27-tool-providers.md).** A profile's entry for a
  provider, and the types of the external tools protocol.
- **From [Effects and agents](10-effects-and-agents.md).** EFFECT-48 for a
  request from a pattern, and EFFECT-10 for the key a request delivered
  again reproduces.
- **From [Interface and reads](19-interface-and-reads.md),
  [Store and commit](06-store-and-commit.md), and
  [Invocation and outcomes](20-invocation-and-outcomes.md).** READ-14 for
  following the view of requests, STORE-22 for a claim that one claimant
  wins, and CALL-20 for why a claim's identifier names the claimant.
- **To [Surfaces](24-surfaces.md).** CFS and the Weavers reach the harness
  through the control protocol and the committed schemas, and through
  nothing else.

## Open questions

- **A page's sign-in.** RUN-12 gives the console the socket's secret. A
  console that several people use needs each of them to be a principal, and
  a ceiling per person (RUN-10) needs to come from who they are.
- **One store for several harness processes.** RUN-16 gives one process
  the store. Two harnesses on one machine use two work roots. Whether they
  should share one is open, and RUN-27 would change with it.
