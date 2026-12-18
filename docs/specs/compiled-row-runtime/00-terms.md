# Terms

The vocabulary of [the compiled row runtime](README.md). Every module uses
these words with these meanings and adds only terms of its own. A term is
defined once, here or in the module that owns it, and the module is named.

## People and places

- **Principal.** An identity that acts: a person, a profile, a service, or
  an agent. It is the identifier of an ML-DSA-65 key
  ([22](22-identity-and-delegation.md)).
- **Space.** A set of state with one member relation, one or more owners,
  one sequencer, and one database file ([21](21-spaces-and-membership.md)).
- **Home space.** The space whose identifier is a principal's identifier.
- **Member.** A principal, or `everyone`, with an entry in a space's member
  relation. The entry holds one _role_: `sender`, `reader`, `writer`, or
  `owner`.
- **Owner.** Any principal that holds the `owner` role in a space when a
  check runs. "The space's owner" means any one of them.
- **Space instance.** The instance every space has, with a fixed interface
  that the core implements, through which a space is administered.
- **Session.** One connection of one principal from one client.
- **Signing key.** The key a session authenticated with. It is the
  session's principal, or a key that a chain of delegations links to it.
- **Delegation.** A signed statement by which one principal lets a key act
  as it, either with no mark (`represents`) or within a scope, with no
  evidence of a gesture and with the delegate recorded (`acts-for`).
- **Invitation.** A record by which an owner lets a principal it cannot yet
  name, or one it can, take a role by one event, the _redemption_
  ([23](23-sharing-and-invitations.md)).
- **Viewer.** The principal a read is evaluated for.
- **Issuer.** The principal a statement belongs to.
- **Acting principal.** The principal whose event a handler is running.

## Connecting

- **Deployment.** One or more server processes that present one authority
  and one server description.
- **Engine client.** A client that holds a build of the core and predicts.
- **Row client.** A client that holds no core. It is sent rows and outcomes
  and no plans ([17](17-connection-and-compatibility.md)).
- **Feature.** A name for message kinds, fields, or behaviors that are
  defined together. A client and a server compare features and no version
  number.
- **Address.** The one written form that names a deployment, a space, an
  instance, an export, a row, or a field ([18](18-addresses.md)). Its
  _authority_ names the deployment. It designates and grants nothing.
- **Name.** A word a space binds to one row or instance, resolved when an
  address that holds it is used.
- **Describe.** To ask for an instance's interface. **Read.** A
  subscription that returns once and holds nothing
  ([19](19-interface-and-reads.md)).
- **Revision.** A count a space keeps per lineage, raised by each install,
  which a save's _condition_ names ([13](13-lifecycle-and-migration.md)).
- **Publication.** A space's offer of one lineage to other spaces, with a
  _publisher_ and an audience. A **release** is one published version,
  stated by a statement the publisher signs
  ([25](25-releases-and-following.md)).
- **Follow.** An owner's record that a lineage in a space takes a named
  publisher's releases. Its _issuer_ is the owner whose gesture recorded
  it, and an upgrade it admits acts as the issuer.
- **Reach.** What a plan declares that goes past its own rows: its sinks,
  its verbs that admit senders, the references it writes through, and its
  rules. A release under a follow is installed with its whole reach, and
  the difference from the release before is recorded.

## Programs

- **Pattern.** A program an author writes in the pattern language
  ([02](02-pattern-language.md)).
- **Plan.** What the compiler emits for a pattern: relations, inputs,
  operators, functions, handlers, rules, effect nodes, view templates, label
  derivations, and an interface ([03](03-compiler-and-plan.md)). A plan is
  identified by the hash of what executes.
- **Instance.** One use of a plan in a space: an identity, a plan hash, and
  one binding per input ([05](05-data-model.md)).
- **Sub-pattern.** A pattern another pattern applies, once or per row.
- **Function.** A body of code in the plan's function representation. A
  _pure function_ reads only its arguments. A _handler_ may also read through
  references, write rows, and enqueue effect requests.
- **Verb.** A handler that a plan exports by name, with input and result
  types.
- **Bound handler.** A handler that an event binding of its plan names, or
  that its plan gives out as a verb reference. A session may send it an
  event, and it is not an export.
- **Root instance.** The instance of a space's root lineage, which the
  address `~root` designates. A space has at most one, and its exports
  are what the space offers ([05](05-data-model.md)).
- **Wish.** An input that, where nothing binds it, reads a named export of
  the root instance of its space or of a person's home space.
- **Rule.** A trigger query and the handler it fires, with a principal and a
  budget ([07](07-queries-views-and-rules.md)).
- **Function representation (IR).** The typed form in which a plan carries
  function bodies ([03](03-compiler-and-plan.md)).
- **Fuel.** The count of work a function is charged, which is a function of
  its inputs.
- **Operation library.** The pinned implementations of string, number, and
  regular-expression operations that both builds of the core share
  ([04](04-core-execution.md)).
- **Execution profile.** The fuel cost table, the Unicode and time-zone
  data, the source of mathematical functions, and the regular-expression
  dialect a plan runs under, each by version ([04](04-core-execution.md)).
- **Lock.** The part of a pattern's bundle that records the permanent
  identifier of every relation, field, allocation site, and exported view
  the pattern has had. It is a file beside the source where the source is
  in a repository ([03](03-compiler-and-plan.md)).
- **Source record.** What links a plan to the bundle it was compiled from:
  the bundle's identity, the module and the export that declare the
  pattern, and the compiler's version ([03](03-compiler-and-plan.md)).
- **Bundle.** What one compile reads: a pattern's source modules, the
  entry module's name, and the lock ([03](03-compiler-and-plan.md)).
- **Checker.** The part of the compiler that reports every construct of a
  pattern's source that is outside the language. Its results counted over
  a set of patterns are a _census_ ([03](03-compiler-and-plan.md)).
- **Transition checker.** The TypeScript program that reports on patterns
  that run on today's runtime, which the compiler cannot type. It emits no
  plan and is removed at the cutover ([03](03-compiler-and-plan.md)).

## Data

- **Entity.** An identity. Its content is rows.
- **Row.** One tuple of a relation, with a header that holds its identity,
  its label identifiers, and its version.
- **Relation.** A set of rows of one type, in one scope, owned by one plan.
- **Record.** A row an owner keeps about an entity, written under the owner's
  authority.
- **Statement.** A row an issuer writes about entities it may not own. It
  belongs to its issuer.
- **Field.** One named, typed part of a row. A field has a permanent field
  identifier, which does not change when the field is renamed or moved.
- **Column.** How a field is stored: a table column, or a position in the
  packed column ([06](06-store-and-commit.md)).
- **Reference.** A value that names one entity, collection, or field. It
  cannot be made from a string, a number, or a hash, and it grants nothing.
- **Collection.** What an author sees as an array of rows. It is a relation,
  or a query over one.
- **Scope.** Whether state is kept per space, per user, or per session.
- **Binding.** For one input of one instance, the source it is wired to.
- **Override relation.** A sparse relation that redirects one stored field of
  one row to another source ([05](05-data-model.md)).
- **Derived collection.** A collection computed from others. Its elements
  have no stored rows, and their identities are derived from the stored rows
  they came from.
- **Cause.** What a new identity is minted from: the event that asked for
  it, the site in the plan that allocated it, and an ordinal
  ([05](05-data-model.md)).
- **Owner.** The instance or the row that a row of state belongs to.
- **Occurrence.** One membership of a row in a stored collection. A row may
  occur in a collection more than once.

## Change

- **Event.** One input to a space: a person's gesture, a rule firing, a
  response from a sink, or a message from another space. An event has a
  durable identity that a retry keeps.
- **Ingress identifier.** The durable identifier the server assigns an
  event when it admits it. No two actions share one, across restarts
  included ([06](06-store-and-commit.md)).
- **Retry key.** A key a client attaches to an event so that sending it
  again returns the recorded outcome. It is scoped to the principal and the
  target.
- **Sequencer.** The one place in a space that orders events and runs their
  handlers one after another.
- **Batch.** The events the sequencer takes together. They commit in one
  database transaction with one sync, and each keeps its own outcome.
- **Position.** A point in a space's order of commits. A read names the
  position it ran at. The _sequenced_ position is the last batch run, and
  the _durable_ position is the last batch synced.
- **Generation.** A number a space raises when it is restored from a
  backup, so that a position from before the restore is not taken for one
  after it.
- **Overlay.** The uncommitted reads, writes, and minted identities of one
  event while its handler runs.
- **Outcome.** What an event ended as: committed with a result, or refused
  with a reason.
- **Input.** A value that could not be recomputed from earlier log entries.
  Only inputs are logged.
- **Batch log.** One record per batch: its events, their outcomes, and the
  prior value of each row changed.
- **Parked on disk.** A space for which the server holds nothing in memory
  and has no file open.

## Reading

- **Query.** An expression over collections that returns rows or a value.
- **Operator.** One step of a query: scan, lookup by reference, map, filter,
  join, group and aggregate, sort and window, union, per-row application of
  a sub-plan, or `Apply`, which runs a pure function over whole collections
  and is how a derived value the compiler does not recognize is computed.
- **View.** A query some consumer reads repeatedly. A view is _maintained_
  when it has a consumer and is updated at each commit, _parked_ when it keeps
  its state and position but writes do not touch it, and _cold_ when nothing
  is kept for it.
- **Window.** The rows of an ordered collection that a consumer is looking
  at: an offset or a cursor, and a count.
- **Demand.** A subscription to a query with a cursor.
- **Memory image.** A relation's rows held in memory as one array per column
  ([06](06-store-and-commit.md)).
- **Change index.** An index of committed changes, ordered so that a view
  finds the changes in its own key range by a seek.
- **Derived relation.** Stored rows that hold a computed value, such as a
  count per group, so that a window ordered by that value is a seek in an
  index ([07](07-queries-views-and-rules.md)).
- **Recomputing evaluator.** The evaluator that computes a view from the
  current rows and keeps nothing. It defines every view.
- **Text search.** An ordering of the rows of a collection that match a
  query's words, by a relevance score ([15](15-search.md)).
- **Nearest search.** An ordering of the rows of a collection by the
  distance of each row's vector from a target vector ([15](15-search.md)).
- **Token.** One word, number, or character of a text as the search
  tokenizer splits it ([15](15-search.md)).
- **Embedding.** A vector that a model computes from a text, so that texts
  of similar meaning have vectors that are close ([15](15-search.md)).
- **Part.** The rows of a search index in one contribution class, and with
  one set of values where the search is over a filter. A search reads only
  the parts its viewer may read ([15](15-search.md)).
- **Pattern reference.** A value that names a pattern, with some of its
  inputs bound. A host that does not name the pattern can store it, pass
  it on, and make instances from it ([05](05-data-model.md)).
- **Unavailable.** What a derived value is when it has no value: pending,
  syncing, refused, error, or obsolete. A computation that reads it does
  not run, and a guard is the one way to read the reason
  ([07](07-queries-views-and-rules.md)).
- **Text field.** A field several people edit at once. It reads as a
  string and is written by edits that the core integrates in order
  ([05](05-data-model.md)).
- **Anchor.** A position in a text field that the core moves with every
  edit. A range is two anchors.
- **Presence.** What sessions show each other while they are connected and
  that is never stored: a pointer, a drag in progress, who has a view open, a
  caret ([09](09-client-and-rendering.md#presence)).
- **Room.** The values that sessions hold of one presence field, for one
  instance or one row. A session's value in a room is its _entry_.
- **Interface relation.** One row per member of a collection of instances,
  holding the interface fields its reader lists, orders, filters, or
  searches by, so that a listing reads no member's plan
  ([07](07-queries-views-and-rules.md)).
- **Kept collection.** A computed collection that the author typed
  `Kept<T>`, which the engine stores as a derived relation so that an index
  can be read over it ([02](02-pattern-language.md),
  [07](07-queries-views-and-rules.md)).

## Labels

- **Label.** The confidentiality and integrity that the CFC specification
  attaches to a value. In the engine a label is an interned identifier.
- **Label class.** One interned confidentiality label. Viewers who may read
  the same classes share work.
- **Branch label.** The label of everything a run of a function has branched
  on. It only grows during the run.
- **Sink site.** A place in a body where information leaves a run: a write,
  a creation or removal of a row, a send, an effect request, a `throw`, and
  the result of an exported query or view.
- **Influence.** A read that contributed to a sink site's label, with its
  source location, its chain of calls, and its kind: it affected the value,
  the destination chosen, or whether the site runs.
- **Static verdict.** The kernel's answer for a sink site whose labels are
  all declared, obtained by the compiler before the code runs: refused or
  allowed. A site without one is decided at run time.
- **Observation.** Anything a caller can tell apart: a result, a refusal, a
  fault and its code, fuel used, a count of rows, an audit record. Each
  carries a label.
- **Portable policy representation.** The canonical encoding of the
  specification's policy structures that a plan carries and the kernel
  checks ([08](08-labels-and-policy.md)).
- **Kernel.** The part of the core that implements the specification's
  joins, flow checks, clearance, and exchange rules.
- **Requirement.** An integrity condition a write has to meet. It can be
  stated on a field, on a reference, or on a recipient's input
  ([08](08-labels-and-policy.md)).
- **Supplier.** The party that passed a reference to the code that writes
  through it.
- **Row-set read.** A read whose result depends on which rows exist, as §8.17
  of the specification defines.

## The engine

- **Core.** The Rust library that holds the verifier, the reference
  interpreter, the executor, the kernel, the store, and the views. It is
  built twice.
- **Build.** One compilation of the core: native for the server, or
  WebAssembly for the browser.
- **Host.** What surrounds the core and gives it bytes: the server host
  ([11](11-server-host.md)) or the browser host
  ([09](09-client-and-rendering.md)). In a native application that draws
  in web views, the _native host_ surrounds the core in the application's
  process, and a _render host_ in each web view applies change lists and
  holds no core.
- **Snapshot.** The file of public values an application writes for its
  widget, which is not a client
  ([09](09-client-and-rendering.md#widgets-and-extensions)).
- **Plan verifier.** The part of the core that checks a plan before it is
  installed.
- **Reference interpreter.** The small interpreter whose behavior is the
  meaning of the function representation.
- **Executor.** The part of the core that serves requests. It evaluates
  operators over columns for batches of rows.
- **Compiler.** The program that turns pattern source into a plan. It is a
  Rust crate beside the core and outside it, and it is not trusted
  ([03](03-compiler-and-plan.md)).

## The screen

- **Template.** A static element tree with numbered holes, regions that
  switch between sub-templates, keyed lists, and event bindings.
- **Hole.** A place in a template that a value fills.
- **Delta.** A change to rows or to a view's output, sent to a subscriber.
- **Pending event.** An event a client has sent and applied locally and the
  server has not yet acknowledged.
- **Confirmed rows.** The rows the server sent a client for its
  subscriptions. The _visible state_ is the confirmed rows with the writes
  of each pending event applied in order.
- **Replica.** The SQLite file an engine client keeps on its device for
  one deployment and one reader: rows, positions, label entries, plans,
  and unsettled events ([30](30-client-replica.md)). Every _client
  instance_ of the reader on the device, which is one running core with
  its host, uses the same file.
- **Hold.** A subscription whose rows a client keeps in its replica. An
  _output hold_ keeps a view's rows as the server computed them. An _input
  hold_ keeps the rows the view reads, and the client evaluates the view.
  A hold is _live_ while its subscription is open and _dormant_ otherwise.
- **Extent.** The rows around a window that the server keeps a client
  current on, of which the client mounts the window.
- **Trusted action.** An action whose surface a trusted party reviewed, with
  a disclosure set the person must have seen.
- **Guest frame.** A `cf-iframe` guest: unrestricted browser code in a
  sandboxed frame.
- **Guest contract.** The interface that types what a guest frame is
  given and what it may send: inputs, verbs, presence, and, where asked
  for, the viewer and the participants.
- **Frame label.** The join of the labels of everything delivered to one
  guest frame, which everything the frame sends carries.

## The outside

- **Sink.** A named destination outside the engine, with a ceiling on what
  may be sent to it.
- **Connector.** Code outside patterns that holds a credential or waits on a
  network, reached through a sink.
- **Effect request.** A row that asks a sink to do something. Its response
  is a later input.
- **Outbox.** The rows a commit writes to ask sinks for effects. A request
  is sent after its commit is durable.
- **Repeatable effect.** An effect that may be issued again without changing
  the outside world, such as a fetch that only reads or a generation.

## Across spaces

- **Mirror.** A copy, on the reading server, of a projection another space
  exports, valid while a lease is current.
- **Lease.** A time-bounded statement by the source that a mirror is current.
- **Remote stage.** The part of a query that another server evaluates.
- **Freshness fence.** A check, before a commit, that remote state the commit
  relies on has not changed.
- **Contract.** What an exported view promises a reader: its fields by
  name and type, its parameters, its order, and its row mode. It is checked
  when a binding is made, and the binding then holds which permanent field
  identifier of the source each of the reader's fields was matched to.
- **Directory.** The server's record of its spaces, with what is needed to
  decide whether to wake a parked one ([11](11-server-host.md)).

## Change over time

- **Site.** A place in a plan that allocates rows or applies a sub-pattern.
  A site has a permanent identifier, so its state follows it through a plan
  upgrade ([13](13-lifecycle-and-migration.md)).
- **Migration function.** A pure function that transforms rows from one
  version of a relation to the next.
- **Transition.** The one move of the whole deployment from today's runtime
  to this engine ([13](13-lifecycle-and-migration.md#the-transition)).
- **Carry list, carry map.** The kinds of pattern whose data the transition
  carries, and, for one kind, which source documents become which calls of
  the rewritten pattern's verbs. Both belong to the transition tool.
- **Transition principal.** The principal the transition tool acts as. It
  is the issuer of everything the tool carries.
- **Parity map.** For a rewritten pattern, which test of the original each
  of its tests answers.
- **History floor.** The oldest batch whose log record a space keeps.

## Measurement

- **Target.** A latency or a count of work that the design is held to
  ([01](01-targets-and-measurement.md)).
- **Control.** The same scenario measured on today's runtime under the same
  conditions.
- **Floor.** The same operation written by hand with no engine.
- **Count of work.** Rows read, pages read, syncs, entries into the core, and
  sequential round trips, each counted by instrumentation outside the code
  under test.
- **Gate.** The set of conditions that must hold before later work starts.
