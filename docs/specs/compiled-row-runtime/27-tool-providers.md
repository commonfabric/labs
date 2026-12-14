# Tool providers

Module 27 of [the compiled row runtime](README.md). It specifies how
[the agent harness](26-agent-harness.md) is supplied with tools: the
interface every tool is behind, who vouches for the label of a result, the
providers built into the binary, and the protocol by which a program
outside the harness supplies tools. Review it with knowledge of the
harness's tools, the sandbox, and the products that add tools of their own.

## Scope

In scope: the provider interface, the descriptor of a tool, the context of a
call, the outcome, trust kinds, the seven built-in providers, and the host
tools protocol.

Out of scope: the loop that calls a provider and mediates its outcomes
([26](26-agent-harness.md)), how a profile selects providers
([28](28-harness-runs-and-records.md#profiles)), and what an instance
exports and how it is described
([19](19-interface-and-reads.md)).

## Design

### What a provider is

A _provider_ supplies a set of tools to a run and returns, with each
result, everything the loop needs in order to show it to a model and to
record it. Today that knowledge is in the loop, by tool name (G-002,
G-004).

```rust
// A sketch of shape, not a final signature.
trait Provider {
    /// Called once when a run starts. Returns the tools this run is offered.
    async fn open(&mut self, run: &RunSnapshot) -> Result<Vec<Descriptor>, Fault>;

    /// Whether what the provider depends on is reachable.
    async fn health(&self) -> Health;

    /// The effect class of one call, for a tool whose class depends on its input.
    fn effect_of(&self, tool: &str, input: &Value) -> Effect;

    async fn invoke(&self, call: CallContext, tool: &str, input: Value) -> Outcome;

    /// The recorded outcome of a call, for a repeatable tool.
    async fn outcome(&self, call: CallId) -> Option<Outcome>;

    async fn cancel(&self, call: CallId);
    async fn close(&mut self);
}
```

- **TOOL-1.** A provider is opened once for a run, with its entry of the
  run's configuration, and is closed when the run ends. It holds its own
  state. It reads no other provider's state, no transcript, and nothing of
  the store.
- **TOOL-2.** A tool's _descriptor_ holds: a name; a title; a description
  for the model; a schema of the input; the _effect class_, one of `read`,
  `change`, and `external`; the positions of the input that are references;
  whether a call may run beside other reads; whether a call is
  _repeatable_, which means that sending it again with the same identifier
  causes its effect once; and what a run that uses the tool comes to owe
  (AGENT-15).
- **TOOL-3.** A tool's name matches `[a-z][a-z0-9_]*` and is unique in a
  run. Two providers that describe one name, or a provider that describes a
  name of the loop's own tools, refuse the run before its first model
  request.
- **TOOL-4.** The tools of a run are those its profile allows among those
  its providers describe (AH-TOOL-1), and the list is fixed when the run
  starts. Nothing a model, a skill, a document, or a child returns adds to
  it (AH-TOOL-2). A tool whose effect depends on its input states the class
  for each call, before the gate.
- **TOOL-5.** A call's _context_ holds: the call's identifier (AGENT-12);
  the run's identifier; the run's ceiling; the conversation's label and the
  evidence of prompt authority (AGENT-29); a deadline; and a signal that
  the call is canceled. Nothing else of the run is given to a provider.
- **TOOL-6.** An _outcome_ holds:

  | Field | What it is |
  | --- | --- |
  | Disposition | `ok`; `failed`, with a class and whether the model can correct it; `refused`, with a class; `withheld`; or `pending`, on a person or on the provider |
  | Model view | What the model may be shown: text, typed fields, and attachments, within the tool's bound on size |
  | Record | The whole output, for the run's records and not for the model |
  | Label | The label of the model view |
  | Referents | The things the view names: an identity, a kind, a label, and a summary of shape for each |
  | Usage | What a model call inside the provider consumed, if there was one |
  | Resources | Anything durable the call created outside the run (AH-TOOL-9) |

- **TOOL-7.** A model view names a referent by its position in the list of
  referents and holds no address and no identifier. The loop puts a handle
  at each position (AGENT-35). The record holds the addresses.
- **TOOL-8.** Each provider has a _trust kind_, set in the run's
  configuration and recorded in the snapshot:

  | Kind | What the loop does with an outcome's label |
  | --- | --- |
  | Mediator | Accepts it. An outcome with no label is withheld under an enforcing mode (AH-CFC-6) |
  | Labeled by rule | Ignores it and assigns the label a rule of the harness gives that kind of content |
  | Unvouched | Joins it with the default label the configuration gives the provider, so a provider can raise its label and cannot lower it |

  Nothing a provider returns changes its kind (AH-CFC-2).
- **TOOL-9.** A tool that reads and then changes something includes the
  labels of what it read in what it changes (AH-CFC-10).
- **TOOL-10.** A run whose profile requires a provider is accepted only if
  the provider reports that what it depends on is reachable
  (AH-CAP-4).
- **TOOL-11.** A tool that runs on the host or in a service outside the
  sandbox is described as such, apart from the tools that run in the
  sandbox (AH-TOOL-7, AH-CONT-3). The credentials a provider holds enter
  no model view and no sandbox.
- **TOOL-12.** A provider of a repeatable tool returns the outcome it
  recorded for a call's identifier, or that it holds none.

### The Fabric provider

The Fabric provider is a client of the engine, on the Rust client library.
It is the provider that serves
[the agent harness's rows](24-surfaces.md#the-agent-harness) of the surfaces
matrix. The server is its mediator.

- **TOOL-13.** The provider opens a session with a key of its own and the
  chain of delegations from the person it acts for
  ([IDENT-13](22-identity-and-delegation.md)). It states the run's ceiling
  as the session's bound on reads (IDENT-17). It refuses a server whose
  description names another deployment than the run's configuration does.
  A session the server closes for want of authority fails the run with the
  class `authority`.
- **TOOL-14.** A run has a _target_: an instance its configuration names.
  The provider describes one tool for each verb and each query that the
  server's description of the target says the session may use
  ([READ-4 to READ-6](19-interface-and-reads.md)). A verb's effect class
  comes from its declared effects. A result the run owes to a pattern that
  asked for the run is written by calling a verb of the target.
- **TOOL-15.** Three more tools reach instances other than the target, by
  handle: one returns an instance's description, one reads a query or a
  row, and one calls a verb. The class of a call of the third is the
  verb's.
- **TOOL-16.** A description's text that a pattern's author wrote reaches a
  model as quoted material, with the label the server gives the
  description (AGENT-8). Types reach a model as structure
  ([READ-7](19-interface-and-reads.md)).
- **TOOL-17.** A read's outcome carries the label of the rows it returned,
  from the label identifiers the server sent with them
  ([READ-10](19-interface-and-reads.md)). Each row or instance a result
  names is a referent.
- **TOOL-18.** A call of a verb is one event whose identifier is the
  call's (AGENT-12, EFFECT-43), so every such tool is repeatable. The
  provider maps the server's result onto an outcome
  ([CALL-14 to CALL-17](20-invocation-and-outcomes.md)): committed is `ok`,
  refused is `refused` with the server's class, a result withheld is
  `withheld`, and an undisclosed outcome is `ok` with a view that says the
  event was sent and what it did is not shown. After a lost response the
  provider asks for the outcome by identifier
  ([CALL-18](20-invocation-and-outcomes.md)).
- **TOOL-19.** An event the server stores as a proposal for a person's
  review ([EFFECT-45](10-effects-and-agents.md#tools)) has the disposition
  `pending` on a person. The run waits, or ends its turn, as its profile
  says.
- **TOOL-20.** Tools that save a pattern's source, make an instance, name
  one, list the instances the agent made, and remove one are offered when
  the session's scope holds the role each needs
  ([LIFE-54, LIFE-59, LIFE-68, LIFE-69](13-lifecycle-and-migration.md)).
  The server compiles the source, and its diagnostics are the outcome of a
  refused save. The provider compiles nothing (AGENT-4).

### The sandbox provider

The sandbox provider runs commands in a container and supplies the file
tools. It is a mediator for what a process in the container read.

- **TOOL-21.** The tools are a shell command, with an optional named
  session; reading a file; writing a file; replacing text in a file; and
  attaching an image. Each resolves its paths against the run's table of
  mounts and refuses a path or a symbolic link that leaves it
  (AH-CONT-1). A mount is read-only or writable, and the difference is
  applied and is in the snapshot (AH-CONT-2).
- **TOOL-22.** A command runs under `runsc` as today's harness runs it: one
  container for a call, or one attached container for a named session with
  one `exec` for each call. A run has at most eight sessions. The call's
  context is passed on file descriptor 3 and the result is read from file
  descriptor 4, opened by the provider itself.
- **TOOL-23.** The call's context that the container receives holds the
  conversation's label and the evidence of prompt authority (AGENT-29).
  The record of what the process read comes back on descriptor 4. A record
  that is absent or does not parse gives an outcome with no label, which
  TOOL-8 withholds.
- **TOOL-24.** A profile states its network posture: none, constrained to
  stated destinations, or general (AH-CONT-4). The names a container must
  not see are masked in every case spelling a file system would match.
- **TOOL-25.** Canceling a call ends every process of its container before
  the cancel returns (AH-LIFE-3). The provider's `close` leaves no
  container of the run.
- **TOOL-26.** The provider builds on Linux and on macOS. On macOS the
  commands go to the virtual machine that hosts `runsc`. The provider holds
  nothing about patterns: a preview of a pattern is not its concern.

### The web provider

- **TOOL-27.** The fetch tool resolves a name, classifies every address it
  resolved to, refuses an address that is not on the open internet, and
  connects to an address it classified. A redirect is checked the same
  way. The response's type and size are bounded before any of it is shown
  (AH-OBS-2).
- **TOOL-28.** The provider is labeled by rule: fetched content has the
  label the kernel gives an external ingest of that origin.
- **TOOL-29.** A search that a model's provider runs itself is not a tool
  of this provider. It is a feature of the gateway adapter (AGENT-20), and
  a profile turns it on.

### The skills provider

- **TOOL-30.** The provider reads skills from the roots the configuration
  names. A skill's text is quoted material, and a skill adds no tool
  (AH-TOOL-2).
- **TOOL-31.** A skill's script runs in the sandbox, with the interpreter
  the sandbox's file system holds. Running one on the host is a separate
  tool that a profile has to allow by name (AH-CONT-3).
- **TOOL-32.** A skill acquired from a registry is fetched at a commit the
  provider pins, is identified by the digest of its content, and is kept in
  the harness's home. Acquiring one does not allow its scripts.

### The knowledge provider

- **TOOL-33.** The tools search the documentation corpus under the roots
  the configuration names, search the pattern index, read an indexed
  pattern's source, and record feedback on one. None of them runs a model.
- **TOOL-34.** A request to the pattern index is signed with the agent's
  key. Checking the syntax of an example is a call of the engine's compiler
  crate. Publishing a pattern is a save through the Fabric provider, and
  the server decides whether what was saved renders.

### The browsing provider

- **TOOL-35.** The provider reaches a browser through one interface, the
  _browser host_: operations on a session that is bound to a site, each
  with a typed result. The address of a browser host is configuration. The
  harness relays no browser's stream through its own protocol.
- **TOOL-36.** The roles of a browsing task are child profiles (AGENT-44):
  each has the tools of its role and a ceiling, and returns a typed
  answer.
- **TOOL-37.** What may be typed into a site, and what a role may be
  shown of a page, are decided by the kernel on the labels of the value and
  of the site. A value behind a handle is sent to a site only when its
  label flows to the site's.
- **TOOL-38.** The lists that say which facts may be released to which
  sites are configuration.

### Host tools

A program outside the harness supplies tools through one protocol. CFS
supplies Loom's tools and the Weaver's actions this way, and the harness
holds no name of either.

- **TOOL-39.** A _host tools endpoint_ is an entry of a profile: where to
  connect, a secret, a trust kind, the tools allowed from it, and a
  `caller` object of the caller's own that is sent with every request and
  never read.
- **TOOL-40.** The protocol is HTTP with JSON bodies, over a Unix socket or
  a loopback address:

  | Request | Returns |
  | --- | --- |
  | `GET /tools` | The descriptors (TOOL-2) |
  | `GET /health` | Whether the endpoint can serve calls |
  | `POST /calls` with the call's context, a tool's name, and the input | An outcome (TOOL-6), which may be `pending` |
  | `GET /calls/{id}` | The outcome of a call, waiting while it is `pending` |
  | `DELETE /calls/{id}` | Cancels a call |

  Every body is a type of the records crate
  ([RUN-17](28-harness-runs-and-records.md#records)).
- **TOOL-41.** Every request carries the endpoint's secret, and an endpoint
  refuses a request without it. An endpoint that is not on a Unix socket or
  a loopback address is refused when the run starts.
- **TOOL-42.** The endpoint's descriptors are read once, when the run
  starts (TOOL-4). A descriptor that does not match the schema of
  descriptors refuses the run.
- **TOOL-43.** A handle in a reference position is sent to an endpoint as
  the referent's address only if the endpoint's entry admits the
  referent's space. Otherwise the call is refused before it is sent
  (AH-TOOL-8).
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
| A provider's JSON says its own result is trusted, and it is taken at its word | TOOL-8, TOOL-44 | T-TOOL-3 | G-022 |
| An endpoint that supplies labeled answers is reached with no credential | TOOL-41 | T-TOOL-10 | G-022 |
| Four channels to programs outside the process, each with its own messages and its own copies in other repositories | TOOL-40, TOOL-45 | T-TOOL-9 | G-021, G-064 |
| A product's tools are compiled in beside a mechanism that could carry them | TOOL-39, TOOL-46 | T-AGENT-1 | G-023 |
| The harness compiles or renders a pattern to decide something the server decides again | TOOL-20, TOOL-34 | T-TOOL-6 | G-042, G-043, G-024 |
| The tools a run offers change in the middle of the run | TOOL-4, TOOL-42 | T-TOOL-2 | G-003 |
| A tool call is sent twice to the server as two events | TOOL-18 | T-TOOL-5 | G-046 |
| A confidential result is reported as a failure and the model tries again | TOOL-18 | T-TOOL-5 | E-033 |
| A sandboxed process's output is shown with no record of what the process read | TOOL-23 | T-TOOL-7 | G-051 |
| The address a fetch checked is not the address it connected to | TOOL-27 | T-TOOL-8 | G-027 |
| A value behind a handle is typed into a site its label does not flow to | TOOL-37 | T-TOOL-11 | G-057 |
| A skill a model found adds a tool or runs on the host | TOOL-30 to TOOL-32 | T-TOOL-12 | G-024 |

## Tests

Each test runs through
[the conformance kit](29-harness-targets-and-conformance.md#the-conformance-kit).
The kit supplies a row server with fixture patterns of a bakery: orders, a
price list only staff may read, and a verb that places an order.

- **T-TOOL-1. What a provider is given.** A provider written in the test
  records what it receives at `open` and at each `invoke`. It receives its
  own configuration entry and the fields of TOOL-5, and no other state.
- **T-TOOL-2. A fixed list.** The tools the model is offered are the same
  in every request of a run. A host tools endpoint that returns a different
  list on a second request does not change them. Two providers that
  describe one name refuse the run.
- **T-TOOL-3. Trust kinds.** One provider returns the same outcome, with a
  public label on confidential content, under each kind. As a mediator its
  label is accepted. As unvouched its label is joined with the configured
  default, and the content is withheld from a run whose ceiling is below
  the default. A field of the outcome that claims a kind is ignored.
- **T-TOOL-4. The target's tools.** For a target that exports two verbs and
  one query, of which the session's role may use one verb, the run is
  offered that verb and the query. The verb's class is the class of its
  declared effects. The author's description is in a part marked as quoted
  material.
- **T-TOOL-5. One event for one call.** A scripted response is delivered to
  the harness twice. The server holds one event for each tool call, counted
  by the orders placed. With the connection cut after the event is durable,
  the run reads the outcome by identifier and places no second order. A
  verb that returns the staff price list to a session that may not read it
  gives a `withheld` outcome, and one that branches on it gives an `ok`
  outcome that shows nothing of what was done, and in neither case does the
  harness send the event again.
- **T-TOOL-6. Nothing compiled locally.** A run saves a pattern's source
  with an error in it. The diagnostics the model is shown are the
  server's. The harness process starts no compiler and no renderer,
  checked by the list of crates the provider's manifest names.
- **T-TOOL-7. What a process read.** A command reads a file whose mount
  carries a label above the run's ceiling. Its output is withheld. With the
  record on descriptor 4 removed by a fault the test injects, the output is
  withheld under an enforcing mode. This test needs a real sandbox.
- **T-TOOL-8. Fetch.** A name that resolves to a loopback address, a
  private address, and a link-local address is refused in each case. A
  server that answers a name with a public address for the check and a
  private one for the connection is refused, because the connection uses
  the checked address. A redirect to a private address is refused.
- **T-TOOL-9. A host tool.** An endpoint supplies a tool that lists
  flavors and one that asks a person to confirm an order. The first runs as
  any tool does. The second returns `pending`, the run's status is
  `awaiting` on a person, and when the endpoint resolves the call the run
  continues with the outcome. Canceling the run sends `DELETE` for the
  pending call.
- **T-TOOL-10. An endpoint's secret.** A run configured with a wrong secret
  is refused when it starts. An endpoint on an address that is neither a
  Unix socket nor loopback is refused when the run starts.
- **T-TOOL-11. A value and a site.** A handle whose value's label does not
  flow to a site's label is refused as input to that site, and nothing is
  sent to the browser host. A value whose label flows is sent.
- **T-TOOL-12. Skills.** A skill whose text asks for a tool the profile
  does not allow gains none. A script of an acquired skill does not run
  until the profile allows it, and then runs in the sandbox.
- **T-TOOL-13. A handle to an endpoint.** A handle whose referent is in a
  space the endpoint's entry does not admit is refused before any request
  to the endpoint.
- **T-TOOL-14. A proposal.** A verb whose policy requires a person's
  confirmation is called. The outcome is `pending` on a person, the server
  holds one proposal and no order, and the run's status is `awaiting`.
  When a person confirms it in the kit's stand-in for a shell, the run
  continues with a committed outcome and one order exists.
- **T-TOOL-15. Containment.** A read through a symbolic link that leaves
  the mounts is refused. A write to a read-only mount is refused. A ninth
  named session is refused. A profile with no network reaches no address,
  and one constrained to a destination reaches that one alone. A name the
  profile masks cannot be listed or opened under any spelling. Canceling a
  command that started a child process leaves neither. This test needs a
  real sandbox.

## Interfaces to other modules

- **To [The agent harness](26-agent-harness.md).** The loop mediates every
  outcome by the fields of TOOL-6 and the kind of TOOL-8.
- **From [Interface and reads](19-interface-and-reads.md) and
  [Invocation and outcomes](20-invocation-and-outcomes.md).** TOOL-14 to
  TOOL-18 are a client's use of them and add no message.
- **From [Identity and delegation](22-identity-and-delegation.md).**
  TOOL-13 relies on IDENT-13 and IDENT-17.
- **To [Surfaces](24-surfaces.md).** The rows for CFS and the Weavers that
  today name the harness's Loom tools and client actions are served by
  host tools.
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
- **Where an acquired skill is kept.** Today it is written into a space.
  TOOL-32 keeps it in the harness's home. A skill a person wants on every
  machine would need a pattern to hold it.
- **Which built-in tools may run beside others.** See the open question of
  [module 26](26-agent-harness.md#open-questions).
