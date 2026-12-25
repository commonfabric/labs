# Addresses

Module 18 of [the runtime](README.md). It specifies the one
written form by which a person, a tool, a link, or a message names a
deployment, a space, an instance, an export, a row, or a field, how that
form is parsed and written, and how the server turns it into an identifier
a session may use. Review it with knowledge of the command line, of links
between products, and of the rule that a reference designates and grants
nothing.

## Scope

[Data model](05-data-model.md#identity) gives every row an identifier of 32
bytes. [Client and rendering](09-client-and-rendering.md#the-protocol) lets a
client name a row only by an identifier the server sent to its session
(CLIENT-18). [Lifecycle and migration](13-lifecycle-and-migration.md#tools)
requires that an address a tool prints is accepted by the repository's parser
(LIFE-52). No module says what an address is. This module does, and it closes
that requirement.

An address is a designation. Nothing in this module gives a principal access,
and [Sharing and invitations](23-sharing-and-invitations.md#what-gives-access)
lists what does.

## Design

### The form

- **ADDR-1.** An address designates exactly one of these:

  | Designates | Written as |
  | --- | --- |
  | A deployment | The scheme and an authority |
  | A space | A deployment and a space identifier |
  | An instance | A space and an entity that is an instance |
  | An export of an instance: a view, a query, a verb, or an output | An instance and one name |
  | A row | A space and an entity that is a row |
  | A field of a row, or a value nested in one | A row and one or more names or indexes |

- **ADDR-2.** The grammar of an address is this, and a string that does
  not match it is not an address:

  ```text
  address   = "cf://" authority [ "/" space [ "/" entity *( "/" token ) ] ]
  authority = host [ ":" port ]
  space     = "did:peer:3z" 46base58
  entity    = row-id / name / reserved
  row-id    = "cfrow1:" 64( DIGIT / "a"-"f" )
  name      = word *( "-" word )            ; at most 80 characters
  word      = 1*( DIGIT / "a"-"z" )
  reserved  = "~space" / "~root"
  token     = 1*( unreserved / pct-encoded )
  ```

  `host`, `port`, `unreserved`, and `pct-encoded` are those of RFC 3986,
  and `base58` is a character of the Bitcoin alphabet. A space is written
  as its identifier
  ([IDENT-1](22-identity-and-delegation.md#principals)), which has 57
  characters. The examples in this module shorten it. An address has no
  query and no fragment.

  ```text
  cf://bakery.example
  cf://bakery.example/did:peer:3zQmBakerySpace
  cf://bakery.example/did:peer:3zQmBakerySpace/orders
  cf://bakery.example/did:peer:3zQmBakerySpace/orders/add
  cf://bakery.example/did:peer:3zQmBakerySpace/~space/members
  cf://bakery.example/did:peer:3zQmBakerySpace/cfrow1:9f2c...41/flavor
  cf://bakery.example/did:peer:3zQmBakerySpace/cfrow1:9f2c...41/tasters/0/name
  ```

  The row identifiers in these examples are shortened for the page.

### The authority

- **ADDR-3.** The authority names the deployment that holds the space: the
  host and port at which its server description is served
  ([CONN-3](17-connection-and-compatibility.md#the-server-description)).
  It is a location. It is not part of the identity of anything, and two
  addresses that differ only in authority designate the same thing when
  both resolve.
- **ADDR-4.** The identity of a row is its space's identifier and its own
  identifier ([DATA-17](05-data-model.md#identity)). Neither changes when
  a plan is upgraded, when a field or an export is renamed, when the
  space's file is restored from a backup, or when the space is held by
  another deployment. An address written with identifiers therefore
  designates the same row for as long as the row exists, at whatever
  authority holds the space.
- **ADDR-5.** A client resolves an address by opening a session with the
  deployment its authority names, as the client's own principal. A server
  resolves no address whose authority is not its own. Reading across
  deployments on a viewer's behalf is the mirror of
  [Across spaces and servers](12-across-spaces-and-servers.md) and uses
  no address.

### Instances, exports, and rows

- **ADDR-6.** A row identifier is written as `cfrow1:` followed by its 32
  bytes in lowercase hexadecimal. An instance is designated by the
  identifier of its instance row. This holds for the root instance as for
  any other: its identifier is minted when the instance is made
  ([DATA-17](05-data-model.md#identity)), is not the hash of its plan,
  and stays when its lineage is upgraded.
- **ADDR-7.** A _name_ designates what the space's `names` relation binds
  it to (ADDR-17). An address with a name is resolved when it is used and
  may designate another entity later. A reference stored in a row, an
  identifier a client keeps, and an address a tool prints for later use
  hold the identifier and never the name.
- **ADDR-8.** Tokens after an entity are read by what the entity is:

  1. After an instance, one token names an export. A local declaration
     reserves its name. Only an absent name follows a plan's instance
     spread to the authenticated provider, with the same principal and
     access checks at each step. A refusal, a failed lookup, an input that
     the principal may not read, a repeated instance, or a path requiring
     more than sixteen edges ends resolution.
     The canonical address names the declaring instance. More than one
     token designates nothing.
  2. After a row, each token names a field of the row's type, then a
     field of a nested record, or is the decimal index of an element of
     a nested array ([DATA-68](05-data-model.md)).

  A name is matched against the plan's lock: the present name of a field
  or an export, and every former name the lock keeps for it
  ([LIFE-3](13-lifecycle-and-migration.md#field-identifiers)). An address
  written before a rename designates the same field after it.
- **ADDR-9.** Two entities are reserved in every space. `~space` is the
  space instance ([SPACE-16](21-spaces-and-membership.md#the-space-instance)).
  `~root` is the instance of the space's root lineage, and designates
  nothing in a space that has none. No name begins with `~`.
- **ADDR-10.** An address names no scope partition and no principal. A
  field in user scope ([Data model](05-data-model.md#scopes)) resolves in
  the partition of the session's principal, so one address read by two
  people designates each person's own value. A value in session scope has
  no address. A row that another row owns is designated by its own
  identifier, and its owner is not part of its address. A member of a
  collection is a row and is designated as one.

### One encoding

- **ADDR-11.** Every address has one _canonical_ encoding, and a writer
  produces only it: the scheme and the host in lowercase, no port that is
  the default for TLS, no trailing slash, no empty token, no `.` or `..`
  token, and a token's characters percent-encoded as UTF-8 with uppercase
  hexadecimal exactly where they are not `unreserved`. A canonical
  address is at most 2,048 bytes. Two canonical addresses designate the
  same thing at one authority only when they are equal bytes, apart from
  a name and the identifier it is bound to.
- **ADDR-12.** A reader has two modes. The strict mode accepts canonical
  addresses only and is what a server, a stored value, and a message
  use. The lenient mode is for what a person types: it also accepts a
  relative reference and resolves it against a base address as RFC 3986
  section 5 resolves one, then writes the canonical form. A relative
  reference is never sent in a message and never stored.

  ```text
  base       cf://bakery.example/did:peer:3zQmBakerySpace/orders
  typed      add                  -> .../did:peer:3zQmBakerySpace/add
  typed      ./orders/add         -> .../did:peer:3zQmBakerySpace/orders/add
  typed      /did:peer:3zQmOther   -> cf://bakery.example/did:peer:3zQmOther
  ```

- **ADDR-13.** There is one reader and one writer of addresses in each
  language a shipped client is written in, and each passes one file of
  vectors, a reader kept in another repository as CONN-2 says. The file is
  kept with the vectors of
  [CONN-2](17-connection-and-compatibility.md#kinds-of-client). A vector is
  an input, a mode, a base where the mode is lenient, and either the parts
  and the canonical form or the refusal. The command line, the file-system
  mount, the inspector, the shell, the agent harness, and the server call
  that reader and that writer, and no tool parses or prints an address by
  other code ([LIFE-52](13-lifecycle-and-migration.md#tools)).

### Resolution

- **ADDR-14.** The `resolve` message carries a request identifier and a
  canonical address of this deployment. The server returns
  `resolved`:

  | Result | Meaning |
  | --- | --- |
  | Found | What the address designates: its kind, the identifiers of its space and its row or instance, for an export its identifier and kind, for a field its permanent identifiers, and the canonical address written with identifiers |
  | Not found | The address designates nothing that this session may learn of |
  | Unavailable | The server cannot decide now. The client asks again after the stated time |

  A found row or instance is added to the set of identifiers the server
  has sent to the session
  ([CLIENT-18](09-client-and-rendering.md#the-protocol)), so the client
  may name it in a subscription or an event. That is all a resolution
  gives. What the session then reads or writes is decided when it reads
  or writes.
- **ADDR-15.** An address is found only where the session's principal may
  read the existence of what it designates. One result, not found, in
  equal bytes, covers a space that never existed, a deleted space, a
  space the principal has no role in, a space this deployment no longer
  holds, a row that was never made, a row that was removed, a row the
  principal may not read, a name that is not bound, and a field or an
  export the plan does not have
  ([DATA-61](05-data-model.md#references)).
- **ADDR-16.** A string is treated as an address only where a declared
  type says so: the address field of `resolve`, and an argument of an
  event at a position whose declared type is a reference
  ([CALL-4](20-invocation-and-outcomes.md#one-invocation)). A string at
  any other position is data, whatever it looks like
  ([DATA-60](05-data-model.md)).
- **ADDR-17.** A space's `names` relation binds a name to one row or
  instance. The space instance exports the view `names`, the verb `name`
  (an entity and a name), and the verb `unname` (a name). `name` is
  admitted from a `writer` who may read the entity and is refused with
  class `guard` where the name is bound. `unname` is admitted from the
  principal that bound the name and from an owner. A name and what it is
  bound to are readable by every `reader` of the space. A name is never
  bound by a write to any other relation, and the engine derives no name
  from a title or a key.

  RULING-PENDING(IDENT-26) A bounded agent creates a private binding
  in its issuer's namespace. The issuer sees that binding in place of
  a shared binding of the same name when its session can read the
  existence label. Other readers see only the shared binding. The two
  namespaces check for duplicate names independently.
- **ADDR-18.** An address contains no secret, no credential, and no
  token. A deployment's log may record any address it is sent.
- **ADDR-19.** The engine keeps no forwarding for a space that a
  deployment no longer holds, and an address with the earlier authority
  is not found there. A product that moves a space writes the new address
  where the space's members read it.
- **ADDR-20.** No address of the runtime this engine replaces resolves
  ([LIFE-31](13-lifecycle-and-migration.md#the-transition)), and the reader
  refuses its forms: an address with no scheme, an address with a member or
  a qualifier after the entity, a space written as a name that is not an
  identifier, and a space written as the identifier of an Ed25519 key
  ([IDENT-23](22-identity-and-delegation.md#principals)). The refusal of an
  address with no scheme is the strict mode's. In the lenient mode such a
  string is a relative reference (ADDR-12) and is never read as an earlier
  form.
- **ADDR-21.** A link of a product that designates something in a space
  contains the canonical address as one percent-encoded component, except
  that a link whose path is the address, alone or after a fixed prefix,
  leaves out the scheme and the authority where that deployment serves
  the page. The path then holds the rest of the canonical address as
  ADDR-11 writes it. A reader of such a path accepts both forms, takes a
  missing authority from the location's host, and gives every other part
  of the product the whole address. A product adds its own state, such as
  which panel is open, beside the address and not inside it.

  ```text
  address    cf://bakery.example/did:peer:3zQmBakerySpace/orders
  its page   https://bakery.example/did:peer:3zQmBakerySpace/orders
  elsewhere  https://shop.example/cf%3A%2F%2Fbakery.example%2Fdid%3Apeer%3A3zQmBakerySpace%2Forders
  ```

  A deployment serves the page for both forms. The first component of the
  short form begins with `did:`, and no other path of a deployment does.

```rust
// Shown for illustration only.
struct Address {
    authority: Authority,
    space: Option<SpaceId>,
    entity: Option<Entity>,
    tokens: Vec<Token>,
}

enum Entity { Row(Id), Name(Name), SpaceInstance, Root }

enum Resolved {
    Found { kind: Kind, space: SpaceId, entity: Id, canonical: Address },
    NotFound,
    Unavailable { retry_after_ms: u32 },
}

enum Kind {
    Space,
    Instance { lineage: LineageId, plan: PlanHash },
    // View, Query, Verb, or Output
    Export { export: ExportId, what: ExportKind },
    Row,
    Field { path: Vec<FieldId> },
}
```

## Failure modes this design rules out

| Failure | Prevented by | Found by | Evidence |
| --- | --- | --- | --- |
| Several readers and writers of addresses disagree on escaping, defaults, and which parts they accept | ADDR-11, ADDR-13 | T-ADDR-1, T-ADDR-2 | E-024 |
| An address has no place for the server, so a client finds a space by a rule outside the address | ADDR-2, ADDR-3 | T-ADDR-1 | E-006 |
| A string that has the form of an address is followed as a reference | ADDR-16 | T-ADDR-6 | E-021 |
| Resolving an address tells a caller whether something it may not read exists | ADDR-15 | T-ADDR-4 | E-025 |
| A space written as a name resolves to a key anyone can derive | ADDR-2, ADDR-20 | T-ADDR-8 | E-022 |
| A name is rebound and a stored reference silently designates something else | ADDR-7 | T-ADDR-5 | E-025 |
| A location carries a right: whoever holds it reads or writes | ADDR-18, SHARE-1 | T-ADDR-7 | E-023 |
| A rename of a field breaks every address written before it | ADDR-8 | T-ADDR-3 | E-024 |
| An address designates a different value for each tool because one applies a scope and another does not | ADDR-10 | T-ADDR-3 | E-024 |
| An instance is named by the hash of its plan, so an upgrade changes its address and two instances of one pattern share one | ADDR-4, ADDR-6 | T-ADDR-9 | E-027 |

## Tests

- **T-ADDR-1. Vectors.** The file of address vectors is read in strict and
  lenient mode by the Rust and TypeScript readers, and by the Swift reader
  in its own repository, with equal results, and each writer produces the
  canonical bytes. The file has at least one refused vector for each rule of
  ADDR-2 and ADDR-11: an uppercase scheme, a default port, a trailing slash,
  an empty token, a dot token, lowercase percent digits, an encoded
  unreserved character, a query, a fragment, a name with an uppercase
  letter, a row identifier of 63 digits, and 2,049 bytes.
- **T-ADDR-2. One reader.** A search of the tools' sources finds no
  parsing or printing of an address outside the shared reader and
  writer. Every address the command line, the mount, the inspector, the
  shell, and the harness print for a fixed set of rows is equal bytes.
- **T-ADDR-3. Fields.** An address of a field resolves to the field's
  permanent identifier. After the field is renamed and the plan
  upgraded, the address written before resolves to the same identifier
  and so does one written with the new name. A removed field's address
  is not found. An address of a field in user scope, resolved by two
  principals, returns each one's own value.
- **T-ADDR-4. Not found is uniform.** For a principal with no role and
  for a `reader`, each case of ADDR-15 is resolved in a pair of worlds
  that differ only in whether the thing exists: the `resolved` messages
  are equal bytes, and the time to respond does not tell the pair apart
  beyond the bound of [LABEL-59](08-labels-and-policy.md#timing).
- **T-ADDR-5. Names.** A name is bound, resolved, and released, and
  bound to another instance: an address with the name then resolves to
  the second, and the canonical address returned by the first resolution
  still resolves to the first. A second `name` for a bound name is
  refused. A `name` by a writer for an entity it may not read is refused
  with the refusal of a missing row. A write to any pattern relation
  binds no name.
- **T-ADDR-6. Data stays data.** An event carries a string that is a
  canonical address of a readable row at a position declared as text:
  the handler receives a string and the session's set of identifiers is
  unchanged. The same string at a reference position is resolved, and an
  address of a row the principal may not read at that position gets the
  refusal of a missing row.
- **T-ADDR-7. No rights.** A principal with no role resolves, describes,
  and subscribes with a canonical address copied from an owner's
  session: every result is the result for a missing space. Every address
  in the vectors and in the tools' output is searched for an
  invitation's secret and a session's token, and none contains one.
- **T-ADDR-8. Earlier forms.** Each form of ADDR-20 is refused by the
  strict and the lenient reader, with a refusal that says the form is
  not an address.
- **T-ADDR-9. Stability.** A row's canonical address is recorded. The
  plan is upgraded, the space is restored from a backup taken after the
  row was made, and the space's file is served by a second deployment:
  the address resolves to the same identifier in each case, with the
  second deployment's authority in the last. Two instances of one
  pattern have different addresses.
- **T-ADDR-10. A session's set.** A client that names an identifier it
  was never sent, and never resolved, is refused as CLIENT-18 says.
  After a resolution that found it, the same event is admitted. After a
  resolution that did not find it, the event is refused.
- **T-ADDR-11. Links.** Every canonical address in the file of vectors is
  written as the path of a page on its own deployment and on another, and
  reading the path with the page's host returns equal bytes. An empty
  component, a trailing slash, an escaped slash between components, and a
  whole address followed by another component are refused. A deployment
  serves the page for both forms, with and without `.embed`.

## Interfaces to other modules

- [Data model](05-data-model.md) defines identifiers, references, and
  scopes.
- [Client and rendering](09-client-and-rendering.md) keeps the set of
  identifiers a session was sent. `resolve` and `resolved` are added to
  its table of messages.
- [Lifecycle and migration](13-lifecycle-and-migration.md) keeps former
  names in the lock and requires one parser for every tool.
- [Connection and compatibility](17-connection-and-compatibility.md)
  serves the description the authority names.
- [Interface and reads](19-interface-and-reads.md) describes and reads
  what an address designates.
- [Invocation and outcomes](20-invocation-and-outcomes.md) resolves an
  address at a reference position of an event.
- [Spaces and membership](21-spaces-and-membership.md) defines the space
  instance.

## Rulings needed

| Item | Proposed here | Why it needs a ruling |
| --- | --- | --- |
| A name is readable by every reader of the space | ADDR-17: binding a name releases the name and the identifier it is bound to, and not the entity | A name says that an entity exists. The specification requires that existence be labeled |
| Not found for every unreadable case | ADDR-15 | The specification requires one normalized outcome. That a deleted space is included is a choice |

Both are rows of [Rulings needed](08-labels-and-policy.md#rulings-needed).

## Open questions

- **The scheme.** `cf` is proposed. A registered scheme, or a location
  under `https`, would let an operating system open an address in a
  product.
- **A released name.** ADDR-17 lets a released name be bound again.
  Whether a name should stay reserved for a time after release, so that
  an old link does not open something new, is the owner's to say.
- **A forwarding record** for a space that moved would let an old
  address resolve. It would also tell a caller that the space existed.
