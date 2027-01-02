# Data model

Module 05 of [the runtime](README.md). It defines what state is:
entities, rows, references, identity, scopes, collections, instances, the
state a row owns, and how the engine knows where each field a reader asks for
comes from. Review it with knowledge of the row data model and of how
patterns compose.

## Scope

This module defines the logical model. How rows are laid out in SQLite and in
memory is in [Store and commit](06-store-and-commit.md). What labels mean and
how a write is admitted is in [Labels and policy](08-labels-and-policy.md).
How an author declares these things is in
[Pattern language](02-pattern-language.md).

## Design

### Values and absence

A value can be stored, returned or passed to another pattern. A missing
lookup result describes absence. A record or array cannot store absence.
The following cases use an optional, nullable string field called `note`.

| Stored record | Read of `note` | `note ?? "fallback"` | Key present |
| --- | --- | --- | --- |
| `{}` | `undefined` | `"fallback"` | No |
| `{"note":null}` | `null` | `null` | Yes |
| `{"note":""}` | `""` | `""` | Yes |

- **DATA-7.** The only stored empty value is `null`. A field's presence
  is independent of its value. The absence of the row itself is distinct
  from an existing row with no fields present. An update can omit a
  field, remove it or write a value. The plan, wire and store preserve
  these distinctions. A grouping or distinct key used in a cause
  (DATA-17) encodes presence separately so that absence, `null` and
  an empty string never share an identity. See LANG-96 for authoring,
  CORE-105 for execution and STORE-81 for the layout.

### Value equality and keys

A stored number retains the sign of zero (CORE-83). Comparison uses
the rule for the operation. For example, setting the key `-0` and
then the key `0` replaces one entry in place. A `Map` key or `Set`
element given as `-0` is kept as `0`, as in JavaScript, so `keys`,
`values` and `entries` never return `-0` for one. Storing `-0` as the
entry's value preserves its sign. Inspecting a key must leave the
original operand intact.

| Operation on two numbers | `0` and `-0` | Two NaNs |
| --- | --- | --- |
| Strict equality or `indexOf` | Equal | Unequal |
| `includes`, Map and Set keys, grouping and distinct values | Equal | Equal |
| Numeric index order (CORE-91) | Tie | Tie |
| Canonical binary64 payload (CORE-83) | Different | Same canonical NaN |

The key comparison in the second row is SameValueZero. Apply it at
every depth of an admitted key. A record compares its field identifiers
and values, an array its elements in order, and a tagged union its tag
and payload. Values of different kinds stay distinct. A row reference
compares by identity. Labels affect who can observe the comparison
and its result under [Labels and policy](08-labels-and-policy.md).
They do not make equal key contents distinct. A change of label still
requires reevaluating access.

The same comparison governs an indexed lookup and a scan over the
same keys. A grouping value used in a cause (DATA-17) must have one
encoding for equal keys. This normalization applies only to the key.
A decoder must preserve every distinction carried by the declared
value type, including signed zero and unpaired UTF-16 surrogates. A
lossy display representation cannot serve as the input for replay.

### Entities and rows

An _entity_ is an identity and nothing else. Its content is rows that name
it. A row has a header and fields.

- **DATA-1.** Every row has an identifier that the core minted
  ([Identity](#identity)). No field of a row is its identity, and no
  operation of the language sets or changes a row's identifier.
- **DATA-2.** A row is one of two kinds. A _record_ is what an owner keeps
  about an entity, written under the owner's authority. A _statement_ is a
  row an issuer writes about entities it may not own. A statement records its
  issuer in its header and carries the issuer's label and integrity. Which
  partition holds it follows its existence label (LABEL-65): a statement
  whose existence is confidential is in its issuer's partition (LABEL-44),
  and any other is in the space's. Two issuers who state the same thing
  hold two rows.
- **DATA-3.** A set or a relation between things is a query over statements
  and not a stored array on either thing. For an invented example, a bakery
  and a delivery driver each record that an order belongs on a route. Each
  writes its own statement, neither needs write authority on the route, and a
  reader decides which issuers it accepts.
- **DATA-4.** A query is complete within the collections the reader holds
  references to. Holding a reference to an entity does not give a list of
  everything that refers to it. A statement whose existence is confidential
  stays in its issuer's partition and appears only in reads its issuer may
  make.

A _relation_ is the set of rows of one row type that one site of one plan
declares. Rows of every instance of that plan in a space are in the same
relation, and each row names its _owner_: the instance it belongs to, or the
row it belongs to ([State owned by a row](#state-owned-by-a-row)).

- **DATA-5.** A relation has an identifier that stays the same when its plan
  is upgraded, as [Lifecycle and migration](13-lifecycle-and-migration.md)
  decides. Creating an instance creates no relation and no table.
- **DATA-6.** A field has a permanent identifier within its relation. It is
  never reused for a different field. Inside one pattern's lineage, which
  covers storage, the wire, and a plan upgrade, a reader and a writer agree
  on a field by its identifier and never by its position or its name. Two
  patterns written apart have separate locks and so separate identifiers,
  and a binding between them matches fields once, as DATA-34 says.
- **DATA-68.** A record nested in a row, a tagged union, and an array of
  values are part of the row. None is a row, has an identity, or can be
  referred to apart from its row. A nested field has a permanent field
  identifier of its own, assigned when the pattern is compiled as DATA-6
  says, where it declares a policy of its own or a view selects or orders
  on it, and its path, such as `address.street`, names it in the lock. A
  nested record none of whose fields does either is one field.
- **DATA-56.** Creating a row always creates a new row. No operation creates
  a row at an identifier a caller chooses, so a create cannot replace a row
  that exists. Creating and updating are separate operations, and an update
  names a row the handler read or was given.
- **DATA-57.** Only the issuer of a statement may change it. The issuer
  may remove it. The owner of the space that holds it may also remove it
  if the pattern declares that the owner may do so. Two issuers who state
  the same thing about the same entities never share a row, whatever the
  statement's fields hold.
- **DATA-58.** The system derives the identifiers of relations and fields
  from the row types. An author writes none. The role a column has, such as
  owner, issuer, or the reference a statement is about, is declared by its
  type and recorded in the plan. The engine finds no column by a literal
  name.
- **DATA-59.** A relation that can be computed from stored rows, such as the
  list of mentions in a text or the rows that refer to an entity, is a
  derived collection that the engine keeps current
  ([Queries, views, and rules](07-queries-views-and-rules.md)). An author
  does not store and maintain a copy of it.

### References

A _reference_ is a value that names something. There are seven kinds:

| Kind | Names | Written by an author as |
| --- | --- | --- |
| Row | One row | A value of a row type |
| Field | One field of one row | A field passed to something that writes it |
| Collection | One stored or derived collection | An array of rows passed as an input |
| Output | One exported output of one instance | The result of applying a pattern |
| Query | An exported view that takes parameters, with the values it captured | A function from parameters to rows, passed as an input |
| Pattern | A pattern, with the inputs bound so far | A pattern's name, or the result of `bind` |
| Verb | One verb of one instance, or one handler with its state bound | A handler applied to its state, or a verb of an instance, passed as an input |

- **DATA-8.** A reference cannot be made from a string, a number, or a hash.
  The function representation has no operation that produces one from data,
  and the plan verifier checks that every reference a function uses came from
  an input, a row it read, or a row it created.
- **DATA-9.** A natural key, such as an order number a person can type,
  becomes a reference only by a lookup in a relation that someone owns and
  the reader may read. The result carries that relation's label.
- **DATA-10.** A reference designates and grants nothing (D6). Reading
  through it is decided by the reader's access and clearance when the read
  happens. Writing through it is decided as
  [Labels and policy](08-labels-and-policy.md#writes-through-a-reference)
  describes.
- **DATA-11.** Authority is evaluated at each dereference against current
  policy. A reference that was obtained while access existed gives nothing
  after the access is revoked.
- **DATA-12.** A reference carries the label of where it was obtained, in the
  link-carried component of whatever holds it. A reference chosen from a
  confidential collection is confidential as a choice even when its target is
  public: reading a public room through a reference taken from a private list
  of memberships reveals the membership.
- **DATA-13.** A reference may carry an integrity requirement that its
  passer stated, and it carries the integrity of its supplier. Both are part
  of the stored reference.
- **DATA-14.** Two references are equal when they name the same thing.
  Equality reads no row.
- **DATA-15.** A reference whose target was removed reads as absent. It does
  not fault, and it does not read as a row of defaults. An optional field
  that holds such a reference is `undefined`, in a view and in a handler
  that runs on the server. A field that is not optional has no absent
  value, so what a view reads through it is unavailable in that place
  (VIEW-79). That place is a whole list where the filter or the order of
  the list reads through the field. A handler can test the result with
  `isUnavailable`. A handler that needs the value is refused (LANG-44).
  Everything that does not read through the reference
  keeps its value, and the reference can be replaced and the row that holds
  it removed. An event keeps the stored value and label of each field that it
  does not write, whether or not it could read the field.

  A browser cannot tell by itself which rows are gone. For the views that
  it evaluates, the server names the rows that optional references in the
  values of the page lead to and that this reader does not find, if the
  session understands `removed-rows` (CONN-5). A handler that reads and
  writes only `PerSession` fields sends nothing (CLIENT-52), so the server
  learns of a reference that it copied from the next event that carries
  it. Until then the tab still finds that reference. An event carries the
  reference that the tab holds, also while the page shows it as absent, so
  the server goes on naming the row. The rows of a `PerSession` list follow
  the same rules. The server learns of a row that a handler adds to such a
  list from the next event that carries the list.

  Nothing in a reference says which collection held a row that is gone, so
  a missing row can also be one that this reader may not know of. The field
  reads as absent only if the label of the reference covers the label of
  the collections of its type, since whoever reads the reference may then
  know of the row. For a reference in a `PerSession` field, the clearance
  of that session has to cover it instead. The field does not read as
  absent if a role decides who may read such a collection, because the row
  may have had other readers. Otherwise a read through the reference finds
  nothing in that one place, under the label of those collections. Either
  way, the outcome is the same for a row that exists and that this reader
  may not know of. The label of the row itself decides whether the reader
  may, together with the evidence that releases it. The list, the view and
  an event that does not read through the reference are not affected
  (VIEW-79). A search of a collection does not read through the reference.
  It has no match for a row that is gone, and as a read of the whole
  collection it fails while one of the rows is withheld (LABEL-39).
- **DATA-16.** A reference into another space names the space and the
  target. Reading through it follows
  [Across spaces and servers](12-across-spaces-and-servers.md).
  An identifier that another server sends does not say which space its row is
  in. Until such a reference names its space, the reader takes it as a row of
  the sender's space, and gives it a name derived from both. That name is no
  secret.

- **DATA-60.** A value that arrives from outside takes the data path. A
  connector's response and a client's argument never become a reference
  because of their shape.
- **DATA-61.** An event that names a row is decided by the dereference rule.
  A row the session's principal may not read gives the same refusal as an
  identifier that names nothing.
- **DATA-62.** The result of comparing two references carries the
  link-carried labels of both.
- **DATA-63.** Two instances bound to the same field reference read the same
  field and, where each write is admitted, write the same field. A reference
  kept from before a write reads the value after it.

A host can turn an address a person supplies, such as one in a URL, into a
reference for that person's session. That reference carries the integrity of
a value the person typed, and nothing else changes: the dereference is still
decided by the person's access.

### Identity

- **DATA-17.** An identifier is 32 opaque bytes. The core mints it as a
  keyed hash, under a secret that belongs to the space, of a _cause_:

  | What is created | Cause |
  | --- | --- |
  | A row a handler creates | The event's ingress identifier, the allocation site, and the ordinal of this allocation at that site within the event |
  | An instance or a handle for a captured verb | The same, for the site that applies the pattern |
  | A row of state owned by a row or an instance | The owner's identifier, the site, and for user and session scope the partition's key |
  | An occurrence in a collection | The collection, the event's ingress identifier, and the ordinal |
  | An element of a derived collection | The site, and what DATA-41 gives for the operator: the input row's identifier, the pair's identifiers, the grouping value, the distinct value, or a row's identifier with a sub-key |

  A row, instance, captured verb handle, or occurrence that a handler creates
  has an identifier that begins with the time of its event
  ([SERVER-16](11-server-host.md#sessions)). The first 5 bytes
  are that time in whole seconds, with the most significant byte first. A
  time before 1970 counts as zero, and a time that needs more than 5 bytes as
  the largest that fits. The other 27 are the first 27 bytes of the keyed
  hash of the time and the cause. The store keeps the rows of a relation
  in the order of their identifiers, so the rows of new events go to one
  place in it, however many rows the relation holds. Every other identifier
  is the whole hash.

- **DATA-18.** The same event, run again with the same version of the
  identity recipe (DATA-20), mints the same identifiers.
  Two different events never mint the same identifier, whether or not the
  process restarted between them. This rests on the ingress identifier that
  [Store and commit](06-store-and-commit.md#events) assigns durably. An event
  that the store holds keeps its time, too. An event that is admitted again
  because nothing of it was committed can have a later time, and then the
  identifiers that begin with it differ from those of the lost run, which
  nobody was given.
- **DATA-19.** An identifier cannot be guessed by someone who cannot read
  the row, because the secret is not readable by patterns or clients and at
  least 27 bytes depend on it. Whoever holds the identifier of a row that a
  handler created can tell the second in which its event was admitted, even
  if the row itself is refused to them. The identifier tells nothing about
  the ingress identifier, from which the holder could count the events of
  other principals ([CALL-13](20-invocation-and-outcomes.md#the-states-of-an-event)).
  When identifiers break a tie in a list (CORE-91) and both carry different
  event seconds, the order reveals which event was admitted earlier, even
  if the fields do not say when. An explicit comparator preserves input
  order on ties.
- **DATA-20.** There is one recipe: one hash function, one canonical byte
  encoding of each cause, one length, and one text encoding. The hashed
  message begins with its version. Version 1 is a cause alone, and version 2
  is a time and a cause. Test vectors for both are shared by the native build
  and the WebAssembly build, and both produce the same bytes.
- **DATA-21.** The text form of an identifier names the version of the text
  form, which holds the 32 bytes in hexadecimal. It does not name the version
  of the hashed message, so an address that was given out stays valid when
  new rows get identifiers by another version. No identifier of the Cell
  runtime is accepted or kept
  ([LIFE-31](13-lifecycle-and-migration.md#the-transition)). Nothing hashes
  a message of another form under an existing message version.
- **DATA-22.** Choosing a hash function and choosing what counts as the same
  entity are separate decisions. The cause table decides the second.

- **DATA-64.** An identifier minted at one site does not depend on
  allocations at other sites. Adding or removing an allocation elsewhere in
  a handler leaves it unchanged.
- **DATA-65.** A removed row's identifier is never minted again. A row
  created later, with the same content or the same name, is a different row,
  and nothing that referred to the removed row comes to refer to it.
- **DATA-66.** No counter takes part in minting, so nothing that writes
  rows can leave one behind the identifiers already given out.

The proposed hash is HMAC-SHA-256, because the repository already pins
SHA-256 for content addressing. Whether a faster function is worth a second
dependency is an open question that a measurement of minting cost decides.

### Scopes

A relation is in one of three scopes, as
[scoped cell instances](../scoped-cell-instances.md) define them.

- **DATA-23.** A space-scope relation has one partition. A user-scope
  relation has one partition per user. A session-scope relation has one
  partition per session.
  A person's fields in the user scope read as their declared defaults, or as
  the values bound to their inputs (LIFE-11), until a handler of that person
  writes one of them (LANG-14). That holds for
  everyone who may read the instance, also for a person who is let in while
  the server holds the space open. Reading them stores nothing.
  A shared row can have fields in the user or the session scope. The row stores
  the declared default of such a field, or no value if there is none. A person
  or a session without a value of its own reads the default, whatever the row
  holds. If none is declared, an optional field is absent for them, and a
  required one is unavailable (VIEW-79). The compiler lists a notice for a
  required field without a default, except in a wished list, because its
  provider stores the rows. When an update gives a shared field such a scope,
  nobody reads its shared value any more. An assignment to such a field
  does not change the shared row, even if the field is a `Text`. An anchor in such a field does not move with the text (DATA-84).
  An input cannot be linked to such a field, because a link gives every reader
  one value. For the same reason, an update is refused if it gives such a scope
  to a linked field (LIFE-12). An instance that has such a link nevertheless
  reads the declared default through it. It stays closed if the field has no
  default, or if the type of the field requires evidence, which a default does
  not have. An update is also refused if it changes the scope of a field of a
  list that a handler passed to an instance it created, because that instance
  reads the list as its own pattern declares it. A read of the row by its
  address (READ-13) gives the principal of the session their own value of a
  field in the user scope, and the default of a field in the session scope. The
  value that a handler assigns to such a field, or gives it in a new row, is
  stored for the person or the session that the handler runs for. A field with
  `Presence` needs a declared default for this. The same holds for `undefined`,
  which removes the value of an optional field: what is stored then keeps the
  label of the assignment. A default that comes with a new row is not stored
  again, unless it has evidence that the shared row lacks. A handler that runs
  for no session cannot assign a session-scope field, or give it another value
  than the default in a new row. On a branch, this holds for fields in both
  scopes.
- **DATA-24.** Session-scope rows are held by the client and are not written
  to the server's durable store.
- **DATA-96.** A presence-scope relation has one partition per session, as a
  session-scope relation has, and each session's client holds its own. It
  differs in one thing: the server host relays each session's rows to the
  other sessions that read the room, and holds the latest of each in memory
  ([SERVER-58](11-server-host.md#presence)). No row of it is written to a
  store, a batch log, a history, a backup, or a branch, and none has a
  position or a version. An undo, a recovery, a restore, and a replay neither
  read nor change one.
- **DATA-25.** Each partition has its own sequence numbers, so the number of
  writes in one user's partition is not visible in another's.
- **DATA-26.** A scope is declared by a type on the field and is carried
  unchanged through storage, queries, and rendering. A draft typed per
  session stays in its session across two tabs of one user. A preference
  typed per user follows the user across sessions.
- **DATA-67.** A scope is storage and addressing only. It is not a
  confidentiality label, and a partition has no label. A value read from a
  user-scope or a session-scope field carries the label it was written
  with and the policy its field declares, and nothing for its partition.
  So a public value held in a session-scope field, such as a draft or a
  chosen tab, is written back to a space-scope field with no more label
  than it had. A value read from a confidential space-scope row and written
  into a user-scope or a session-scope field keeps its own label there, so
  a person who loses access to the row can no longer read the copy. A
  field that is to be private to its user or session declares a policy
  that says so. The sequence numbers of DATA-25 keep the count of one
  partition's writes out of another's and add no label to a value
  (LABEL-81).

### Collections

What an author writes as an array of rows is a _collection_.

- **DATA-27.** A stored collection is ordered and may hold the same row more
  than once. It is a membership relation: each _occurrence_ has its own
  identifier, an order key, and a reference to its row.
- **DATA-28.** The system mints order keys. Appending, inserting between two
  occurrences, and moving an occurrence each write one occurrence and change
  no other.
- **DATA-29.** Removing an occurrence removes that occurrence only. Whether
  the row it referred to is removed too is decided by ownership: a row that
  the collection's owner created and that nothing else refers to is removed
  with its last occurrence, and a row owned elsewhere is not.
- **DATA-30.** Where the compiler shows that every row of a type is created
  in exactly one collection and is never placed in another, the occurrence
  is stored in the row itself, and reading the collection is one scan. This
  is a storage choice that no reader can observe.
- **DATA-31.** State that a sub-pattern keeps for an element follows the
  occurrence through a reorder.

### Instances and bindings

An _instance_ is one use of a plan in a space. It is an entity with one row
that holds its plan's hash and its owner.

- **DATA-32.** Creating an instance writes its row, its bindings, and the
  rows of state its inputs supply. It compiles nothing and evaluates nothing.
  A list that a creating handler writes out for a collection input supplies
  the first rows of that collection. They belong to the new instance, and the
  creating event writes them in its own commit.
- **DATA-33.** Each input of an instance has one _binding_: a stored value,
  or a reference of one of the seven kinds. A binding is a row, and changing
  it is an event that is admitted like any other write.
- **DATA-34.** When a binding is made or changed, the core checks the
  source's exported shape against the shape the reader's plan states. A
  field is matched by its exported name, or by a former name that the
  source's lock records for it, and then by its type, by whether it may
  hold no value, and by whether a row-set read may skip withheld rows. An
  input or an export of a function type, such as a query or a verb, is
  matched by the types of its parameters and of its result. Where a
  binding is a reference to a field or to a list of rows, the scope of
  each field is compared too (DATA-26). A linked field has the scope of
  its row, because a link gives every reader one value (DATA-23). The
  fields of a list have the scopes that the reader's plan states. A
  source may export fields the reader does not ask for. An optional field
  and one whose type includes `undefined` read alike, and a reader that
  declares either also reads a field that always holds a value. The same holds
  for the fields of a record inside an exported value, at any depth. The
  reader receives the fields its type names and no others. The selection
  lowers no label. Each value keeps the confidentiality it has in the
  source, and a record made by selection does not count as a direct copy
  of the source's record. A key of a map and an element of a set have
  exactly the reader's type, because two of them that differ only in a
  dropped field would become one. A tuple and a tagged union have exactly
  the reader's type too. The cases of a tagged union are compared in the
  order the source declares them. A plan does not state their tags, so the
  check does not find a source that renames a tag, or that reorders cases
  whose fields have the same types. Where only one case of a union
  holds records, as in a record or `null`, their fields are matched by
  name. A type that the reader stores as rows is a reference to a row, also
  in the interface that the reader states. A source of the same lineage
  fits it with references to rows of that relation, and with records that a
  view made from such rows without a change to a field (PLAN-102). The
  reader gets a reference to each row, with the label of the record or
  reference that the source gave. If the reader holds the row itself, as in
  a list that it lent to the source, the reference is one to that row, and a
  write through it is decided as any other write. Otherwise the reader gets
  the row's fields with it, each with its own label, and a write through the
  reference is refused. A record with a computed field, or with a field under
  the name of another, does not fit. No registry of field identifiers is
  shared between patterns. The binding stores the map from each of the
  reader's field identifiers to the source's, and from then on the two agree by identifier, so a rename
  that either lock records keeps the binding. A binding that fails the
  check is refused when it is made.
- **DATA-35.** A read through a binding whose source refuses, and a read
  through a binding that has no source, return a refusal to the reader. They
  never return an empty collection or a row of defaults.

### Root instances, home spaces, and wishes

A pattern in a shared space often needs something that belongs to the
person looking at it, such as the profile they act under, and something
the space itself provides, such as the list a new item is added to. It
names neither by a reference it was handed. It states a _wish_, and the
core reads the wish from a _root instance_.

- **DATA-89.** A space's _root instance_ is the instance of the root
  lineage that the space's genesis names (SPACE-2), which `~root`
  designates (ADDR-9). An owner makes it, once, with `instantiate`
  (LIFE-69). A space whose genesis names no root lineage, and a space
  whose root has not been made, has no root instance. The exports of a
  root instance are what its space _offers_.
- **DATA-90.** A person's _home space_ is the space whose identifier is
  the person's principal identifier (SPACE-1). It is therefore found
  from the principal alone, and no session can present another space as
  its home. The person creates it, as any space is created (SPACE-4),
  and a person who has created none has no home space.
- **DATA-91.** A _wish_ is an input that states a source, `space` or
  `home`, and the name of an export. Where the input has a binding
  (DATA-33), the wish does nothing. Where it has none, a read of the
  input is a read of that export of the root instance of the source
  space. For `space` that is the space the instance is in. For `home` it
  is the home space of the viewer in a view, and of the acting principal
  in a handler and in a rule (LABEL-24). On a session that is open as a
  profile, IDENT-24 says which home a wish reads. The read is a read through an
  output reference, and everything that holds for a reference holds for
  it: it grants nothing (DATA-10), it is decided at each read against
  current policy (DATA-11), and where the source is another space it is
  a read across spaces
  ([Across spaces and servers](12-across-spaces-and-servers.md)).
- **DATA-92.** A wish names one export and never searches. It finds no
  instance by a tag, a type, or a text. Choosing among several things,
  and making one where there is none, belong to the pattern that offers:
  it exports its choice as a value that may be empty, and it exports the
  view and the verbs that change the choice. A wisher that wants the
  person to choose wishes for that view and places it (LANG-84). The view
  is the offering instance's own, so its handlers run under its plan and
  write its space.
- **DATA-93.** A wish writes no binding and stores nothing in either
  space. The match between the fields the wisher's plan asks for and the
  fields the root's plan exports (DATA-34) is a function of the two
  plans, computed once for each pair of plan hashes. A wish for a list
  matches the records of the list by the names of their fields, as DATA-34
  says, whether the root exports the list as one value or as a view with a
  row for each item. Any other wish takes the whole value of a field, so a
  record inside it has exactly the wisher's type. Where the value is an
  instance reference, the root and the wisher can name different interfaces.
  The reader checks each member it uses against the instance that the
  reference names (DATA-95, [XSPACE-37](12-across-spaces-and-servers.md#contracts-at-binding)).
  Where the source space does not exist, has no root instance, or exports
  no such name, the space offers nothing: the input reads as `undefined`
  if its type includes that, and is unavailable otherwise. Where the
  export fails the match, the input is unavailable with the reason error,
  and where the reader may not read the offer, with the reason refused
  (VIEW-79, VIEW-83). In a view neither reads as `undefined`, whatever the
  input's type. A handler, an effect, and a rule go on without an offer that the
  reader may not read: there the input is `undefined` if its type includes
  that. An offer without the integrity that the wish requires reads as
  `undefined` in a view and in a query if the input's type includes that, and
  refuses an event whose handler uses it. Such an `undefined`, and the reason
  that a guard reads, have the label of every value that the evaluation of the
  offer used and that the reader may read. So they cover what decided the
  answer. They do not have the label of a value that the reader may not read,
  also where that label joins several and the reader meets one of them. All of
  this ends when a commit changes the source, with nothing done by the wisher.
- **DATA-95.** What a root offers may be a reference to a row or an
  instance in another space, as a home offers a profile that is kept in
  a space of its own. A reference that a handler takes from a wished
  input and stores is a reference like any other. Each reader reads
  through it as that reader (XSPACE-4) and is given every field, some
  fields, or nothing, as the policy of the space it names decides. The
  wish gave the wisher the reference and gives no reader anything.
- **DATA-94.** A view that reads a wish depends on the source's root
  instance and on the export, as it depends on any row it reads. A
  person who changes what their home offers, such as which of their
  profiles is current, changes what each of their open views shows, in
  every space.

### State owned by a row

A sub-pattern applied to each row of a collection is one plan, and not one
instance per row (D8).

- **DATA-36.** The sub-pattern's state is one relation whose rows each name
  the row they belong to, in the scope the sub-pattern declares.
- **DATA-37.** A state row is written the first time a handler writes it. A
  state row that does not exist reads as the declared defaults. A collection
  whose rows have no local state stores nothing for them.
- **DATA-38.** The sub-pattern's handlers take the owning row as an argument
  the runtime supplies. An event names the verb and the owning row.
- **DATA-39.** The sub-pattern's derived values are columns of a join
  between the collection and the state relation, evaluated for the rows in
  the window.
- **DATA-40.** Removing the owning row removes its state, through the
  inverse index on the owner column.
- **DATA-41.** An element of a derived collection takes its identity from
  what it came from: the input row for a filter, a map, or a sort, the pair
  of rows for a join, the grouping value for a group, and the value for a
  distinct. A group's or a distinct's element therefore keeps its identity
  when a contributor arrives or leaves. An operator that gives several
  elements from one row, such as the mentions found in a note, gives each
  the row's identifier and a sub-key that the plan states and that is a
  pure function of the element. State an element owns is keyed by that
  identity and by the site that applies the sub-pattern.
- **DATA-42.** Where the compiler cannot trace an element to stored rows,
  the element has no stable identity, and applying a sub-pattern with state
  to it is a compile error.

A collection can hold instances of different patterns, as a Home holds
pieces.

- **DATA-43.** Such a collection holds references to instances. A reader
  states the interface it needs from each, and any plan that exports that
  interface can be a member, including one installed after the reader was
  written.
- **DATA-44.** A read of such a collection groups its references by plan and
  evaluates each plan once over its instances. Its work grows with the number
  of distinct plans and not with the number of rows. Where every member may
  be of a different plan, that is the number of rows, so a listing does not
  read members this way: it reads the collection's interface relation
  (VIEW-77, VIEW-78), and this grouped read is left for interface fields
  that relation does not hold.
- **DATA-71.** A member's plan is loaded on the server when an event is sent
  to the member, when a commit changes a relation of the member, or when a
  view mounts the member's own view, and not when the member is listed. A
  client is sent a member's plan when it mounts the member's own view
  (CLIENT-41), and not for a row the reader draws from interface fields
  with its own template.
- **DATA-45.** A reader's interface can state a minimum that every member
  provides, such as a stable reference, an order, and a text to show when no
  richer view is available. What that text reveals is bounded by the labels
  of the member's content.

- **DATA-69.** A plan joins a collection of instances when its first
  member is added. The core then checks the plan's exported shape against
  the interface the collection's type states, as DATA-34 checks a binding,
  and stores the field map for that plan with the `skip` permission the
  plan's schema declares. Members that permit `skip` and members that do
  not can be in one collection: under a read that asks for `skip`, a
  withheld row of the first kind is dropped and a withheld row of the
  second kind refuses the read (LABEL-40). A collection whose interface
  type states that its members permit `skip` refuses, at this check, a
  plan that does not. An add of a member whose plan fails the check
  is refused. Later members of the plan use the stored map. The reader's
  plan is not compiled again and does not change.
- **DATA-70.** Such a collection is read in two steps. Which members there
  are, and in what order, is a row-set read of the collection's
  occurrences, in the mode LABEL-39 to LABEL-41 give it. Each member's
  fields are then read through its reference, one member at a time. A
  member the viewer may not read gives a refusal for that member
  (DATA-35), which a view shows through the minimum of DATA-45 or as
  unavailable, and no other member is refused for it. An aggregate or an
  order over a field of the members reads every member, and is a row-set
  read of them.

A pattern reference lets a host make instances of a pattern it does not
name.

- **DATA-72.** A pattern reference holds the pattern it names, the hash of
  the plan it was made from, the space that holds that plan, which is the
  reference's _home_, a map from each bound input to its value or
  reference, and, for each bound reference, who bound it. Two references
  with the same content are equal (DATA-14), and a space interns the ones
  it stores as rows of a relation the system keeps, so a field holds a
  row's identifier. Storing a pattern reference in another space, or
  passing it there, copies no plan: the value says where the plan is. A
  space that makes an instance from the reference, or applies it per row,
  reads the plan from the home by its hash, checks it against the hash,
  verifies it, and installs it then (PLAN-19). It copies no bundle: the
  plan has no source record in that space (LIFE-58), and its source is
  requested from the home. While the home cannot be reached and the space
  lacks the plan, the instance cannot be made and a per-row application
  is unavailable (XSPACE-1, VIEW-79).
  Where a view cannot resolve a stored reference, its field has the reason
  error (VIEW-79), and the other fields of the row keep their values. A
  handler that reads the field is refused. Another one can write the other
  fields, and the reference stays with its label, or it can replace the
  reference.
- **DATA-73.** Binding gives the row for the old bindings and the new ones
  together. An input that is bound is refused a second binding, and an
  input the plan does not have is refused. Each bound value or reference
  is checked against the plan's input as DATA-34 checks a binding. Binding
  writes at most the interned row, makes no instance, and evaluates
  nothing.
- **DATA-74.** Making an instance from a pattern reference is DATA-32 with
  the bound inputs and the supplied ones as its bindings. It is refused
  when an input the plan requires is in neither. The first time a site
  applies a plan, the core checks the plan's inputs and exports against
  the interface the site states (PLAN-88), as DATA-34 checks a binding,
  and keeps the field map for that site and plan. Each instance has a new
  identifier, minted at the site that made it (DATA-17).
- **DATA-75.** A pattern reference grants nothing (D6). Making an instance
  is a write, admitted by the integrity of whoever acts against the
  requirements of the collection or the field that will hold it, like any
  create. A reference bound into a pattern reference carries no right
  either: a write through it by an instance made later is decided at that
  commit, with the integrity of whoever bound it counted as the supplier's
  (LABEL-46 to LABEL-48).
- **DATA-76.** A pattern reference carries the label of where it was
  obtained (DATA-12), joined with the labels of what is bound in it. Which
  plan an instance runs was chosen by that value, so the instance's
  existence carries the reference's label. The part of that label that
  comes from where the reference was found is released when a person's
  gesture installs the reference somewhere (LABEL-94). The labels of what
  is bound in it are not.
- **DATA-77.** A sub-pattern applied per row from a pattern reference
  (LANG-89) is DATA-36 with the plan taken from the row. Its state rows
  name the owning row, the site, and the pattern, so a row whose reference
  changes to another pattern starts that pattern's state from its defaults
  and finds its earlier state again if the reference changes back. The
  rows are evaluated grouped by plan, each plan once (DATA-44). A site
  outside a list is owned by the instance whose view applies it: its
  state rows name that instance, the site, and the pattern, and removing
  the instance removes them (DATA-80).
- **DATA-78.** All instances of a pattern in a space run one version of its
  plan (D20), the version that space holds. Instances of a pattern that the
  space's source no longer has keep the version that they ran (LIFE-56). A
  pattern reference whose hash names a later version than the space holds
  makes no instance there until the space is upgraded
  ([Lifecycle and migration](13-lifecycle-and-migration.md)). Where the
  lineage has a follow, the attempt is an occasion to look for that
  release
  ([FOLLOW-16](25-releases-and-following.md#learning-of-a-release)). A
  reference that names an earlier version makes an instance of the
  version the space holds. An upgrade can remove a pattern that a stored
  pattern reference names, or remove or change an input that it binds. The
  upgrade is not refused for that. The reference stays stored and equal to
  itself, but it makes no instance, and a site that applies it shows
  nothing. The other fields of the row that holds it, and the other rows,
  are not affected.

- **DATA-79.** A verb reference names a verb of an instance, or a handler
  with its state bound. It holds the instance, the handler, and a
  reference or a value for each field of the handler's state that the
  handler's plan leaves open (PLAN-98). It is stored only in a binding
  (DATA-33), and the values it holds keep their labels there. It can be
  bound as an input of an instance and of a pattern reference, as a
  `publish` that a host hands to a kind it does not name. Calling it in
  a handler sends its event (CORE-102), and binding it to an event
  attribute sends the gesture's event to it (LANG-56). It grants nothing:
  the event it sends is admitted or refused like any other.
- **DATA-80.** An instance is removed as a row is. A handler removes it
  through a reference to it, admitted as DATA-55 says against the
  instance's owner, and its state rows and bindings go with it (DATA-53).
  An instance that a handler made and placed only in a collection its
  maker owns is removed with its last occurrence there (DATA-29).

### Where a value comes from

A reader states the shape it wants and nothing about where the values are
kept (D7). A field of that shape may be stored in the row, computed by the
pattern that owns it, or kept somewhere else and referred to.

- **DATA-46.** For every column, the engine knows which of these holds before
  it reads any row of the column. It learns it in one of four ways:

  | Indirection | When it is known | Work at a read |
  | --- | --- | --- |
  | A pattern returns a record built from its inputs, its stored fields, and its derived values | When the pattern is compiled. The output is a view whose columns each have a stated source. | None. The reader's query is merged with the view's definition. |
  | An input is wired to another instance's output, by the pattern that creates the instance or by a person who links the two | When the binding is made. There is one binding per input per instance. | One lookup per instance, kept with the instance |
  | A field holds a reference that a handler wrote | From the owner's types. The column is a reference column and names its target relation. | One batched index lookup per hop, for all rows in the window |
  | One row's stored field is redirected after the fact | From the _override relation_ | Nothing for a column with no override. One more lookup per window for a column with one. |

- **DATA-47.** The override relation is sparse: one row per redirected field
  of one row, holding the row, the field, and the source. Each column has a
  mark that says whether any override exists for it.
- **DATA-48.** A reader's plan declares no field as possibly redirected.
  When the plan is bound to a source, the engine builds the query from the
  reader's shape and the source's columns, and a column with no redirect is
  read as a plain column.
- **DATA-49.** The first override on a column sets its mark, replans the
  queries bound to the column, and rebuilds the views maintained over it,
  once. Removing the last override clears the mark.
- **DATA-50.** A reference can sit only where a type says one may. A value
  kept as opaque holds none, and no query selects on its content.
- **DATA-51.** The number of hops a read takes is fixed by the reader's
  shape and is stated in the reader's plan. A recursive shape, such as a
  thread of replies, is read level by level with one batched lookup per
  level, and stops at rows it has already visited.
- **DATA-52.** A query that takes parameters is evaluated where its rows
  are. The reader's call is merged into the reader's own query, and the
  parameters and the fields the reader asked for go to the source with it, so
  the source's indexes serve it. Two providers that store their rows
  differently satisfy the same input.

### Shared text

A field that several people edit at once is a _text field_. It reads as a
string. What differs is how it is written: by edits that the core
integrates in order, so that two people typing at once both keep what
they typed.

- **DATA-81.** A field typed `Text` holds a string and a version, which starts
  at zero and grows by one with each committed edit. Every read of it, in a
  derived value, a query, a text index, and a handler, gives the string, and
  `text.version` reads the version as a number. Offsets into it count UTF-16
  code units, as an index into a JavaScript string does.
- **DATA-82.** An _edit_ is a list of changes, each a range of the text
  and the text that replaces it (expressed as a left-to-right sequence of
  surviving `(coord_start, text)` slices and zero-width deleted
  `(coord_start, len)` tombstones in the action's immutable per-action
  UTF-16 creation-coordinate space, together with an optional
  provisional-span anchor `(span_token, coord, side)` where `side` is
  `Before` or `After` when formed against an active speculative overlay,
  [STORE-88](06-store-and-commit.md#positions),
  [CLIENT-114](09-client-and-rendering.md#signed-interactions-and-burst-overlays)),
  stated against one version of the field.
  An edit is an event's write like any other and is committed at the
  event's position. An edit stated against an earlier version is mapped
  through the edits committed since, and then applied: insertions that map
  to the same offset partition into connected _anchor groups_ linked by
  `anchor.span_token -> span_token` references. Independent anchor groups at
  one offset are ordered as contiguous units by the earliest commit position
  among the committed members of each group (even when an anchored child
  commits before its target `span_token` does). Within an anchor group, each
  anchored insertion attaches at `(coord, side)` of its target `span_token`'s
  left-to-right slice and tombstone sequence (`Before` immediately preceding
  code unit `coord`, `After` immediately following code unit `coord`, or at
  the collapsed tombstone position if `coord` was deleted later in that
  burst, keeping relative commit order among siblings attached to the same
  `(span_token, coord, side)` and among provisional roots before their
  target `span_token` commits; when that target `span_token` later commits
  after one or more orphan children attached to it, the commit's `DATA-82`
  change set inserts the parent slices around any single or already-ordered
  children and records a slice relocation `(old_child_start, new_child_start,
  len)` for any out-of-order child slice so unconfirmed editor edits inside
  that slice translate by `new_child_start - old_child_start` rather than
  collapsing), and a change inside text
  that another edit deleted becomes an insertion where the deletion began.
  The mapping is a function of the committed edits (including their
  `span_token` slices, tombstones, anchors, and commit positions) alone, is
  written in this specification's terms and tested against CodeMirror's
  change sets for unanchored edits, and is the same in both builds. An edit
  is refused as stale only when the store no longer holds the edits since
  its version (STORE-79).
- **DATA-83.** A handler edits a text field with `applyChanges`, stated
  against the text it read. A handler runs at one position, so its edit
  has nothing to be mapped through. An assignment to a text field is the
  edit that replaces the whole text. Each edit is attributed to the acting
  principal of its event, so who changed what is known from the batch log
  and is not something a client reports.
- **DATA-84.** An _anchor_ is a value that names a text field of a row, an
  offset in it, and a side. It is stored in a field typed `Anchor`, in any
  row. In the transaction that commits an edit, the core moves every
  anchor of that field through the edit, except one in a scoped field of a
  shared row (DATA-23): text inserted before an anchor
  moves it, text inserted at an anchor goes on the anchor's side, an anchor
  inside an already-committed orphan child slice that relocates when its
  parent `span_token` commits (DATA-82) translates by that child slice's
  offset delta (`new_child_start - old_child_start`) rather than collapsing,
  and an anchor inside deleted text moves to where the deletion began. A
  _range_ is
  two anchors, the first with its side after and the second before, so
  text typed at the start of a range is inside it and text typed at its
  end is outside.
- **DATA-85.** A handler makes an anchor from an offset and the version
  the offset was read at, which a selection in an editor carries. The core
  maps the offset through the edits committed since that version, as it
  maps an edit. A handler never compares text to find out whether a
  selection is still where it was. A handler that found the offset itself,
  in the text it read in its own event, gives no version: the offset is
  stated against that text, as its edit is (DATA-83), and has nothing to
  be mapped through.
- **DATA-88.** A field typed `Text` that a pattern exports, through an
  output or an interface, reaches its reader as a text field: the reader
  reads its string and its version, and makes anchors and ranges on it,
  which the core moves (DATA-84) wherever they are stored. Such an export
  is matched (DATA-34, DATA-69) only by a stored text field or by a
  binding to one. A computed string has no edits to move an anchor
  through, so it does not match, and the binding or the member is refused
  when it is made. The reader edits the text only where the export is
  typed `Writable<Text>`, and each such edit is admitted at commit like any
  write through a reference. The interface relation holds the string, as
  it holds any field (VIEW-85).
- **DATA-86.** The anchors of a text field are found through an index the
  system keeps by the field they name, and the work of an edit is in
  proportion to the anchors at or after its first change. An anchor is
  removed with the row that holds it. An anchor whose text field's row was
  removed reads as absent (DATA-15).
- **DATA-87.** A comment, a highlight, and a bookmark are ordinary rows
  that hold a range. A view reads a range's two offsets as numbers, and
  they are values derived from the anchor, so a view that shows them
  changes when an edit moves them.

### Removal

Deleting a row writes its membership and its fields. The requirements of
each apply together (LANG-44, LABEL-47, LABEL-103).

- **DATA-53.** Removing a row removes the rows that it owns: its state rows
  and the occurrences of collections it owns. It removes no row owned
  elsewhere.
- **DATA-54.** A statement about a removed entity stays until its issuer
  removes it. A query that joins it to the entity finds no match.
- **DATA-55.** Removal is a write. It is admitted by the same integrity
  check as a change to the row's fields, and its prior values are in the
  batch log.

## Failure modes this design rules out

| Failure | Prevented by | Found by | Evidence |
| --- | --- | --- | --- |
| The identity of an event comes from a counter in memory. After a restart a new action gets the identifier of an earlier one and replaces its row. | DATA-17, DATA-18 | T-DATA-2 | B-076, A-105 |
| Several constructions mint identifiers under one version tag: different hash functions, digest lengths, and text encodings | DATA-20, DATA-21 | T-DATA-1 | B-077 |
| An identifier depends on a global ordinal, so an unrelated allocation changes it, duplicates in a list share one, and a keyed reorder moves state | DATA-17, DATA-22, DATA-27, DATA-31, DATA-64 | T-DATA-6, T-DATA-15 | B-078 |
| A row's identity is a string that a pattern builds or a client supplies. Two spellings of one key disagree, and a caller names another row's key. | DATA-1, DATA-8, DATA-9, DATA-56 | T-DATA-3, T-DATA-19 | C-011, C-012, B-006, A-023 |
| A create handler given an existing identifier, or a seed that derives one, replaces the existing row and makes the caller its owner | DATA-1, DATA-56 | T-DATA-19 | B-015, B-016 |
| A statement's key omits its issuer, so a second issuer replaces the first one's statement, or one sender replaces another's row | DATA-2, DATA-57 | T-DATA-19 | B-017, B-018 |
| Lists and identities are passed to handlers as strings joined by a separator | DATA-8, DATA-27 | T-DATA-3, T-DATA-6 | B-004, C-005 |
| Authors assign numeric identifiers to relations by hand | DATA-5, DATA-58 | T-DATA-10 | C-010 |
| A field is read by its position, or an unknown field is given a slot computed from its name | DATA-6, DATA-34 | T-DATA-10 | B-098, B-081, C-021, C-136 |
| The engine finds a statement's target by looking for a column with a certain name | DATA-58 | T-DATA-10 | C-140 |
| A refused read through a binding reaches the reader as success with no rows, and a missing source reads as an empty relation | DATA-35 | T-DATA-11 | B-096, B-097 |
| An outer join cannot tell that no row matched from a matched row whose field is empty, and presence tests confuse a missing value with zero or the empty string | DATA-7 | T-DATA-14 | B-099, B-003 |
| A remembered reference still reads after access is revoked, and a reference chosen from a private list carries no label of the list | DATA-11, DATA-12 | T-DATA-4, T-DATA-5 | B-075, A-107 |
| Holding a reference is treated as permission, so a handler that copies one to a caller, or a view that lists references, gives access | DATA-10, DATA-11 | T-DATA-4 | B-021, B-022 |
| A bare identifier is enough to list every statement about an entity | DATA-4, DATA-8, DATA-61 | T-DATA-3 | C-093 |
| A lookup tells a hidden row from a missing one, and a clearance decision uses labels carried in an object the caller holds | DATA-61 | T-DATA-3 | C-096 |
| A stored value that has the shape of a reference is imported as a real one and gains its authority | DATA-8, DATA-60 | T-DATA-16 | B-139, A-110 |
| A sub-pattern applied per row cannot have its own state, so the state is kept in the parent's relations under keys the author builds | DATA-36 to DATA-42 | T-DATA-7, T-DATA-8 | C-004, A-033 |
| Scope is a property of which relation a row is in, is not carried from the type to storage and rendering, and a per-user value that its policy keeps private is copied into a shared relation | DATA-23 to DATA-26, DATA-67 | T-DATA-13, T-DATA-21 | C-013, B-134, B-023 |
| A row that refers to a removed row persists, and reattaches when a new row is created under the old key | DATA-15, DATA-53, DATA-54, DATA-65 | T-DATA-20 | B-024, B-025 |
| A hand-maintained index of derived rows goes stale when its source is edited | DATA-3, DATA-59 | T-DATA-20 | B-026 |
| Two children cannot be given the same writable field | DATA-33, DATA-63 | T-DATA-17 | B-132 |
| A collection loses what callers observe: duplicates, order, the identity of a moved item, a removed target, a target the reader may no longer read | DATA-15, DATA-27 to DATA-31 | T-DATA-6 | B-133 |
| Appending to a collection rewrites its parent | DATA-28 | T-DATA-6 | A-032 |
| A reader has to restate a provider's columns to read from it | DATA-34, DATA-43, DATA-48 | T-DATA-9, T-DATA-10 | C-016 |
| A pattern cannot be given a query that captures a provider's data and takes the remaining parameters, and a source is fetched whole on every read | DATA-52 | T-DATA-18 | B-010, B-101, C-134 |
| A row type invented after a reader shipped has no place in the reader's list | DATA-43 to DATA-45 | T-DATA-12 | B-011 |
| An importer leaves an allocator behind the identifiers it imported, so the next row reuses one | DATA-66. There is no importer ([LIFE-27](13-lifecycle-and-migration.md#the-transition)). | T-DATA-1, T-DATA-2 | B-138 |
| A member adds a private row to a shared relation and makes every strict read of it fail | DATA-4 | T-LABEL-13 | A-052 |
| A decoder at the executor's boundary changes the bytes of a string that is used as a key | DATA-1. No string is an identity, so a changed string cannot select another row. | The two-builds test in [Verification](14-verification.md) | C-058 |
| A binding between two patterns written apart is matched by field identifier, which only a registry shared by every author could make equal | DATA-6, DATA-34 | T-DATA-9 | D-016 |
| An element of a group or a distinct changes identity when a contributor arrives, and two elements made from one row collide | DATA-41 | T-DATA-8 | D-026 |

## Tests

- **T-DATA-1. Identity vectors.** The native build and the WebAssembly
  build mint the shared vectors' identifiers byte for byte.
- **T-DATA-2. A retry and a new action.** An event delivered twice yields
  one row. Two events with the same content yield two rows. Both hold after
  the database is closed and reopened between the two deliveries.
- **T-DATA-3. No forged reference.** A generated plan that builds a
  reference from a string, a number, or bytes is rejected by the verifier.
  A client that submits an event naming a row its principal may not read
  gets the same refusal as for an identifier that names nothing.
- **T-DATA-4. Dereference after revocation.** A reference obtained while a
  principal had access returns a refusal after the access is revoked, in a
  handler, in a view, and through a binding.
- **T-DATA-5. Choice from a confidential collection.** A value read through
  a reference taken from a confidential list carries the list's label, with
  a public target.
- **T-DATA-6. Collections.** Duplicates, an insert between two occurrences,
  a move, and a removal each write one occurrence. State owned by an
  occurrence follows it through a move. Removing one of two occurrences of a
  row leaves the row. An occurrence whose row was removed reads as absent,
  and one whose row the reader may no longer read reads as a refusal.
- **T-DATA-7. Row-owned state.** A card sub-pattern with per-user state over
  a stored list of 10,000 rows: no state row exists before the first write,
  state follows its row through a reorder, and removing the row removes its
  state.
- **T-DATA-8. State on a derived collection.** The same card over a sorted
  and sliced derived list: state follows the element when the order changes
  and when the element leaves and re-enters the window.
- **T-DATA-9. One reader, four sources.** One unchanged reader is bound in
  turn to a stored column, a computed column, a column bound to another
  instance's output, and a column with one row overridden. It returns the
  same shape each time. The rows read are counted for each, and the stored
  column's count is unchanged by the existence of overrides on other
  columns.
- **T-DATA-10. Binding checks.** A source with a missing field, a reordered
  field list, a field of another type, and an incompatible skip policy: the
  first three are judged by field identifier, and each incompatible binding
  is refused when it is made. A record inside an exported value gains a
  field that sorts before the others, and a reader bound before the change
  reads the same values after it, and again after the source takes the field
  back. The same holds for an optional record that the source computes, both
  when it is present and when it is absent.
- **T-DATA-11. Refusal is not empty.** A refused source, a missing binding,
  and a source that is empty are three different results at the reader.
- **T-DATA-12. Collections of instances.** A list of 500 instances of five
  plans is read with five plan evaluations. A plan installed after the reader
  appears in the list through the reader's minimum interface. A member
  whose plan's shape does not match the interface is refused when it is
  added to the collection (DATA-69). A separate list of rows can store
  references to instances that lack a required field. For those rows only
  the missing field is unavailable (XSPACE-37). A write to a relation of
  one member's plan changes the reader's
  view, and a window ordered by an interface field that the plans supply
  differently reads the window's rows and not every member. With one
  member the viewer may not read, that member shows as unavailable and the
  others are read. The reader writes a `Writable` field and sends a verb of
  the interface through a member of a plan it does not name. With 10,000
  members of 10,000 plans, a window ordered by an interface field loads
  and evaluates no member plan, on a maintained view and after a wake from
  disk, and a change to one member's title runs one member plan.
- **T-DATA-13. Scopes.** Two tabs of one user and a second user: a draft
  stays in its session, a preference follows its user across a reopen, and a
  shared change reaches both users.
  Several people who have written nothing open the page one after another,
  before and after a restart. Each sees the defaults, and no row is stored
  for them.
- **T-DATA-14. Presence and nullability.** Round-trip the three records
  in [Values and absence](#values-and-absence) through a plan, the
  wire, SQLite and replay. Check their keys, lookup results and lazy
  defaults. Check zero and false separately. Preserve the distinction
  through joins, grouping and identity derivation. An omitted update
  preserves a present null. Clearing the field removes it. A missing row
  stays distinct from a row missing the field. Reject missing required
  fields and nulls in nonnullable fields. Check that absent expressions
  add no record field or array element and that nulls survive both.
  Absent order keys sort last in both directions in indexed and
  recomputed results.
- **T-DATA-15. Sites are independent.** Adding an allocation at another site
  of a handler leaves the identifiers minted at the first site unchanged.
  Reordering a list keeps each element's identifier and state.
- **T-DATA-16. Outside values.** A connector's response and an event
  argument that each have the shape of a reference are stored as data.
  None can be dereferenced.
- **T-DATA-17. One field, two instances.** Two instances are bound to the
  same field reference. A write admitted through either is read through the
  other, and through a reference kept from before the write.
- **T-DATA-18. A query as an input.** Two providers that store their rows
  differently are bound in turn to one unchanged reader's query input. With
  two matching rows among 100 and among 10,000, two rows cross to the
  reader in both cases, counted at the source.
- **T-DATA-19. A create never replaces.** A create event replayed with every
  argument a client can supply yields a new row or a refusal, and no
  existing row changes. Two issuers who state the same thing hold two rows,
  and neither can change or remove the other's.
- **T-DATA-20. Removal.** An option is removed. Votes that referred to it
  read their reference as absent, and the list of votes, an open page and an
  event that reads a vote keep the rest, also after a restart. A vote can get
  another option, and it can be removed. A reader who may not know of the
  option reads the same through a vote before and after the removal. A new
  option with the same name has a new
  identifier, and no vote refers to it. A derived list of mentions changes
  when the text it is computed from is edited.
- **T-DATA-23. Shared text.** Three clients each make a generated sequence of
  edits to one text field, stated against versions that lag by a generated
  amount, and the events are committed in a generated order. The text after
  every commit equals what a reference implementation of CodeMirror's change
  sets gives for that order, in both builds, and every client that applies the
  delivered edits holds that text. Anchors and ranges placed before and during
  the sequence end where DATA-84 says: at the start of a deletion that covered
  them, inside for text typed at a range's start, and outside for text typed at
  its end. A text field read through an interface gives its reader anchors that
  move with the owner's edits, and a member that supplies a computed string for
  an exported `Text` is refused. An anchor a handler makes with no version is
  at the offset in the text that handler read. An anchor made from a selection
  at an old version is where the selected text is now. A handler's
  `applyChanges` in the same batch as a client's edit loses neither. An edit
  against a version older than the store holds is refused and changes nothing.
- **T-DATA-22. Pattern references.** A host whose plan names no card
  pattern is given a reference with one input bound. It stores it, a
  second instance reads it and stores it again, and each makes an instance
  from it: the two references are equal, the two instances are not, and
  each instance has its own state. Storing the reference in a second space
  copies no plan there, making an instance in that space installs the plan
  from the reference's home, and with the home unreachable the instance is
  not made. Binding a bound input, an input the plan
  lacks, and a value of the wrong shape are each refused, and so is making
  an instance with a required input missing. A principal who may read the
  reference and may not write the host's collection cannot make an
  instance. A write by an instance through a bound field reference is
  refused where the binder's integrity does not meet the field's
  requirement. A row's reference applied per row keeps state per row and
  per pattern, and 1,000 rows of 10 patterns are evaluated in 10 groups.
- **T-DATA-21. Scope and label.** A handler copies a public per-user
  preference into a space-scope field and is admitted, and a draft read
  from a session-scope field is written to a space-scope field with the
  label it was typed under. The same copy from a per-user field that
  declares a policy private to its user is refused. A value of a
  confidential space-scope row copied into a per-user field reads as a
  refusal to its holder once the holder loses access to the row.
- **T-DATA-24. Wishes.** Two people open one instance in a shared space.
  Its plan wishes, from `home`, for an export that each person's home
  offers. Each view shows that person's own value, and neither session
  receives a byte of the other's. One person changes what their home
  offers, and their open view changes with no reload while the other's
  does not. A third person's home has no root instance, and a fourth's
  root exports no such name: each reads an optional input as `undefined`
  and another one as unavailable. A fifth's exports it with another type:
  they read either input as unavailable, with a reason a guard tells apart
  from an empty offer, and still see the rest of the page. The third's
  becomes available when their home gets a root. The same plan applied
  with the input bound reads the binding and reads no home. A view that
  applies the plan with the input unbound, as an element, for each row, or
  inside another applied pattern, shows in that part what the plan shows on
  its own, and the part changes with the home. A wish from `space` reads the
  root of the instance's own space, and is unavailable until an owner makes
  that root. One home offers a reference to an instance in a third space,
  and a handler stores that reference in a shared row. A second person whom
  the third space lets read one field sees that field and a refusal for the
  others, and a person it lets read nothing sees a refusal, which a guard
  tells apart from an empty value. After the run, neither space holds a
  binding row for a wish. The suite runs with every space on one server and
  with the homes on a second server.

## Interfaces to other modules

- [Pattern language](02-pattern-language.md) declares row types, scopes,
  statements, and references by type.
- [Compiler and plan](03-compiler-and-plan.md) emits relations, sites, field
  identifiers, and the stated source of each output column.
- [Store and commit](06-store-and-commit.md) stores rows, occurrences,
  instances, bindings, and overrides, and assigns ingress identifiers.
- [Queries, views, and rules](07-queries-views-and-rules.md) evaluates
  reads through bindings and overrides and replans on a first override.
- [Labels and policy](08-labels-and-policy.md) decides every read and write
  this module describes.
- [Lifecycle and migration](13-lifecycle-and-migration.md) decides which
  relation and which state a site keeps across an upgrade.

## Open questions

- **Shared values other than text.** DATA-81 to DATA-87 cover one string.
  Rich text with marks, and a list that two people reorder at once, are
  not covered. Whether they are further codecs over the same edits, or
  rows and ranges over a text field, is not decided.
- **Many anchors on one text.** DATA-86 moves each anchor after an edit's
  first change. A text with thousands of anchors needs them kept by
  position in a structure that moves a suffix in one step. The default is
  the plain form, and the shared-note workload measures it.
- **Edits made while offline for long.** An edit against a version the
  store no longer holds is refused (STORE-79). What the person is offered
  then, beyond their text as a copy, is a product decision.
- **A home that goes away.** A pattern reference names one home. A space
  that has made an instance holds the plan itself, and a space that only
  stores the reference depends on the home. Whether a reference should
  name more than one space that holds the plan, and whether a receiving
  space may refuse to install a pattern it has not approved, is for
  [Across spaces and servers](12-across-spaces-and-servers.md).
- **Bound references that go stale.** A pattern reference can hold a
  reference to a row that is later removed. Making an instance from it
  gives an instance whose input reads as absent (DATA-15). That is the
  default. Whether making it should be refused is looked at again after
  the build.
- **An interface field stored twice.** A member that stores a field of the
  interface holds it in its own relation, and the interface relation holds a
  copy (VIEW-77). The default is to keep the copy, as M5.9 builds it. Whether
  such a field can live only in the interface relation, as a column the
  member's plan reads and writes there, is looked at if the copy's cost shows
  in M5.10's figures.
- **Many plans in one process.** A board with a plan per topic can touch
  thousands of plans over a day. Each space verifies a plan before its first
  use of it and keeps the verified plan by hash. In the whole process, the
  plans that no session or request uses are bounded by an estimate of their
  memory, about 16 times the stored bytes and 24 KiB for each plan. How many
  plans such a board uses at once, and so whether the bound of 256 MiB is
  enough for it, is not measured.
- **The hash function for minting.** HMAC-SHA-256 is proposed. A measurement
  of minting cost in the burst workload decides whether another function is
  needed.
- **How often existing patterns redirect a stored scalar** that their
  owner's types do not declare as a reference. The language survey counts
  it. If it is rare, the override relation may be left out of the first
  version.
- **The first override on a large relation** rebuilds the views maintained
  over that column. Whether that fits a write target is not measured.
- **When a row is removed with its last occurrence.** DATA-29 uses
  ownership. Whether authors expect that, or expect an explicit removal, is
  for the survey.
- **Session-scope state and the server.** A handler that reads session
  state runs on the client. Which handlers may read it, and what the server
  sees of the result, is decided with
  [Client and rendering](09-client-and-rendering.md).
