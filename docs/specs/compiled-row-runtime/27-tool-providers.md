# Tool providers

Module 27 of [the runtime](README.md). It specifies how
[the agent harness](26-agent-harness.md) is supplied with tools: the
interface every tool is behind, who vouches for the label of a result, the
tool providers built into the binary, and the protocol by which a program
outside the harness supplies tools. Review it with knowledge of the
harness's tools, the sandbox, and the products that add tools of their own.

_Provider_ in this module always means a tool provider. The service that
runs a model is a model service
([26](26-agent-harness.md#the-model-gateway)).

## Scope

In scope: the provider interface, the descriptor of a tool, the context of a
call, the outcome, trust kinds, the seven built-in providers, and the
external tools protocol.

Out of scope: the loop that calls a provider and mediates its outcomes
([26](26-agent-harness.md)), how a profile selects providers
([28](28-harness-runs-and-records.md#profiles)), and what an instance
exports and how it is described
([19](19-interface-and-reads.md)).

## Design

### What a provider is

A _provider_ supplies a set of tools to a session and returns, with each
result, everything the loop needs in order to show it to a model and to
record it. Today that knowledge is in the loop, by tool name (G-002,
G-004).

```rust
// A sketch of shape, not a final signature.
trait Provider {
    /// Called once when a session is accepted. Returns the tools it is offered.
    async fn open(&mut self, session: &Snapshot) -> Result<Vec<Descriptor>, Fault>;

    /// Whether what the provider depends on is reachable.
    async fn health(&self) -> Health;

    /// The effect class of one call, for a tool whose class depends on its input.
    fn effect_of(&self, tool: &str, input: &Value) -> Effect;

    async fn invoke(&self, call: &CallContext, tool: &str, input: &Value) -> Outcome;

    /// The outcome of a call made earlier, by its identifier. The loop passes
    /// the call again as it was recorded, so a provider needs no memory of it.
    async fn outcome(&self, call: &CallContext, tool: &str, input: &Value) -> Option<Outcome>;

    async fn cancel(&self, call: CallId);
    async fn close(&mut self);
}
```

- **TOOL-1.** A provider is opened for a session, with its entry of the
  session's configuration, and is closed when the session closes. A session with
  no run in flight for the profile's idle time has its providers closed, and
  they are opened again for its next turn from the same snapshot. A provider
  that then describes other tools than the snapshot holds refuses the turn. A
  provider holds its own state. It reads no other provider's state, no
  transcript, and nothing of the store, and it calls no other provider.
- **TOOL-2.** A tool's _descriptor_ holds: a name; a title; a description
  for the model; a schema of the input; the _effect class_, one of `read`,
  `change`, and `external`; the positions of the input that are references;
  whether a call may run beside other reads; whether a call is
  _repeatable_, which means that sending it again with the same identifier
  causes its effect once, and for how long that holds; where the tool runs
  (TOOL-11); and what a run that uses the tool comes to owe (AGENT-15).
  Who bounds what a tool changes, and where its input goes, are in the
  provider's entry of the profile and never in what the provider returns
  (AGENT-29, AGENT-56).
- **TOOL-3.** A tool's name matches `[A-Za-z][A-Za-z0-9_]*` and is unique in
  a session. Two providers that describe one name, or a provider that
  describes a name of the loop's own tools, refuse the session before a
  model request is sent.
- **TOOL-4.** The tools of a session are those its profile allows among
  those its providers describe (AH-TOOL-1), and the list is fixed when the
  session is accepted. Nothing a model, a skill, a document, or a child
  returns adds to it (AH-TOOL-2). A tool whose effect depends on its input
  states the class for each call, before the gate.
- **TOOL-5.** A call's _context_ holds: the call's identifier (AGENT-12);
  the session's and the run's identifiers; the session's ceiling; the
  conversation's label and the evidence of the turn's direct commands
  (AGENT-29); in a child, the identifier of the `delegate` call that
  started it (AGENT-55); a deadline; and a signal that the call is
  canceled. Nothing else of the session is given to a provider.
- **TOOL-6.** A _tool outcome_ holds:

  | Field | What it is |
  | --- | --- |
  | Disposition | `ok`; `failed`, with a class and whether the model can correct it; `refused`, with a class; `withheld`, with a class; or `pending`, on a person or on the provider |
  | Model view | What the model may be shown: text, typed fields, and attachments, within the tool's bound on size |
  | Raw output | The whole output, for the run's records and not for the model |
  | Label | The outer label covers membership, order, count and every part without a label of its own |
  | Parts | An optional list. Each part names a text span by index or a field by JSON Pointer, indexes the outcome's label table and may state its own origin. TOOL-8 applies to each part. A part inherits the confidentiality of its enclosing parts and keeps its own evidence |
  | Referents | The things the view names: an identity, a kind, a label, and a summary of shape for each |
  | Usage | What a model call inside the provider consumed, if there was one |
  | Resources | Anything durable the call created outside the session, with how it is found, how long it is kept, and how it is removed (AH-TOOL-9) |
  | Sources | What the model view shows: rows of a query, a page of the web, or a file, with its revision or digest, and whether the view shows all of it |

  The terminal report lists every resource a run's outcomes named. It also
  lists the sources that the run's model was shown, each once for a
  revision, with the label of the outcome and the calls that read it. A
  source is partial there unless one of the calls showed all of it, and a
  view that the loop cut shows a part. A failed outcome with a view, such
  as a page that answers with an error, names its source too. A withheld
  outcome adds none. A report lists at most 1,000 sources and counts the
  reads it left out. A child's sources are in the child's own report. A
  tool that cannot tell what it read, as a shell command cannot, names no
  source. So a list that lacks a source does not show that the run did not
  read it.
- **TOOL-7.** A model view names a referent by its position in the list of
  referents and holds no address and no identifier. The loop puts a handle
  at each position (AGENT-35). The raw output holds the addresses.
- **TOOL-8.** Each provider has a _trust kind_, set in the session's
  configuration and recorded in the snapshot:

  | Kind | What the loop does with an outcome's label |
  | --- | --- |
  | Mediator | Accepts it. An outcome with no label is withheld under an enforcing mode (AH-CFC-6) |
  | Labeled by origin | Ignores it and assigns the label the kernel gives an external ingest of the origin the provider states |
  | Unvouched | Joins it with the default label the configuration gives the provider, so a provider can raise its label and cannot lower it. An entry with no default label is refused when a session opens under an enforcing mode, and `enforce-strict` refuses every unvouched entry (AGENT-33) |

  Nothing a provider returns changes its kind (AH-CFC-2). The harness
  holds no rule of its own for what label a kind of content has.
- **TOOL-9.** A tool that reads and then changes something includes the
  labels of what it read in what it changes (AH-CFC-10).
- **TOOL-10.** A session whose profile requires a provider is accepted only
  if the provider reports that what it depends on is reachable
  (AH-CAP-4).
- **TOOL-11.** A tool's descriptor says where it runs: in the sandbox, in
  the harness's process on the machine outside the sandbox, or in a
  service. A tool that does not run in the sandbox is described apart from
  those that do, and the snapshot states the authority it uses
  (AH-TOOL-7, AH-CONT-3). A tool that starts a process outside the sandbox
  starts a separate process and runs nothing inside the harness's own
  (AGENT-5). The credentials a provider holds enter no model
  view and no sandbox.
- **TOOL-12.** A provider returns the outcome of a call by its identifier,
  or that it holds none, for every repeatable tool while the tool's stated
  time lasts, and for every call it returned `pending` for, until that
  call has another outcome. A `pending` call keeps its run `awaiting`. It
  ends with the outcome the provider returns later, with the run's
  cancellation, or at the deadline the profile gives it, when its outcome
  is `failed` with the class `timeout`.

### The Fabric provider

The Fabric provider is a client of the engine, on the Rust client library.
It is the provider that serves
[the agent harness's rows](24-surfaces.md#the-agent-harness) of the surfaces
matrix. The server is its mediator. An _engine session_ is a session of the
engine's protocol, and a _server outcome_ is the outcome of
[Invocation and outcomes](20-invocation-and-outcomes.md).

- **TOOL-13.** The provider opens an engine session with a key of its own
  and the chain of delegations from the person it acts for
  ([CONN-8](17-connection-and-compatibility.md#opening-a-session),
  [IDENT-13](22-identity-and-delegation.md)). It states the session's
  ceiling as the engine session's bound on reads (IDENT-17). It joins the
  label of what the space governs (READ-4) to everything it reads there:
  rows, descriptions, outcomes and the handles they mint. A call to an
  instance's verb goes on a second session with a public bound where
  everything the conversation holds is governed by that instance's space
  alone, so that the write needs no label there. A call that passes a row
  or an instance, a verb of the space itself, and every other write goes on
  the session bounded by the ceiling. With a
  public ceiling the provider does not open where not everyone may read the
  space, and says what the ceiling has to name. It refuses a
  server whose description names another deployment than the configuration
  does. Under an enforcing mode it requires, by name, the feature under
  which the server bounds what the session writes (AGENT-29), and it opens
  no engine session for a ceiling that states no bound. An engine session
  the server closes for want of authority fails the run in flight with the
  class `authority`. One that has expired with no run in flight is opened
  again for the next turn, and where it cannot be, the turn is refused
  with that class.
- **TOOL-14.** A session has a _target_: an instance its configuration
  names. The provider describes one tool for each query, and for each verb
  that the server's description of the target says the principal meets the
  requirements of or whose requirements are decided at commit
  ([READ-4 to READ-6, READ-9](19-interface-and-reads.md)). A verb whose
  requirements the principal does not meet gives no tool. The tool has the
  export's name as its name and its title. An export has another tool name
  where its own starts with `fabric_`, is the name of one of the loop's
  tools, is longer than 64 characters, or does not have the form TOOL-3
  states. That name is `fabric_x_`, the first 38 characters of the export's
  name with `_` in place of each one that is no ASCII letter or digit, `_`,
  and the first 16 hexadecimal digits of the SHA-256 of the export's name in
  UTF-8: the tool for `finish` is `fabric_x_finish_42af43e3616eba4a`. A
  verb's effect class comes from its declared effects. A result that a run
  owes to a pattern that asked for it is supplied with `submit_result` and
  written by the worker (RUN-15), and is no tool call of the model's.
- **TOOL-15.** Three more tools reach instances other than the target, by
  handle: one returns an instance's description, one reads a query or a
  row, and one calls a verb. The class of a call of the third is the
  verb's.
  A call with arguments that the provider or its client refuses, to any of
  the provider's tools, gives a failure that says what was wrong with them.
  It names no address and holds none of the values.
- **TOOL-16.** A description's text that a pattern's author wrote reaches a
  model as quoted material (AGENT-8). Types reach a model as structure
  ([READ-8](19-interface-and-reads.md)). A description's label is the
  label of its instance's existence, until the row of module 08 on who may
  read an instance's interface is ruled.
- **TOOL-17.** A read's outcome labels each returned row and each field separately,
  from the label identifiers the server sent with them
  ([READ-10](19-interface-and-reads.md),
  [CLIENT-20](09-client-and-rendering.md)). Each row or instance a result
  names is a referent. A result shows as many rows as fit the tool's bound on
  size, and at most 100. Where rows follow, it says so and names a referent
  that continues the read. The model repeats the call with the same arguments
  and that handle, and is shown the rows that the read has not shown yet, as
  the list is at that time. A row that is added, removed, or moved between
  two calls therefore causes no other row to be left out or to be shown
  twice. The handle continues no read with other arguments, and the outcome
  carries its label as well. A row larger than the bound begins a result,
  which shows the row's handle and the start of each of its long texts.
  A field that is unavailable is shown with its reason (VIEW-79), apart
  from the fields that are absent.
- **TOOL-18.** A call of a verb is one event whose client event identifier
  is the call's (AGENT-12, EFFECT-43). The tool is repeatable for the
  retry window the server stated when the engine session opened
  ([CALL-22](20-invocation-and-outcomes.md#finding-an-outcome-again)). The
  provider maps every response onto a tool outcome:

  | The server's response | Tool outcome |
  | --- | --- |
  | Committed, with a result | `ok`, with the result as the model view |
  | Committed, with the result `Withheld` (CALL-17) | `ok`, with a fixed view that says the action was taken and its result is not available |
  | `Undisclosed` (CALL-16) | `ok`, with a fixed view that says the action was received and nothing more |
  | Refused, with a class (CALL-14) | `refused`, with the server's class and the detail the server sent |
  | `fault` (CALL-8) | `failed`, with the class `fault`, which the model cannot correct |
  | `plan-changed` (CALL-8) | `failed`, with the class `plan-changed`. The provider describes the instance again before the next step. A tool whose verb is still exported keeps its name and takes the new plan's schema, which is an event. A tool whose verb is gone fails with this class for the rest of the session. No tool is added (TOOL-4) |
  | `rejected`, with a class (CALL-7) | `failed`, which the model can correct where the class is `invalid` or `not-found` |
  | `busy` (CALL-7) | The provider sends again when the response says, within the call's deadline |
  | No response | The provider sends `outcome` with the space, the target, and the identifier ([CALL-18](20-invocation-and-outcomes.md#finding-an-outcome-again)), and where the server holds no record it sends the event again |
  | Admitted, with no outcome yet (CALL-18) | The provider asks again until the call's deadline, and then returns `pending` on the provider |
  | No record, and the retry window has passed | `failed`, with the class `unknown-effect`, and the call is not sent again |

  The provider never sends an event again after a committed, an
  `Undisclosed`, or a refused outcome. The provider uses the label of the observation
  the server shows, including the disposition alone (CALL-28). If the server
  supplies none, the engine session's bound on reads covers what the server
  may have revealed (IDENT-17).
- **TOOL-19.** Where the description says a verb needs a person's
  confirmation
  ([EFFECT-45](10-effects-and-agents.md#tools)), the provider records the
  call as a proposal and returns `pending` on a person. It follows the
  proposal, and the call's outcome is what the person's event did, or
  `refused` with the class `declined`. A refusal with the class `evidence`
  for a verb not so described is `refused`. How a description says this,
  and where a proposal is kept, are not stated by the engine's modules.
  This provider is built on the proposal of
  [module 26](26-agent-harness.md#what-this-asks-of-the-engine): a row in
  the person's home space, which the delegation has to cover.
- **TOOL-20.** Tools that save a pattern's source, make an instance, name
  one, bind an input, list visible instances and remove one are offered when
  the engine session's scope holds the role each needs
  ([LIFE-54, LIFE-59, LIFE-68, LIFE-69](13-lifecycle-and-migration.md)).
  The server compiles the source, and its diagnostics are the outcome of a
  refused save. The provider compiles nothing (AGENT-4). The listing pages
  through what the person sees in the spaces of the delegation. For a
  delegation that covers every space, the provider uses the target, Home
  and the spaces and profiles Home lists (SPACE-24). Each row marks whether
  this agent made the instance, using the delegate the server reports.
  Naming, binding and removal use the instance handle's space. The server
  applies the delegation and the person's role there.

### The sandbox provider

The sandbox provider runs commands in a container and supplies the file
tools. It is a mediator for what a process in the container read.

- **TOOL-21.** The tools are `bash`, a shell command with an optional named
  _terminal_; `read_file`; `write_file`; `edit_file`, which replaces text in a
  file; and `view_image`, which attaches an image. Each resolves its paths
  against the session's table of mounts and refuses a path or a symbolic link
  that leaves it (AH-CONT-1). A mount is read-only or writable, and the
  difference is applied and is in the snapshot (AH-CONT-2). A session's working
  directory is inside its mounts (AH-CONT-6). A shell command with no terminal
  starts in the session's working directory every time, and a terminal keeps its
  own.
- **TOOL-22.** A command runs under `runsc` as the TypeScript harness runs it: one
  container for a call, or one attached container for a named terminal with
  one `exec` for each call. A session has at most eight terminals. The
  call's
  context is passed on file descriptor 3 and the result is read from file
  descriptor 4, opened by the provider itself, so the record of a call is
  bound to that call and to nothing a process wrote on its standard output
  (AH-CFC-2).
- **TOOL-23.** The call's context that the container receives holds the
  conversation's label and the evidence of the turn's direct commands
  (AGENT-29). The record of what the process read comes back on descriptor
  4, and a file the process wrote carries the labels of what the process
  had read (TOOL-9). A record that is absent or does not parse gives an
  outcome with no label, which TOOL-8 withholds.
- **TOOL-24.** A profile states its network posture: none, constrained to
  stated destinations, or general (AH-CONT-4). The names a container must
  not see are masked under every form of a name the file system would
  match.
- **TOOL-25.** Canceling a call ends every process of its container before
  the cancel returns (AH-LIFE-3). A named terminal lasts until its session
  closes or the profile's idle time passes. The provider's `close` leaves
  no container of the session.
- **TOOL-26.** The provider builds on Linux and on macOS. On macOS the
  commands go to the virtual machine that hosts `runsc`. The provider holds
  nothing about patterns: a preview of a pattern is not its concern.

### The web provider

- **TOOL-27.** The fetch tool, `web_fetch`, resolves a name, classifies every
  address it resolved to, refuses an address that is not on the open internet,
  and connects to an address it classified. A redirect is checked the same way.
  The response's type and size are bounded before any of it is shown (AH-OBS-2).
  The address a fetch names leaves the deployment for the open internet, so the
  call is under AGENT-56.
- **TOOL-28.** The provider is labeled by origin (TOOL-8).
- **TOOL-29.** A search that a model service runs itself is not a tool of
  this provider. It is a feature of the gateway adapter (AGENT-20), a
  profile turns it on, and its requests are under AGENT-56.

### The skills provider

- **TOOL-30.** The provider reads skills from the roots the configuration
  names. A skill's text is quoted material, and a skill adds no tool
  (AH-TOOL-2).
- **TOOL-31.** A skill's files are a read-only mount of the sandbox, and a
  model runs a skill's script with the sandbox provider's shell tool, with
  the interpreter the sandbox's file system holds. Running a script
  outside the sandbox, as a process the provider starts, is a separate
  tool of this provider that a profile has to allow by name
  (AH-CONT-3).
- **TOOL-32.** A skill acquired from a registry is fetched at a commit the
  provider pins, is identified by the digest of its content, and is kept in
  the harness's home. Acquiring one does not allow its scripts.
- **TOOL-47.** `search_skills` searches the registry the configuration names
  and returns metadata alone: a skill's identifier, name and source, and an
  install count whose name says that nobody verified it. A description that
  the registry sends is left out. Every string is bounded and loses its
  terminal sequences, control characters and hidden characters, and a result
  whose identifier has another form is counted and left out. A query can
  hold what the model read, so a search is under AGENT-56.
- **TOOL-48.** `acquire_skill` is a change, under AGENT-29 to AGENT-31 and
  AGENT-56. It resolves the default branch of the skill's repository to a
  commit once, and every later request names that commit. It checks each
  file against the content that the commit's tree names. It admits the
  regular files below the skill's directory, within bounds on their number,
  size, depth and names. A link, a submodule, a hidden file, a path that a
  file system could read as another, or a listing the host cut short refuses
  the whole skill, and the refusal names its reason. So does a file under
  `scripts/` that is not text. A package holds at most 256 files of at most
  256 KiB each and 16 MiB in total. Acquisition follows no redirect.
  Its outcome holds the skill's metadata and none of the skill's text.
  The acquisition records the limits of the registry and of the conversation
  that selected the skill.
- **TOOL-49.** The harness records the identifier, commit, source address
  and digests of an acquired skill for the person whose delegation the
  open providers authenticate. Sessions acting for that person with the
  same store can list and read it within their ceilings. A child without
  a delegation inherits this person in its snapshot, also on restore.
  This binding grants no authority to make commands. Without a single
  authenticated issuer, an untagged receipt belongs to its session and
  its direct children. A person-tagged receipt needs that person.
  A read compares the file with
  its digest and refuses content that changed. The text carries the label of
  an external ingest from its address (TOOL-8), whatever the label of the
  provider's entry asserts. A skill with `disable-model-invocation: true`
  stays out of the catalog. To use it, the person gives a direct command
  consisting of `/` followed by its name, including the owner and repository
  for an acquired skill. The skills provider matches that command in the
  current turn on each resource read and each approved local script call.
  Acquired scripts run only inside the sandbox. A missing skill gives
  `not-found`.
- **TOOL-50.** Searching and acquiring are a provider entry of their own,
  labeled by origin and with a destination, and reading is another. A
  session that may no longer send anything to the registry can still read
  what the person acquired. Each receipt carries its own limits. A private
  acquisition stays outside the public sandbox mount. Missing arguments
  return `invalid` and cancellation returns `interrupted`.

### The knowledge provider

- **TOOL-33.** The tools search the documentation corpus under the roots
  the configuration names, search the pattern index, read an indexed
  pattern's source, and record feedback on one. None of them runs a model.
- **TOOL-34.** A request to the pattern index is signed with the agent's
  key, in the ML-DSA context of the agent's identifier and with the public
  key ahead of the signature, which is the form the index verifies
  ([IDENT-1](22-identity-and-delegation.md#principals)). The provider
  compiles nothing and has no tool that publishes. A
  pattern is saved with the Fabric provider's tool (TOOL-20), where the
  server checks it, and how the index learns of a saved pattern is the
  index's concern.

### The browsing provider

- **TOOL-35.** The provider reaches a browser through one interface, the
  _browser host_: operations on a page that is bound to a site, each with a
  typed result. The address of a browser host is configuration. The
  harness relays no browser's stream through its own protocol.
- **TOOL-36.** A browsing task is a child profile that a parent starts with
  `delegate`, and the roles within it are child profiles of that one
  (AGENT-44). Each has the tools of its role and a ceiling, and returns a
  typed result. The provider supplies the browser's tools and starts no
  run.
- **TOOL-37.** The kernel checks what reaches a site as a send to everyone
  (AGENT-56). This includes a value passed by handle. The ceiling of the
  session bounds the page shown to the model.
- **TOOL-38.** A local passage selection has no site destination.
  The provider receives its own admitted views for that run, their source
  records, the run clock and the context's assumption mark. It returns only
  a reference to the model. The private outcome follows the
  [passage contract](../agent-browsing-sessions.md) for BD34 and BD35.

### External tools

A program outside the harness supplies tools through one protocol. CFS
supplies Loom's tools and the Weaver's actions this way, and the harness
holds no name of either.

- **TOOL-39.** A _tool endpoint_ is an entry of a profile: where to
  connect, a secret, a trust kind, the tools allowed from it, its recipient, and a `caller` object of the caller's
  own that is sent with every request and never read.
- **TOOL-40.** The protocol is HTTP with JSON bodies, over a Unix socket or
  a loopback address:

  | Request | Returns |
  | --- | --- |
  | `GET /tools` | The descriptors (TOOL-2) |
  | `GET /health` | Whether the endpoint can serve calls |
  | `POST /calls` with the call's context, a tool's name, and the input | A tool outcome (TOOL-6), which may be `pending` |
  | `GET /calls/{id}` | The outcome of a call, waiting while it is `pending` |
  | `DELETE /calls/{id}` | Cancels a call |

  Every body is a type of the records crate
  ([RUN-17](28-harness-runs-and-records.md#records)).
- **TOOL-41.** Every request carries the endpoint's secret in an
  `Authorization` header of the `Bearer` scheme, and an endpoint refuses a
  request without it. An endpoint that is not on a Unix socket or
  a loopback address is refused when the session is opened.
- **TOOL-42.** The endpoint's descriptors are read once, when the session
  is accepted (TOOL-4). A descriptor that does not match the schema of
  descriptors refuses the session.
- **TOOL-43.** A handle in a reference position denotes an address of
  the type the position declares. The loop checks its label together with
  the conversation for the endpoint's recipient (AGENT-56).
- **TOOL-44.** An endpoint whose kind is mediator returns a label with
  every outcome. The endpoint's kind is the configuration's, whatever the
  endpoint says of itself (TOOL-8).
- **TOOL-45.** An action that a person has to approve or perform on their
  own device is a tool of an endpoint whose outcome is `pending` on a
  person. The harness has no second channel for such actions.
- **TOOL-46.** Nothing in the protocol's messages is named for a product.
  A product's identifiers travel in `caller`.

## Failure modes this design rules out

| Failure | Prevented by | Found by | Evidence |
| --- | --- | --- | --- |
| Every tool receives every subsystem's state | TOOL-1, TOOL-5 | T-TOOL-1 | G-005 |
| A provider's JSON says its own result is trusted, and the harness accepts that | TOOL-8, TOOL-44 | T-TOOL-3 | G-022 |
| An endpoint that supplies labeled results is reached with no credential | TOOL-41 | T-TOOL-10 | G-022 |
| Four channels to programs outside the process, each with its own messages and its own copies in other repositories | TOOL-40, TOOL-45 | T-TOOL-9 | G-021, G-064 |
| A product's tools are compiled in beside a mechanism that could carry them | TOOL-39, TOOL-46 | T-AGENT-1 | G-023 |
| The harness compiles or renders a pattern to decide something the server decides again | TOOL-20, TOOL-34 | T-TOOL-6 | G-042, G-043, G-024 |
| The tools a session offers change in the middle of it | TOOL-4, TOOL-42 | T-TOOL-2 | G-003 |
| A tool call is sent twice to the server as two events | TOOL-18 | T-TOOL-5 | G-046 |
| A response of the server that the provider has no case for is shown to the model as a success | TOOL-18 | T-TOOL-16 | G-046 |
| A confidential result is reported as a failure and the model tries again | TOOL-18 | T-TOOL-5 | E-033 |
| A sandboxed process's output is shown with no record of what the process read | TOOL-23 | T-TOOL-7 | G-051 |
| The address a fetch checked is not the address it connected to | TOOL-27 | T-TOOL-8 | G-027 |
| A value behind a handle is typed into a site its label does not flow to | TOOL-37 | T-TOOL-11 | G-057 |
| A skill a model found adds a tool or runs outside the sandbox | TOOL-30 to TOOL-32 | T-TOOL-12 | G-024 |
| A search of a skill registry sends private text to it | TOOL-47, TOOL-50 | T-TOOL-12 | G-024 |
| A skill's files are not the ones that were acquired | TOOL-48, TOOL-49 | T-TOOL-12 | G-024 |

## Tests

Each test runs through
[the conformance kit](29-harness-targets-and-conformance.md#the-conformance-kit).
The kit supplies a row server with fixture patterns of a bakery: orders, a
price list only staff may read, and a verb that places an order. It also
supplies a tool endpoint, whose tools are called "the kit's tools".

- **T-TOOL-1. What a provider is given.** The kit's tool endpoint records
  every request it receives. Each call's context holds the fields of
  TOOL-5 and no other field, and no request holds anything of the
  transcript or of another provider's results.
- **T-TOOL-2. A fixed list.** The tools the model is offered are the same
  in every request of a session. An endpoint that returns a different list
  on a second request does not change them. Two providers that describe
  one name refuse the session.
- **T-TOOL-3. Trust kinds.** One endpoint returns the same outcome, with a
  public label on confidential content, under each kind. As a mediator its label
  is accepted. As unvouched its label is joined with the configured default, and
  its descriptions are joined with it too, so a session whose ceiling is below
  the default is not offered the tool, and content whose joined label is above
  the ceiling is withheld. A field of the outcome that claims a kind is ignored.
- **T-TOOL-4. The target's tools.** For a target that exports three verbs
  and one query, of which the principal meets the requirements of one verb,
  does not meet those of the second, and has the third decided at commit,
  the session is offered the first and third verbs and the query. A verb
  named `addOrder` is offered under that name, and a verb named `finish`
  under the name TOOL-14 makes from it. Each verb's class is the class of
  its declared effects. The author's description is in a part marked as
  quoted material. A read of the query gives an outcome with the labels of its
  rows and fields. The model names each visible row by a handle
  (TOOL-17). A list of 500 rows is read in pages. Between two pages the last
  row that was shown leaves the list, then the last row shown moves to its
  end, then a row is added and one that was not shown moves to the front.
  Every row is shown once, and only the last page names nothing that
  continues the read. A page carries the label of a row that an earlier page
  showed and that has since left the list.
- **T-TOOL-5. One event for one call.** A scripted response is delivered to
  the harness twice. The server holds one event for each tool call, counted
  by the orders placed. With the connection cut after the event is durable,
  the provider reads the outcome by identifier and places no second order.
  A verb that returns the staff price list to a session that may not read
  it gives an `ok` outcome that says the action was taken and shows no
  price, and one that branches on it gives an `ok` outcome that says only
  that the action was received. In neither case does the harness send the
  event again, and in two worlds that differ in the prices the model is
  shown the same bytes.
- **T-TOOL-6. Nothing compiled locally.** A run saves a pattern's source
  with an error in it. The diagnostics the model is shown are the
  server's. No crate of the harness depends on the engine's compiler or
  executor, checked by the dependency graph of the binary.
- **T-TOOL-7. What a process read.** A command reads a file whose mount
  carries a label above the session's ceiling. Its output is withheld. A
  command that copies that file to a writable mount gives the copy the
  same label, seen when a later command reads the copy. With the record on
  descriptor 4 removed by a fault the test injects, the output is withheld
  under an enforcing mode. A process that prints a well-formed record on
  its standard output changes no label. This test needs a real sandbox.
- **T-TOOL-8. Fetch.** A name that resolves to a loopback address, a
  private address, and a link-local address is refused in each case. A
  name server that returns a public address for the check and a private
  one for the connection has no effect, because the connection uses the
  checked address. A redirect to a private address is refused. A response
  of a type or a size outside the bounds is refused before any of it is
  shown. What a fetch returns carries the label the kernel gives its
  origin, whatever the response says of itself (TOOL-28). After the model
  is shown a confidential value, a fetch is refused and no request leaves.
- **T-TOOL-9. An external tool.** An endpoint supplies a tool that lists
  flavors and one that asks a person to confirm an order. The first runs as
  any tool does. The second returns `pending`, the run's status is
  `awaiting` on a person, and when the endpoint resolves the call the run
  continues with the outcome. With the harness restarted while the call is
  pending, the run continues with the same outcome. Canceling the run
  sends `DELETE` for the pending call. A tool that creates a file in a
  store of the endpoint's names it as a resource, and the terminal report
  lists it.
- **T-TOOL-10. An endpoint's secret.** A session configured with a wrong
  secret is refused when it is opened. An endpoint on an address that is
  neither a Unix socket nor loopback is refused when the session is
  opened. The endpoint's secret is in no request the scripted gateway
  received, no event, no file of the sandbox, and no file of the export
  other than as a digest. The snapshot names the endpoint and its recipient.
- **T-TOOL-11. A value and a site.** A private value passed by handle
  reaches no site. A public value can be sent. The browser
  host receives operations on a page bound to a site and nothing else, and
  a browsing task runs as a child with records of its own (TOOL-35,
  TOOL-36). A search that the model service runs is absent from the
  session's tools and present in the request where the profile turns it on
  (TOOL-29).
- **T-TOOL-12. Skills.** A skill whose text asks for a tool the profile
  does not allow gains none. A script of an acquired skill runs in the
  sandbox through the shell tool. The tool that runs a script outside the
  sandbox is absent from a profile that does not name it, is
  absent from a parent whose child's profile names it, and is listed apart
  from the sandbox's tools where it is present. A model that a person told
  to do so finds a skill on a registry the test runs, acquires it, reads it and
  runs its script in the sandbox. A listing that TOOL-48 refuses is refused
  before the skill is downloaded. After a private read, a search and an
  acquisition are refused, nothing reaches the registry, and the acquired
  skill is still read. Its content is changed on disk and the next read is
  refused. A second session for the person can read the skill. The text
  keeps the private registry's label and stays out of another person's
  catalog and off the public mount.
- **T-TOOL-13. A handle to an endpoint.** An address can reach a service
  across spaces and without a space. A handle of the wrong type is refused
  before the endpoint receives the request.
- **T-TOOL-14. A proposal.** A verb whose policy requires a person's
  confirmation is called. The outcome is `pending` on a person, the server
  holds one proposal and no order, and the run's status is `awaiting`.
  When a person confirms it in the kit's stand-in for the Common Fabric
  shell, the run
  continues with a committed outcome and one order exists. When the person
  declines, the outcome is `refused` with the class `declined`.
- **T-TOOL-15. Containment.** A read through a symbolic link that leaves
  the mounts is refused. A write to a read-only mount is refused. A ninth
  named terminal is refused. A profile with no network reaches no address,
  and one constrained to a destination reaches that one alone. A name the
  profile masks cannot be listed or opened under any form the file system
  would match. The work root cannot be listed or opened by a file tool or
  by a command. Canceling a command that started a child process leaves
  neither. This test needs a real sandbox.
- **T-TOOL-16. Every response of the server.** A fixture verb is made to
  give each row of TOOL-18's table: a fault, a changed plan, a rejected
  event of each class, a busy server, a lost response, and a lost response
  whose record has been trimmed. The tool outcome is the row's in each
  case, and an order is placed at most once. A server that does not list
  the feature of TOOL-13 refuses a session in an enforcing mode. A call
  of a tool whose entry says its input goes to a destination the
  conversation's label does not flow to is refused, and the endpoint
  receives nothing. A value
  the model composed after it was shown the staff price list, written by
  a verb, is not readable by a session that may not read the price list.
- **T-TOOL-17. Knowledge.** A search of a fixture corpus returns passages
  as quoted material. A search of the pattern index is one signed request
  to the kit's stand-in for the index. During both, the scripted gateway
  receives no request other than the session's own (TOOL-33, TOOL-34). A
  profile that does research runs as a child, with records and limits of
  its own (AGENT-44).
- **T-TOOL-18. Sources.** A run reads two pages of a list, one web page
  twice, a file whose view is cut, and a file above its ceiling. Its report
  lists the two pages, the web page once with both calls, and the first
  file as partial, each with its label. It does not name the second file. A
  list of 501 rows that is read in six pages has six entries.

## Interfaces to other modules

- **To [The agent harness](26-agent-harness.md).** The loop mediates every
  outcome by the fields of TOOL-6 and the kind of TOOL-8.
- **From [Interface and reads](19-interface-and-reads.md) and
  [Invocation and outcomes](20-invocation-and-outcomes.md).** TOOL-14 to
  TOOL-18 are a client's use of them and add no message. They rely on a
  label with a result and with a description, which neither module sends
  yet.
- **From [Identity and delegation](22-identity-and-delegation.md).**
  TOOL-13 relies on IDENT-13 and IDENT-17, and on a feature of the server
  that no module states yet.
- **From [Effects and agents](10-effects-and-agents.md).** TOOL-19 relies
  on EFFECT-45, and on a place for proposals that no module states yet.
  The four gaps are rows of
  [What this asks of the engine](26-agent-harness.md#what-this-asks-of-the-engine).
- **To [Surfaces](24-surfaces.md).** The rows for CFS and the Weavers that
  today name the harness's Loom tools and client actions are served by
  external tools.
- **To [Harness runs and records](28-harness-runs-and-records.md).** The
  bodies of TOOL-40 are types of the records crate, and a profile's entry
  for a provider is validated there.

## Open questions

- **An endpoint that is not local.** TOOL-41 refuses one. A deployment in
  which the harness and the program that supplies tools are on different
  machines needs transport security and a way for each side to know the
  other, and none is specified.
- **Model Context Protocol.** A provider that bridges to servers of that
  protocol would supply third-party tools as unvouched. Whether to build it
  is open, and nothing here depends on it.
- **A preview of a pattern.** Today a tool drives a browser against a
  pattern in the sandbox (G-026). What replaces it on this engine, and
  which provider holds it, is not decided.
- **How the pattern index learns of a saved pattern.** TOOL-34 leaves it
  to the index. The index's own move to this engine is not specified.
- **An acquired skill on several machines.** TOOL-32 keeps it in one
  harness's home. A skill a person wants on every machine would need a
  pattern to hold it.
- **One mount for public skills.** The sandbox mounts public content,
  so a command can list and read what other sessions of the same store
  acquired. The files are public, and which ones are there is not. A mount
  for each session would need the sandbox provider to take mounts from
  another provider.
- **Which built-in tools may run beside others.** See the open question of
  [module 26](26-agent-harness.md#open-questions).
