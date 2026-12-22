# Interface and reads

Module 19 of [the runtime](README.md). It specifies how a
client that was not built for a pattern finds out what an instance offers,
reads it once or follows it, and what each of those reveals. Review it
with knowledge of the command line, the file-system mount, the agent
harness, and the Contextual Flow Control specification's rules on
metadata, row-set reads, and existence.

## Scope

A plan's interface lists every exported view, query, verb, and output with
its types, its declared effects, the requirements a caller has to meet,
and its counts of work
([PLAN-51 and PLAN-52](03-compiler-and-plan.md)). A browser never asks for
it, because the plan it is sent contains it. A tool, an agent, and a
service are not sent plans and have no way to ask. This module adds that
way: one message that returns an interface, one flag that makes a
subscription a single read, and one query for a row a client holds a
reference to.

It adds no interface for queries a client composes. A client reads what a
pattern exports, with the parameters the pattern declares, and nothing
else.

## Design

### What a client can find

- **READ-1.** A client finds things in a space in three ways and no
  other: it resolves an address
  ([ADDR-14](18-addresses.md#resolution)), it describes an instance
  (READ-4), and it reads or subscribes to an exported view. No message
  lists a space's relations, returns the rows of a relation by the
  relation's name, evaluates an expression the client sent, or reads the
  store's tables.
- **READ-2.** A client with only a space's address starts from the two
  reserved instances ([ADDR-9](18-addresses.md#instances-exports-and-rows)):
  the root instance, whose exports are whatever the product chose to
  show, and the space instance, whose views are fixed
  ([SPACE-16](21-spaces-and-membership.md#the-space-instance)). From
  there it follows references in the rows it is sent, and names
  ([ADDR-17](18-addresses.md#resolution)). A product whose instances
  should be found by tools exports a view of them from its root pattern.
- **READ-3.** A filter, an order, a search, a join, and an aggregate reach a
  client only as a declared parameter of an exported query ([Queries that take
  parameters](07-queries-views-and-rules.md#queries-that-take-parameters)) or as
  the search of [Search](15-search.md). A client narrows what it is sent in two
  ways only: a window, and a projection (READ-11).

### Describing

- **READ-4.** The `describe` message carries a request identifier, a
  space, and an instance the session was sent or resolved. The server
  returns `described`, which carries the space's current generation
  ([STORE-70](06-store-and-commit.md#positions)), the instance's lineage, the
  hash of its plan, and its effective interface. It lists for each
  export its present name, its permanent identifier, its kind, its row
  type or its event and result types, its parameters, its declared
  effects, its declared requirements, and its counts of work. A bound
  handler ([CORE-108](04-core-execution.md)) is not an export and is not
  described.
  Under [LABEL-100](08-labels-and-policy.md#rulings-needed), tagged
  field 5 carries the session identifier and dictionary entry for the
  instance's existence label, in the format of CALL-28.
- **READ-5.** `described` also carries, for each export, the description
  its author wrote, which the compiler takes from the comment on the
  declaration and stores in the plan's `debug` section
  ([PLAN-96](03-compiler-and-plan.md)). A description is not part of the
  plan's identity ([PLAN-56](03-compiler-and-plan.md)), so a change to a
  comment changes no plan hash.
- **READ-6.** An interface is described to a session that may receive the
  instance's plan
  ([LABEL-96](08-labels-and-policy.md#observations)) and may read the
  instance's existence. Any other session gets the refusal of a row it
  may not read. For each verb, `described` states one of three things
  about the session's principal: it meets the declared requirements, it
  does not, or the requirements depend on the event and are decided at
  commit. The server computes that from the principal's role and the
  declared requirements and from no row. A principal whose role is
  `sender` is described only the verbs it may call
  ([SHARE-15](23-sharing-and-invitations.md#sending-without-reading)).
- **READ-7.** A `describe` runs no handler and no query, creates no
  demand ([Demand](07-queries-views-and-rules.md#demand)), admits no
  event, and writes nothing. Its response depends on the principal's
  access, the installed plans, and authenticated instance bindings.
  For a result spread (LANG-61), the server checks access again at every
  provider. It follows only an absent name. A reserved name, an ambiguous
  match, a denial, or a failed read ends that lookup. A repeated instance
  or a path beyond sixteen edges stops traversal.

  Each inherited export retains its owning instance, lineage, plan hash,
  and identifier. The caller resolves the provider's address for a read,
  subscription, or invocation and uses the same credentials, parameters,
  evidence, and label checks as a direct caller. Clients refresh a
  delegated description even when the wrapper plan has not changed.
  For an inherited `[UI.web]` or `[UI]`, the opening subscription
  ([CONN-9](17-connection-and-compatibility.md#opening-a-session)) names
  the provider, even when the wrapper assigns the same numeric identifier
  to another view.

  When another pattern embeds the wrapper, its private member template
  mounts the provider under the wrapper. The parent retains the wrapper
  handle, and the provider keeps its own identity and controls. This
  template supplies no public export or independent read capability.
  A local web view takes precedence and needs no forwarding template.
- **READ-8.** Types in `described` are structural: a record with named
  fields, a union with tags, an array, a scalar, or a reference to a row
  type or an instance interface. An instance reference accepts a local
  handle or a space-qualified address and names the required interface
  by its identifier in the described plan. Each field carries its
  permanent identifier, whether it is a
  reference position
  ([CALL-4](20-invocation-and-outcomes.md#one-invocation)), and its
  declared label derivation. The encoding is the one of
  [CONN-2](17-connection-and-compatibility.md#kinds-of-client). A client
  builds the schema of an agent's tool, a form, or a file layout from it
  without the pattern's source.
- **READ-9.** There is no catalog of tools apart from this. The agent
  harness makes a tool from each verb and each query that `described`
  says the session may use, with the export's name, its description, its
  types, and a class taken from its declared effects: it reads, it
  changes rows, or it reaches outside
  ([Tools](10-effects-and-agents.md#tools)).

```rust
// Shown for illustration only.
struct Described {
    request: RequestId,
    lineage: LineageId,
    plan: PlanHash,
    exports: Vec<Export>,
    origins: Option<Map<Text, ExportOrigin>>,
}

struct Export {
    id: ExportId,
    name: Text,
    kind: ExportKind, // View, Query, Verb, or Output
    description: Option<Text>,
    parameters: Vec<Parameter>,
    rows: Option<Type>,   // a view, a query, or an output
    event: Option<Type>,  // a verb
    result: Option<Type>, // a verb
    effects: Vec<Effect>,
    requirements: Vec<Requirement>,
    work: WorkCounts,
    callable: Option<Callable>, // Meets, DoesNotMeet, or AtCommit, for a verb
}
```

- **READ-19.** Each described verb reports `needs_person` (`needsPerson`
  in TypeScript). It is true for a person-only operation or one requiring
  confirmation or gesture evidence, even when the caller meets the role
  requirement. Tools use this bit to propose the action under EFFECT-54.
  The server still checks evidence at invocation. Tag 6 of `described`
  carries one boolean per local verb in export order, omitting non-verbs.
  A missing tag defaults to false for older descriptions.

  Tag 8 is present for a delegated interface, even with no inherited
  exports. It carries a count and then, for each inherited export, the
  provider instance identifier, lineage, and plan hash (32 bytes each),
  the `needs_person` boolean, and the export. Only local exports appear
  in the base list. A name occurs once in the combined interface.
  Identifiers are unique within an instance and export kind.

### Reading

- **READ-10.** A `subscribe` with the flag `once` is a _read_. The server
  returns one `first`, at a durable position that the `first`
  states, and holds no subscription afterwards. The demand a read
  creates ends when its response is sent. Apart from a `skip` read that
  drops a withheld contributor and records the durable audit event of
  [VIEW-10](07-queries-views-and-rules.md) and
  [LABEL-84](08-labels-and-policy.md), a read commits nothing and admits no
  event; in every case it materializes no derived or watermark row that a
  later reader would find.
- **READ-11.** A `subscribe` may carry a _projection_: a list of fields
  of the view's row type, by permanent identifier. The server sends only
  those fields, and what it sends carries the labels of those fields and
  of the selection
  ([Projections](08-labels-and-policy.md#projections)). A projection
  never selects a field the view does not export.
- **READ-12.** A row client is sent no plan, template, or handler
  ([CONN-1](17-connection-and-compatibility.md#kinds-of-client)). Each
  `first` and `frame` it receives names, for the rows it carries, the
  hash of the plan whose interface gives their types, and the client
  decodes with the interface it got from `describe`. An engine client
  can request this same delivery for a subscription with the `rows`
  extension (tag 9, one byte of value 1), including a view it also
  renders under another subscription identifier. Each subscription
  retains its delivery format when a frame updates both.

  A reader resuming a retained full export can offer the SHA-256 digest of
  the complete projection bytes (tag 10, 32 bytes). This requires the rows
  extension, positions and generation on a continuing read. The server
  releases the current view under the current reader's authority before
  comparing bytes. On an exact match of positions, generation and digest
  with no support rows or paint, it can send an empty delta carrying the
  subscription and request identifiers and the current dictionaries. The
  reader decodes its copy against these dictionaries, checking the plan
  and binding as for a fresh baseline. Any difference gives a replacement
  baseline or refusal. A digest conveys no authority. Older servers can
  ignore the offers.

  On the main branch the reader may also offer tag 11 with tag 10. Its
  32-byte plan hash precedes 1 to 1,024 distinct SHA-256 digests, one
  per update in retained wire order. Each covers the complete encoded
  update from its tag through its final field, with every label class
  index, and any definition after it, replaced by the SHA-256 digest of
  the encoded label. A row inserted ahead of an update can renumber the
  update's classes and leaves its digest unchanged. A different label
  changes it. When positions advance within the same partitions,
  generation and plan, a server may encode the newly released `first`
  using matching updates. A restore gap that requires notice, support
  rows or paint rules out this encoding.

  The rows payload starts with the little-endian u32 value 2 and the
  SHA-256 digest of the complete new projection. A u32 count and that many
  encoded labels list the classes the literals use. A u32 match count
  follows. Each match consists of a length-prefixed literal and a
  zero-based u32 offer index. The rest of the payload is the final
  literal. Append each literal and the indexed update in sequence, then
  the final literal. An index may occur only once. Literals start after
  the projection's leading zero word, and each class index in them refers
  to the list. A copied update takes its labels from the retained
  projection. Number the classes by first use in the joined edits,
  writing each definition after its first index. Check the frame bound
  and the complete digest before decoding any rows or label references. A
  failed reconstruction withdraws the stored window. The reader retries
  once without positions or offers.

  This encodes a complete current release. The server consults no prior
  row values and sends no removal identifiers. It sends current ordering,
  dictionaries and binding even when every update matches. It uses this
  encoding only when the saved bytes exceed the size of tag 11. An offer
  still costs upload bytes on a miss or an unchanged acknowledgement.
- **READ-13.** The space instance exports the query `row`, which takes a
  reference and returns the row it designates, with the fields of the
  row's declared type, under the dereference rule of
  [DATA-61](05-data-model.md#references). A client uses it to read a row
  it was sent a reference to and has no view of. It returns one row and
  reads no relation by name.
- **READ-14.** A subscription from a row client follows a view as a
  browser's does, with the positions and the generation of
  [CONN-15](17-connection-and-compatibility.md#keeping-a-session). A row
  client never learns of a change by reading again on a timer where it
  could subscribe. A subscription that the server can no longer serve
  receives a `refusal`, and one that fell behind receives a `first`
  ([CONN-18](17-connection-and-compatibility.md#ending-a-session)), so a
  lost subscription is always reported.

### What reading reveals

- **READ-15.** Every view of the space instance, and every exported view
  that lists things, is a row-set read
  ([Row-set reads](08-labels-and-policy.md#row-set-reads)). It refuses
  when a row it would return is unreadable, unless the owning relation
  declares that unreadable rows are skipped. No listing returns a count,
  a cursor, or an order that depends on rows the reader may not read.
- **READ-16.** A response carries positions only for the scope partitions
  the read used ([CLIENT-15](09-client-and-rendering.md#the-protocol)),
  and a position is visible only at the label of the writes that advance
  it ([LABEL-81](08-labels-and-policy.md)). A window's response says
  whether more rows follow and not how many.
- **READ-17.** What each message of this module and of
  [Addresses](18-addresses.md) can reveal is bounded by the principal's
  role:

  | Role | `resolve` | `describe` | Read or subscribe |
  | --- | --- | --- | --- |
  | None | Not found for everything | The refusal of a missing space | The refusal of a missing space, except the view `invitation` (SHARE-8) |
  | `sender` | Found for an instance it holds an address of | The verbs it may call | Rows whose label names it |
  | `reader`, `writer` | Found where it may read existence | The interface, where it may receive the plan | What labels admit |
  | `owner` | The same | The same | The same, and the owner views of the space instance |

- **READ-18.** No online message reads an earlier position, the batch log,
  another principal's events, or the store's tables. A person reads their
  own events' outcomes for the retry window
  ([CALL-18](20-invocation-and-outcomes.md#finding-an-outcome-again)), and
  membership changes through the `changes` view. Everything else about the
  past is read offline by the inspector
  ([LIFE-50](13-lifecycle-and-migration.md#tools)), by whoever the operator
  lets hold the space's file. An owner's administration is the exception:
  the `history` and `branches` views, a read on a branch made at an earlier
  position, and `undo`
  ([LIFE-68](13-lifecycle-and-migration.md#administration)).
- **READ-20.** A read or a subscription that reaches a bound of the server
  is refused, and the space answers the next request. Which bound was
  reached depends on everything the evaluation read
  ([LABEL-34](08-labels-and-policy.md#observations)). A session that may
  be shown every row the evaluation was given receives a `refusal` that
  names the bound and states its value, with the names of
  [CALL-29](20-invocation-and-outcomes.md#what-an-outcome-holds). Any
  other session receives the uniform refusal.

## Failure modes this design rules out

| Failure | Prevented by | Found by | Evidence |
| --- | --- | --- | --- |
| A tool has to run a full client runtime and read documents itself, because the server offers no way to ask what an instance exports | READ-4, READ-12 | T-READ-1 | E-041 |
| An agent is given a fixed list of tools with no regard to what its principal may call | READ-6, READ-9 | T-READ-2 | E-041 |
| A command that reads also writes, or starts computation whose results are committed | READ-7, READ-10 | T-READ-3 | E-042 |
| A listing or a search scans every row in the client, so a client is sent rows it then filters | READ-3, READ-11 | T-READ-4 | E-043 |
| A listing, a count, or a cursor tells a reader how many rows it may not read exist | READ-15, READ-16 | T-READ-5 | E-043 |
| A worker polls because it has no subscription, and misses a change between polls | READ-14 | T-READ-6 | E-044 |
| A general query interface lets a tool read what no pattern exported | READ-1, READ-13 | T-READ-7 | E-043 |
| A change to a comment changes a plan's hash and forces an upgrade | READ-5 | T-READ-8 | E-081 |
| The interface of an instance is shown to a principal that may not learn the instance exists | READ-6 | T-READ-2 | E-043 |
| A tool reads the history of a space online with no label on what it is shown | READ-18 | T-READ-7 | E-045 |

## Tests

- **T-READ-1. A client with no plan.** A row client that holds only a
  space's address resolves `~root`, describes it, reads a view, follows
  a reference in a row through `row`, describes the instance that row
  belongs to, and calls a verb. It is sent no plan. The values it
  decodes equal the values a browser shows for the same principal.
- **T-READ-2. Describing.** `described` equals the effective interface,
  export by export. For a plan with instance spread, check the declaring
  instance, lineage, and plan hash of each inherited export. Upgrade the
  provider to add an export and repeat the check with the same wrapper
  plan. For a `reader`, a `writer`, an `owner`, and a
  `sender`, the stated callability of each verb matches whether an event
  from that principal is admitted. A principal that may not receive the
  plan, and one that may not read the instance's existence, each get the
  refusal of an unreadable row, in equal bytes in two worlds that differ
  in whether the instance exists.
- **T-READ-3. A read changes nothing.** Before and after 1,000 reads (none
  dropping a withheld `skip` contributor, whose audit event T-VIEW-22
  covers) and describes, the space's positions, its event table, its rows,
  and the count of materialized derived rows are equal, and no subscription
  or demand remains. `described` is equal bytes in two worlds that differ
  in every row of the space.
- **T-READ-4. Narrowing.** A read with a window and a projection sends
  the selected fields of the window's rows and no other bytes of the
  rows, counted in the message's length against a relation of 10,000
  rows. A projection that names a field the view does not export is
  refused. A read of a view that holds more elements in one value than a
  value may is refused with the bound `elements` and its value, and a
  read of another view of the same instance is answered after it.
- **T-READ-5. Listings.** For each view of the space instance and for a
  pattern's exported list, two worlds differ only in a row the reader
  may not read. A strict view refuses in both. A view whose relation
  declares skipping returns equal bytes in both, including positions and
  the mark that more rows follow.
- **T-READ-6. Following.** A row client subscribes, is disconnected, and
  subscribes again from its positions: it receives exactly the changes
  it missed. Its access is revoked: it receives a `refusal`. It stops
  reading until its buffer overflows: it receives a `first`. In no case
  does it hold rows that differ from the server's without having been
  told.
- **T-READ-7. No other way in.** Every message kind is sent with a
  relation's name, a table's name, an expression, an earlier position,
  and another principal's event identifier in each field that takes
  text or an identifier: none returns a row that an exported view does
  not return to that principal.
- **T-READ-8. Descriptions.** A bundle is saved again with only a comment
  changed: the plan hash is equal, `described` carries the new
  description, and no instance is upgraded.

- **T-READ-9. Person evidence.** Rust and TypeScript decode and re-encode
  shared descriptions with both values. A live Home instance marks its
  reviewed decisions true and its delegable proposal verb false.

## Interfaces to other modules

- [Compiler and plan](03-compiler-and-plan.md) puts the interface in the
  plan and descriptions in the `debug` section.
- [Queries, views, and rules](07-queries-views-and-rules.md) evaluates a
  read as it evaluates a subscription, with demand that ends.
- [Labels and policy](08-labels-and-policy.md) decides every row sent,
  and who may receive a plan.
- [Client and rendering](09-client-and-rendering.md) defines `subscribe`,
  `first`, and `frame`. `describe`, `described`, and the flag `once` are
  added to its table of messages.
- [Effects and agents](10-effects-and-agents.md) builds an agent's tools
  from `described`.
- [Lifecycle and migration](13-lifecycle-and-migration.md) keeps the
  inspector offline.
- [Addresses](18-addresses.md) resolves what is described and read.

## Rulings needed

| Item | Proposed here | Why it needs a ruling |
| --- | --- | --- |
| Who may read an interface | READ-6: whoever may receive the plan and may read the instance's existence | The specification rules on values and existence, and not on the names and types an instance exports |
| Callability computed from the role | READ-6 | That a principal's role is not confidential from that principal is assumed |
| Listings as row-set reads | READ-15 | The specification's rule covers reads by patterns. That it covers the server's own listings is an extension |
| A window's "more rows follow" | READ-16 | It is one bit about rows not yet sent, which the reader may read |

Each is a row of [Rulings needed](08-labels-and-policy.md#rulings-needed).

## Open questions

- **A description in another language.** READ-5 carries one text per
  export. A product that shows tools to people in several languages needs
  more than one.
- **A read of a view at a stated position.** READ-10 reads at the newest
  durable position. A tool that reads two views and needs them at one
  position reads them in one subscription or accepts two positions.
- **The size of an interface.** A pattern with hundreds of exports sends
  a large `described`. Whether `describe` should take a list of exports
  is decided by measurement.
