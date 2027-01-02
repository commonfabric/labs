# Pattern language

Module 02 of [the runtime](README.md). It says what an author
writes: how state, references, scope, and policy are declared, what a
handler, a derived value, and a view may contain, how one pattern uses
another, and which parts of JavaScript and TypeScript are in the language.
Review it with knowledge of the patterns in this repository and of
TypeScript's type system.

## Scope

This module defines the source language and its meaning as an author sees
it. How the compiler turns source into a plan, and every diagnostic it
reports, is in [Compiler and plan](03-compiler-and-plan.md). What a row, a
reference, a collection, and an instance are in the engine is in
[Data model](05-data-model.md). What a policy declaration decides is in
[Labels and policy](08-labels-and-policy.md). How a view reaches the screen
is in [Client and rendering](09-client-and-rendering.md), and how an effect
is carried out is in [Effects and agents](10-effects-and-agents.md).

Existing patterns are rewritten in this language (D2). The language is
therefore free to differ from the Cell pattern API, and it differs only where
one of the four rules below requires it.

## Design

### The four rules

- **LANG-1. Use what JavaScript and TypeScript already have** (D3). Types
  declare things. Code uses the standard library. A name is added to the
  language only where JavaScript has nothing for the job. The added names
  are a statement and its issuer, removing a row from a collection by
  identity, a field reference a recipient writes through, the scope and
  policy types, the functions that declare a pattern and a handler, the
  functions that state a pattern test
  ([LIFE-83](13-lifecycle-and-migration.md#pattern-tests)), and the search
  functions with their vector type.
- **LANG-2. The source means what it means as JavaScript.** A derived value
  is an ordinary expression over collections. Its value is what that
  expression gives when it is run as plain JavaScript over arrays of the
  rows the viewer may read. The engine may evaluate it another way, and
  every such way is an optimization that gives the same value. The
  language differs from JavaScript as follows. A strict row-set read
  (LANG-29) from which a contributor is withheld is a refusal, and not the
  value over the rows that remain. A comparison of two strings with `<`
  follows LANG-75 and not the order of UTF-16 code units. `JSON.parse` keeps
  only the fields its declared type names, and `JSON.stringify` writes
  fields in the order of their names (LANG-141). `Object.keys`,
  `Object.values` and `Object.entries` list the fields of the record's type
  that have a value, in that same order.
  Literal construction and `??` distinguish absence from `null` (LANG-96).
  Where a compound key is admitted, compare its
  [contents](05-data-model.md#value-equality-and-keys) independently
  of the JavaScript object that represents it.
- **LANG-3. The system mints identity** (D5). An author declares no key
  field and builds no key. A value that a person or a client can type is
  never an identity.
- **LANG-4. Every value has a static type** (D4). The compiler can lay out
  every value a function touches, so a function can later be compiled and
  not only interpreted.

A pattern's source is a module that the ordinary TypeScript compiler
type-checks against the authoring types in `base/pattern-language/`. That
is what an author's editor runs. The compiler has a type checker of its
own, which [Types and inference](#types-and-inference) defines and which
accepts a subset of what TypeScript accepts.

- **LANG-5.** The functions and expressions of a pattern's source run as plain
  JavaScript over arrays of rows. The value a JavaScript engine gives is the
  value this engine has to give, and the tests compare the two
  ([Verification](14-verification.md)).
- **LANG-6.** The language is specified by this module, with its standard
  library table and its list of exclusions, before any pattern is written
  against it. A construct is admitted on a general need that is stated here,
  and its tests include a pattern that is not one of the workloads.
- **LANG-7.** Nothing an author writes names machinery of the executor. An
  author sets no fuel limit, assigns no numeric identifier to a relation, a
  field, or a label class, and declares no storage partition or index.

### The bakery example

An invented example shows the shape. A bakery asks its tasters which flavors
to make. Each taster rates each flavor at most once, and rating a flavor the
same way twice withdraws the rating.

```tsx
// Shown for illustration only.
interface Flavor { name: string }
type Mark = "yes" | "maybe" | "no";

// A statement: the system records who issued each rating.
interface Rating extends Statement { flavor: Flavor; mark: Mark }

interface Input {
  title: string;
  flavors: PerSpace<Flavor[]>;
  ratings: PerSpace<Rating[]>;
}

const rate = handler<{ flavor: Flavor; mark: Mark }, { ratings: Rating[] }>(
  ({ flavor, mark }, { ratings }, { issuer }) => {
    const mine = ratings.find((r) =>
      r.issuer === issuer && r.flavor === flavor
    );
    if (mine === undefined) ratings.push({ flavor, mark });
    else if (mine.mark === mark) ratings.remove(mine);
    else mine.mark = mark;
  },
);

export default pattern((state: PatternState<Input>, { viewer }) => {
  const { title, flavors, ratings } = state;
  const tallies = flavors.map((flavor) => {
    const marks = ratings.filter((r) => r.flavor === flavor);
    return {
      flavor,
      yes: marks.filter((r) => r.mark === "yes").length,
      no: marks.filter((r) => r.mark === "no").length,
      mine: marks.find((r) => r.issuer === viewer),
    };
  });
  const leaders = tallies.toSorted((a, b) => b.yes - a.yes).slice(0, 50);

  return {
    rate: rate({ ratings }),
    [UI]: (
      <section>
        <h2>{title.trim()}</h2>
        <ol>
          {leaders.map((row) => <li>{row.flavor.name}: {row.yes}</li>)}
        </ol>
        {tallies.map((row) => (
          <FlavorCard {...row} onRate={rate({ ratings })} />
        ))}
      </section>
    ),
  };
});
```

`FlavorCard` is a sub-pattern applied to each flavor, and it may keep state
of its own. The cards are in the collection's order, so a card does not
move under a person's pointer when a vote changes the ranking. The ranked
list is separate and holds no control. Nothing in the example builds a key,
and
`r.flavor === flavor` compares two references. The names that are not
JavaScript or TypeScript are `Statement`, `issuer`, `remove`, `PerSpace`,
`handler`, `pattern`, `PatternState`, and `UI`. The spellings are
placeholders that [the language survey](#the-language-survey) settles.

### Declarations by type

State is declared by TypeScript types, and by nothing else.

- **LANG-8.** An interface declares a row type: a type whose values have
  an identity and are held by reference. An object type, written in place
  or named by a type alias, declares a record type: a value with no
  identity, held inside whatever holds it (DATA-68). Where a collection
  of a row type is declared, the compiler derives the relation, its
  fields, and their permanent identifiers from the interface. A row is
  made by adding a record to a collection (LANG-19). An object literal
  given where a row type is expected in any other position is a compile
  error that offers a type alias, so the type of an event, of a nested
  value, and of a helper's record parameter is an object type and not an
  interface. An interface also types an instance by what the instance
  exports (LANG-62), and a pattern's `Input` may be an interface or an
  object type (LANG-58). A handler declares its event and its state as
  type arguments, `handler<Event, State>(fn)`, and the function's
  parameters are not described a second time.
- **LANG-9.** A field's type is one of: `boolean`, `number`, `bigint`,
  `string`, a decimal, bytes, `Principal`, a `Vector` (SEARCH-6), a
  reference to an instance typed by an interface it exports (LANG-62), a
  pattern reference (LANG-86), a text field and an anchor (LANG-94), a
  blob reference (LANG-124), a literal union, a record of fields, an
  array of values, a tagged union of records, another row type, an array
  of a row type, or one of these wrapped in a scope, a default, or a
  policy type. The wrappers nest in one order, from the outside in: a
  wish (LANG-113), the scope type, `Writable`, the policy types, the
  default, and the field's own type. Each is optional, and a field has
  at most one scope and one default.
  Another order is a compile error that shows the field's type in this
  order. A row may hold nested records, tagged unions, and arrays of
  values, to any depth, as `address: { street, city }` in a person's
  row. They are stored in the row, and a nested field may declare a
  policy of its own (DATA-68, LABEL-90).
- **LANG-81.** A `Principal` value names a person or an agent. It supports
  `===`, `!==`, and use as the key of a lookup or a join, such as a join to
  a profile for a name to show. No expression reads its text, builds one
  from a string, or turns one into a string, so a record such as a
  membership holds who the member is without holding an identifier as text
  or a copy of a name. `String(p)`, a template literal that holds a
  principal, and a comparison of one with a string are compile errors. A
  view shows a principal's identifier, and takes one that a person types,
  through the two controls of CLIENT-91, and neither gives the pattern's
  code its text.
- **LANG-10.** A field typed as another row type is a reference to that row.
  A reference is obtained from an input, from a row the code read, or from a
  row the code created. No expression builds one from a string, a number, or
  a hash ([Data model](05-data-model.md#references)).
- **LANG-11.** A field typed as an array of a row type is a collection. A
  stored collection is ordered and may hold the same row more than once. The
  system keeps the order. An author stores no position and no sequence
  number to order by. A collection holds references. It holds rows of its
  own relation, each made by adding a record to it, and it holds rows and
  instances from elsewhere, each added by its reference (LANG-62). Both
  are written `X[]`: the language has no separate type for a collection
  of instances or for a reference to an instance, and the authoring
  module exports none. An interface that declares a `Verb` or a
  `Writable` field declares no relation, because no row holds either, so
  no record is added to a collection of it.
- **LANG-12.** A scope is a type wrapped around a field's type:
  `PerSpace<T>`, `PerUser<T>`, `PerSession<T>`, or `Presence<T>`
  (LANG-130). A field with no scope type is in the space scope. Scope is
  carried from the type through storage, queries, and rendering
  ([Data model](05-data-model.md#scopes)).
- **LANG-13.** A scope says where a value is stored and who addresses it.
  It is not a policy, and it adds no label to a value (DATA-67). A handler
  may read a draft from a session-scope field and write it to a space-scope
  field, and may copy a value of a space-scope row into a user-scope field
  as a bookmark or a per-row flag: in both, the value keeps the label it
  had. An author who wants a per-user or per-session field to be private
  declares a policy type on it, as on any field.
- **LANG-130.** `Presence<T>` is the fourth scope type. A field typed with it
  is a _presence field_. Each session has its own value of it, as with
  `PerSession`, and every session that may read the field is shown the values
  of the others for as long as they are connected (DATA-96). Nothing of it is
  stored and it has no history. It is for what people show each other while
  something is happening, such as a pointer or a drag, and it is used beside
  stored state: the drag is presence, and the drop is an event that writes the
  final position. `T` is a scalar, a literal union, or a record of those, and
  it may hold references to rows. It holds no collection, text field, blob
  reference, pattern reference, or vector. The field takes a default (LANG-14)
  and policy types as any field does. Its confidentiality decides who is
  shown its entries, and its integrity requirements decide whose entries
  are relayed (LABEL-106). A requirement that names a handler is never met,
  because an entry is written in a client and carries no handler's
  integrity, and it is a compile error (PLAN-80). It is a field of a
  pattern's state or of a row type, and each instance or row that owns it
  has one room. A presence field in the state of a sub-pattern applied to
  each row therefore has a room for each row (DATA-77). The spelling is a
  placeholder.
- **LANG-131.** A handler reads and writes its own session's value of a
  presence field as it does a `PerSession` field, and assigning `undefined`
  clears it. No expression writes the value of another session. An event
  attribute bound to the field's reference (LANG-56) sets it with no handler.
  A handler that writes only presence and session-scope fields runs in the
  client and sends no event (CLIENT-52), so a gesture that fires on every move
  of a pointer costs no transaction. A handler that also writes a stored field
  is an event like any other, and its presence write reaches the other
  sessions when the event commits (CLIENT-95). One handler therefore writes
  where an item was dropped and clears the drag, and nobody is shown the item
  at its earlier place between the two. A field with a default gives a session
  a value from the moment it reads the room, with no gesture, which is how a
  view shows who has it open.
- **LANG-132.** `present(field)` gives the entries of the field's room as a
  collection that a pattern reads and never writes. Each row has `principal`,
  the principal of the session that holds the entry, which the server states
  and no client supplies; `own`, which is `true` for the entry of the reader's
  own session; and `value`, of type `T`. A row's identity is the entry
  (CLIENT-94), so a list keyed by it keeps a row's state for as long as that
  session stays. One person with two tabs has two sessions and two entries
  with one `principal`, and a view that wants one mark for each person groups
  by `principal`. The reader's own entry holds the value its session last
  wrote and waits for no round trip. A view reads `present` in the stage that
  the client evaluates (CLIENT-55), where it joins it with stored rows, as a
  list of items joined with whoever drags each. A handler that writes only
  presence and session-scope fields reads it too. In a handler that writes a
  stored field, in a rule, and in an export it is a compile error: what
  another session shows reaches a stored write only as an argument of the
  event, which the view computes and the client supplies (LANG-112). For a
  reader who may not read the field it is unavailable as `refused`. The
  spelling is a placeholder.

  An invented example, in which the element names are invented too:

  ```text
  interface Pointer { fractionX?: number; fractionY?: number; dragging?: Item }

  interface BoardState {
    items: Item[];
    pointer: Presence<Pointer>;
  }

  const drop = handler<{ item: Item; x: number; y: number }, BoardState>(
    ({ item, x, y }, state) => {
      item.x = x;
      item.y = y;
      state.pointer = { fractionX: x, fractionY: y };
    },
  );

  <cf-board onPointerMove={state.pointer}>
    {present(state.pointer).map((entry) => (
      <cf-pointer x={entry.value.fractionX} y={entry.value.fractionY} />
    ))}
  </cf-board>
  ```

- **LANG-14.** A default is a type wrapped around a field's type,
  `Default<T, V>`. A row that was never written reads as its defaults.
  A child input that its page leaves out reads as the child's default. So
  does one for which the page's view passes an absent value, subject to the
  child's integrity requirement on the value that the page passes (LABEL-92).

  On an entry pattern or the root of a space made by `createSpace`,
  `Default<Row[], [{ title: "Dawn" }, { title: "Dusk" }]>`
  supplies starting rows for an ordinary per-space collection. Each row
  supplies the required fields. The collection and its columns have no
  policy or scope overrides. Columns have no defaults and hold strings,
  numbers, booleans, or string enums. The literal values are public plan
  data. A pattern declaring starting rows cannot be used as a child, even
  when its caller supplies the collection.
  The created rows follow the same labeling and visibility rules as rows
  supplied at creation.

  An explicit collection argument, including `[]`, replaces the starting
  rows. Otherwise creation stores them in declaration order in the same
  transaction as the instance. Equal rows have distinct identities.
  Removing the last row leaves an empty collection. Reopening the instance
  or installing a revision leaves the stored collection alone.
- **LANG-15.** A _statement_ is a row type that extends `Statement`. The
  system records the acting principal as the statement's `issuer` when a
  handler creates it. A handler does not set `issuer`, and only the issuer's
  events change or remove the statement. Two issuers who state the same
  thing hold two rows.
- **LANG-16.** A _field reference_ is an input typed `Writable<T>`. It names
  one field of one row. The recipient reads it with `get()` and writes it
  with `set(value)`. A pattern may pass a field it only reads itself, and
  whether a write through it is admitted is decided at commit
  ([Labels and policy](08-labels-and-policy.md#writes-through-a-reference)).
  Where whoever applies the pattern binds no reference to such an input,
  the field is the instance's own. It is stored in the scope its
  declaration gives, and the reference names it. The pattern reads it
  with `get()`, writes it with `set(value)`, and passes or returns the
  reference, which is how a pattern exports a field that a reader may
  write (LANG-85).
- **LANG-17.** A lookup of a missing row, a missing key, an index past
  the end or a search with no match produces absence. TypeScript reads
  this result as `undefined`. A field with the value `null` is present,
  just as a field holding zero, `false` or the empty string is present.
- **LANG-96.** [DATA-7](05-data-model.md#values-and-absence) defines
  `null` as the only storable empty value. Optionality and nullability
  are independent. A field declared `note?: string` may be absent. A
  field declared `note: string | null` must be present. A field declared
  `note?: string | null` permits both. In a field declaration,
  `T | undefined` means the field is optional. No stored type admits an
  `undefined` element. In a record or array literal an expression that
  produces absence contributes no entry. A search result of absence
  followed by `??` evaluates its fallback. A result of `null` keeps
  `null` and does not evaluate the fallback, even for decoded data. The
  type of `x ?? "a"` for `x?: string | null` is therefore
  `string | null`, where TypeScript gives `string`. The compiler reports
  the difference where a `string` is required. `note?.text` reads nothing
  from an absent `note` or from `null`, and gives absence in both cases.
- **LANG-97.** A decoder preserves a present JSON null where the declared
  type permits `null` and a missing key where the field is optional.
  It rejects either case where the declaration forbids it. An opaque
  value keeps its contents. Encoding a record omits absent fields.
- **LANG-98.** Two absent reads compare equal under `===`, as do two
  nulls. Absence and `null` compare unequal. Filters, joins, grouping
  and distinct keys preserve these distinctions independently of SQL
  comparison rules.
- **LANG-18.** `mine?.note` gives absence when `mine` is absent and when
  `note` holds no value. Where `note` holds `null`, the result is `null`
  (LANG-96). An author who has to tell a missing row from a missing value
  checks `mine` first, as in `mine === undefined ? "no row" : mine.note`.
- **LANG-19.** Creation requires every field without a default unless
  the field is optional. A missing field with a default takes the
  default. An explicit `null` never selects the default. An update
  leaves every omitted field unchanged. Direct assignment of
  `undefined` to an optional field clears it. This is a removal
  operation. In `Object.assign(row, patch)` the patch is a record,
  so an absent entry in its literal makes no change. Assigning `null`
  writes a present value wherever the type allows it.
- **LANG-20.** A natural key, such as an order number a person types,
  becomes a row by a lookup in a collection the code may read:
  `orders.find((o) => o.number === typed)`. The number is a field like any
  other, and uniqueness is kept by the handler that assigns it.
- **LANG-21.** A value from outside, such as a fetched document, is decoded
  against a declared type where it enters. An item of parsed JSON can have the
  type `unknown` until `decode` checks it (LANG-142). It holds no reference,
  and it is not stored, so no query selects on its content.
- **LANG-22.** A reference into another space is typed by the row type or
  the exported interface it refers to. The consumer does not restate the
  provider's fields. A pattern's module does not change the declarations of
  the authoring types.

### Policy in types

Policy is declared by types wrapped around a field's type, an input's type,
or a handler's event type. The types are the CFC authoring types that the
repository already defines in `base/api/cfc.ts`, with their existing
meanings: `Confidential`, `Integrity`, `RequiresIntegrity`,
`MaxConfidentiality`, `AuthoredByCurrentUser`, `AuthoredForCurrentUser`,
`RepresentsCurrentUser`, `AnyOf`, and the atom constructors. The compiled
field declarations support a subset of the authoring types. For example, the
compiler rejects `ExactCopy` and `Reclassified` on stored fields. This module
adds no policy semantics. What a declaration decides is the CFC
specification's, and how it is represented and enforced is in
[Labels and policy](08-labels-and-policy.md#policy-representation). The
three types that say who writes a field, `WriteAuthorizedBy`,
`TrustedActionWrite`, and `WritePolicyAnyOf`, are written as LANG-120 and
LANG-121 say, and what they decide is §8.15 of that specification.

One wrapper of a handler's event type is not a policy type. `AdmitsSender`
states that the verb admits a principal whose role is `sender`, and
[SHARE-22](23-sharing-and-invitations.md#sending-without-reading) defines it.

- **LANG-23.** A policy declaration is structured. An atom is an object with
  typed parameters, and a clause is a list of alternatives. No policy is
  given as a string or a list of strings.
- **LANG-25.** Authorship, the principal a row represents, and the
  principals authorized to write a field are three separate declarations. A
  tasting note written by one taster on behalf of another declares each.
- **LANG-26.** An integrity requirement names its atom with every parameter
  the atom has. A requirement on a prompt slot that binds a source, a role,
  a surface, and a value digest is written with all four.
- **LANG-27.** Every policy value resolves at compile time to a constant. A
  declaration given through a value the compiler cannot resolve, and a
  declaration the compiler cannot carry into the plan exactly, are compile
  errors. No policy type is treated as transparent. An exchange rule that
  requires `TransformedBy` compiles with a notice, because no server gives
  this evidence yet and the rule therefore never applies.
- **LANG-28.** A policy type has its meaning by its definition, resolved to
  its declaration. A local alias of a policy type means what the type it
  names means, and a pattern-local type with the same spelling as a policy
  type means nothing special.
- **LANG-29.** Whether a row-set read may drop rows the viewer may not read
  is declared on the row type, and the default is that it may not. A derived
  value that needs the dropped form says so where it reads.
- **LANG-30.** Authorization that policy types cannot state is ordinary
  handler code: a lookup, a comparison, and a `throw` before any write. The
  runtime has no list of named checks that grows with each application.
- **LANG-31.** Each policy type has a test for each value it can take, and
  the workload patterns use the restrictive defaults. A default that every
  surveyed pattern overrides is recorded by the survey as a finding against
  the default.
- **LANG-120.** Who writes a field is declared by type.
  `WriteAuthorizedBy<T, typeof h>` declares that the handler `h` writes
  the field and that no other code does (§8.15.1 of the CFC
  specification). On a field of a row type it governs that field in every
  row, including a write that deletes the row. On a collection it governs
  adding a row to it, removing one from it, and moving one in it. `WritePolicyAnyOf<T, [P, Q]>` lists several
  such policies over `unknown`, and a write is admitted when one of them
  admits it whole. A handler names itself in its own state's types
  through the written type of its `const` (LANG-102). An assignment by
  another handler is a compile error at the write (LANG-80). The commit
  checks writer authority for every write, including a removal, even
  when the plan did not come from the compiler (LABEL-103).
  A child drawn in a page can read such a field in its view and its handlers.
  When only handlers of the page may write it, the child changes it through
  a verb bound to one of them. For a separate instance that receives a list
  at creation, the owner's writer requirement is checked at commit (LABEL-47).
  When a handler creates a row and leaves out such a field, the row starts
  with the field's declared default. Nobody writes that value (§8.15.4), so
  it needs neither the named writer, nor the gesture of LANG-121, nor the
  principal that the field's `ownerPrincipal` names. It carries no evidence
  of them unless the event has all that the field declares. A value that the
  handler gives, equal to the default or not, needs all of them.
- **LANG-121.** `TrustedActionWrite<T, typeof h, "AddNote", "TastingRoom">`
  requires `h` and a verified gesture for the action `AddNote` on the
  surface `TastingRoom` (§8.15.9, CLIENT-65). The names are nonempty
  string literals chosen by the author. The required event integrity
  defaults to the surface name. `TrustedActionWriteWithIntegrity` takes
  a fifth argument, the ordered tuple of required certifications.
  `TrustedActionUiContract<T, "AddNote", "TastingRoom">` places the
  gesture condition on a field independently of its handler restrictions.
  `CommandByAction<T, typeof h, "Ask", "Bakery">` is a `TrustedActionWrite`
  whose press also gives a command: a text that the handler stores in this
  field can start an agent run that may change something (LABEL-129). It takes
  the same optional fifth argument. `T` is a text, or a list of rows with at
  least one text field. Every other `T` is a compile error, because a stored
  value has one label for everything in it (LABEL-90). Where a part of a prompt
  is a field that a reviewed control writes without this declaration, the
  compiler gives a notice. For a declared control without a typed payload, the
  compiler also gives a notice if the control's full text cannot be a command.
  A value listed in `discloses` can still be a command on its own (LABEL-129).
  A named review needs a single target. Use `TrustedActionWrite` to
  pair a collection row's field with a handler and its control.
  Under `WritePolicyAnyOf` each writer and its contract form one
  alternative. Even when two controls bind the same handler, evidence
  for one action cannot satisfy the other. An ordinary export call,
  delegated session, guest event, rule, effect response or event that
  another handler sends supplies no template gesture. The gesture
  establishes event integrity. The [confidentiality check](conformance-statement.md#reviewed-writes-and-confidentiality)
  still applies to the values the handler writes.
- **LANG-122.** The view independently declares the surface with
  `data-ui-pattern` and `data-ui-event-integrity` on the same element.
  The latter lists the required certification names in order, separated
  by spaces. The control declares `data-ui-action` and binds one
  reviewed event. Its nearest surface in the same template includes
  the control itself. These attributes take quoted literals. The
  compiler checks all three names against the writer's contract. Each
  template that directly binds a reviewed writer needs its own paired
  control. Another control may bind the same handler without the action
  attribute.
  Its event waits for server confirmation and supplies no gesture evidence.
  A reviewed control takes
  the attribute `discloses`, an array of view values, as
  `discloses={[state.title, member.name]}`. They are the action's
  disclosure set: what the person has to have seen for the gesture to
  mean what the surface says. Each disclosed value fills a hole of the
  same template that shows it, in the same item where the action sits in
  a list. Each argument of the binding (LANG-56) reads only the rows of
  the lists the element sits in, values of the disclosure set, where a
  row counts as disclosed when a field of it is, and the component's own
  event, which is what the person entered. The state the handler is
  applied to is bound by reference and is not an argument (LANG-111). A
  disclosed value with no hole, and an argument that reads anything
  else, are compile errors. An action with no `discloses` discloses
  nothing, and its arguments are then the rows of its lists and what the
  person entered. The rule on arguments is proposed, and is a row of
  [Rulings needed](08-labels-and-policy.md#rulings-needed).

An invented example: a tasting room where a note is added only by a
person's own gesture on the room's form.

```text
const addNote = handler<{ text: string }, Pick<RoomState, "notes">>(
  ({ text }, state, { issuer }) => {
    state.notes.push({ taster: issuer, text });
  },
);

interface RoomState {
  title: string;
  notes: TrustedActionWrite<Note[], typeof addNote, "AddNote", "TastingRoom">;
}

<section data-ui-pattern="TastingRoom" data-ui-event-integrity="TastingRoom">
  <h2>{state.title}</h2>
  <cf-submit-input
    data-ui-action="AddNote"
    discloses={[state.title]}
    onSubmit={addNote(state)}
  />
</section>
```

### Handlers

A handler is a function of an event, of its state, and of a context. It runs
inside one event and has run completely, or not at all, when the event
ends.

- **LANG-32.** The event is data that a client or a caller supplied. It
  proves nothing. A handler takes no identity, no time, no sequence number,
  and no statement of the caller's clearance from it.
- **LANG-33.** The context is supplied by the runtime: the acting principal
  (`issuer` in the example), the authenticated signing key (`sessionKey`,
  IDENT-4), the event's time coarsened to one second, a
  random source seeded once per event, and, for a sub-pattern applied per
  row, the owning row. A retry of an event sees the same context.
- **LANG-34.** Attribution to a principal comes from the context or from a
  row whose policy binds it to that principal. A profile named in an event
  is attributed only after the handler has found it among rows the acting
  principal represents.
- **LANG-35.** A handler body is ordinary code: records, arrays, optional
  values, tagged unions, `if`, `switch`, loops, destructuring, and calls to
  helper functions. The loops are `for ... of` over an array or a
  collection, `for (init; test; update)` with each part optional, `while`,
  and `do ... while`. `break` and `continue` act on the innermost loop, and
  `break` in a `switch` leaves the `switch`. The parts `init` and `update`
  of a `for` can hold several steps with a comma between them. An
  assignment, `i++` included, is a statement and not a value, so
  `a.at(i++)` is refused. It can be the whole body of an arrow function, as
  in `(_, s) => s.open = true`. A function without a declared result that
  ends with an assignment, with a call that changes stored data, with `set`
  of a `Map`, or with `add` of a `Set` gives no value, and a caller that uses
  its result is refused. This covers `return s.items.push(row)` in a handler,
  which does not answer with the length. `delete` of a `Map` or a `Set`, and
  a method of a local array such as `push`, give the value that JavaScript
  gives. A callback whose result is used, as in `map`, returns
  what JavaScript returns. A `switch` compares its value with `===` with
  each case in the order they are written, and `default` runs where none is
  equal. Cases without statements share those of the next case, and every
  other case but the last ends with `break`, `continue`, `return`, or
  `throw`. A helper function, and a function that a pattern function calls,
  has the same statements. A function that declares a result needs a
  `return` only where its end can be reached, as in TypeScript. What runs
  after a `break`, a `continue`, a `return`, the test of a loop, or a
  `switch` depends on the values that decided it (LANG-80). This covers the
  rest of the pass, the passes after it, and the statements after the loop.
  A handler returns a value in the same places. Its result has the joined type
  of all its ends, and an end without a value adds `undefined` to it. Such an
  end is `return;`, `return undefined`, the end of the body, or the call of a
  function that gives no value, as in `if (s.open) return close(s);`. A handler
  that gives a value elsewhere cannot return an assignment or a change itself.
  A parameter
  of a helper can be optional, as in `note?: string`, or have a default value,
  as in `width = 3`. A call can leave out the last arguments whose
  parameters have a `?` or a default value. A default value stands for `undefined` and
  not for `null`. It is computed at each call that leaves the argument out or
  passes `undefined`. It can use the parameters before it, and what it reads,
  writes and calls belongs to the function. A record can leave out the
  optional fields of the type that is read, as an argument, as an item of a
  list, as a result, and as one of the two values of `?:`, `??` or `||`. A
  value can also have fields that its type lacks. An argument keeps them, and
  so do a constant, the result of a function, and the values of `?:`, `??`,
  `||` and a list literal whose type is not declared. A spread and a rest
  pattern copy them. Where a declared type has no place for a field
  that the type of the value names, the compiler refuses the record. In a
  spread, or where neither type names the field, the copy leaves it out. The
  compiler then refuses to read the copy, or any copy of the copy, through a
  type that names the field, since the value would seem to lack it. It tells
  types apart by their fields, so it refuses this for every record that has
  the fields of the copy. A stored row is different. It keeps only the fields
  that the type of the pushed or assigned value names, and lacks the others
  without a refusal, as the result of `JSON.parse` does (LANG-141).
  `Object.keys`, `Object.values`, `Object.entries` and `JSON.stringify` give
  only the fields that the type names. A field that a
  handler takes from its event, or that a callback takes from a row, can have
  a default value too, as in `({ title, size = 1 }) => ...`. A default for the
  whole event is refused, because a handler always gets one. A default for a
  whole row is refused in a view's `filter` or `toSorted` over stored rows,
  for the same reason, and a default for a whole value in every comparator,
  because a sort puts `undefined` last without comparing it. A record as the
  default of a parameter does not stand for a stored row that is absent. The
  call chooses, as in `row ? show(row) : show()`. A default for a state field
  stands in the state type (LANG-19), so it is refused in the parameter.
- **LANG-36.** A handler that holds a row writes a field by assignment
  through the row: `mine.mark = mark`, or `state.count += 1` for a pattern's
  own count. Assigning to a binding that was destructured from a row would
  change a copy, so it is a compile error. A handler that was passed a field
  reference writes it with `set`. Both forms are the same write.
- **LANG-37.** `push` on a collection creates a row, or places an existing
  row, at the end. `remove` takes a row or an occurrence out of a collection
  by identity. Inserting before or after a row and moving a row are methods
  on the collection. No operation creates or replaces a row under an
  identity the caller chose, so creating never overwrites.
- **LANG-38.** "At most one rating per taster per flavor" is kept by the
  handler that looks before it writes. This is safe because a space's
  handlers run one at a time, and the compiler turns the lookup into an
  index lookup.
- **LANG-39.** An operation over a collection covers the whole collection.
  No method takes a limit that shortens it without saying so. Where an
  event's budget is not enough for the whole collection, the event is
  refused and writes nothing. Work over a large collection is written as a
  rule, or as a verb that takes and returns a cursor.
- **LANG-126.** A `find`, a `filter` or a `some` in a handler whose
  predicate compares fields for equality with values the handler holds is
  a lookup by those values. The value can be a constant, the event or one
  of its fields, a variable, a destructured parameter, a field of a row,
  the caller's principal, or a reference to a row. The field can be
  optional: a row without it does not match. The field and the value can be
  `null`, which matches only `null`. The handler reads each value
  once, before the lookup and also when the collection is empty. So a
  value that is read from a removed row fails the event, whatever the
  collection holds. The call is made on the collection itself, a field of
  the state. A helper gets the collection itself when its first statement
  returns the call or assigns it to a `const`, nothing else in the helper
  uses the parameter, and the arguments after the collection are
  constants, names or fields. Any other variable or parameter that is
  given the collection holds a copy of its rows. The compiler reports a
  notice at each of these calls that no index serves, also on a copy that
  a `const` or a parameter holds. The notice says why, and what to write
  instead. An `includes`, and a `find`, a `findLast` or a `some` whose
  callback only compares the row itself with a reference, looks up that one
  row if the reference is a `const` or a field of the event. An
  optional reference needs a test before the call that found it present. With
  any other reference, such as `state.chosen` in the call itself, the call
  reads every row. An `includes` and a `findLast` give no notice then.
  A lookup's work is the rows it returns, at any size of the
  collection, so it is not work over a large collection under LANG-39. A
  handler that is sent a thousand records, looks each up by its key, and
  changes the row it finds or creates one does a thousand lookups and
  reads no other row. The language has no operation that creates a row or
  replaces one under a key (LANG-37): the lookup and the write that
  follows it are the whole of it, and they are safe for the reason LANG-38
  gives.
- **LANG-40.** A handler refuses by `throw new Error(reason)`. The event
  then writes nothing, and its outcome is a refusal with that reason,
  labeled as [Labels and policy](08-labels-and-policy.md#observations)
  requires. `try` and `catch` are not in the language, so a refusal cannot
  be observed and continued.
- **LANG-41.** A handler may read through its references, write rows, create
  entities, apply a pattern, send an event to a verb, and enqueue an effect
  request. It may not wait. A response to an effect request arrives as a
  later event with a declared type.
- **LANG-42.** A pattern's verbs are the handlers its pattern function
  returns. A handler that the pattern's view binds to an event attribute,
  or that the pattern passes on applied to its state, is a _bound
  handler_, whether or not it is returned. A bound handler that is not
  returned is not an export: no other pattern, no tool, and no interface
  names it. A session can send it an event as it can send one to a verb,
  with any arguments of its event type, so it makes the checks a verb
  makes (LANG-32, LANG-34), and it relies neither on the arguments its
  binding computes nor on who is shown the control. A handler that is
  neither returned nor bound runs only when a handler of its own module
  sends to it, when a rule fires it, or when an effect's response
  arrives, and nothing outside the pattern's own module can call it. A
  handler used only to seed a test or to repair data is such a handler.
- **LANG-43.** Helper functions may read, check, and write. The compiler
  follows calls into helpers, so an authorization check written once in a
  helper is the check for every handler that calls it.
- **LANG-80.** A write that the pattern's declarations forbid is a compile
  error at the write, and the error names the read that caused it. Three
  things about a write are checked: the value written, which row or field
  is chosen, and whether the write happens at all. A constant written only
  when a confidential row exists reveals that the row exists, and is
  reported
  ([Compiler and plan](03-compiler-and-plan.md#static-flow-checking)). The
  author changes the destination, the decision, or the declarations. No
  comment or annotation silences the report.
- **LANG-44.** Removing a row removes what it owns
  ([Data model](05-data-model.md#removal)). A removal writes the
  membership and each field of the row (LANG-120, LABEL-47). A field
  that requires a press therefore needs it for removal too (LANG-121).
  A handler does not list the
  dependents. A statement about a removed row stays with its issuer and
  matches nothing, and an identifier is never minted twice, so nothing that
  referred to a removed row comes to refer to a later one. A handler that
  removes a row and then reads or writes one of its fields is a compile
  error at that use. So is a loop that uses a field of each row it visits
  and removes a different row of the same collection, because a later step
  can visit the removed row. The handler reads the field into a `const`
  before the removal, or collects the rows and removes them after the
  loop. Where the compiler cannot tell that two names hold one row, the
  read of a removed row refuses the event. So does a read through a stored
  reference to a row that an earlier event removed, unless the field that
  holds the reference is optional and therefore `undefined`
  ([DATA-15](05-data-model.md#references)).

### Derived values

- **LANG-45.** A derived value is an expression in the pattern function's
  body, or a helper it calls. It needs no wrapper, and the language has
  none: `computed`, `lift`, and `derive` are not in it. A function declared
  at module scope and called with reactive values is what `lift` produced,
  so the call is written directly. The checker reports each use of a
  wrapper with its rewrite, which is to remove the wrapper and keep the
  function or the expression it was given.
- **LANG-116.** The body of a pattern function holds `const`
  declarations, `return`, and `if` statements over these. The only loop is
  `for (const x of list)`, which may fill a `Map` or `Set` made in the body
  with `set`, `add` and `delete`. Its list and conditions count as read by
  every export. Put a loop over private data in a function at module scope
  if other exports must stay public. The body holds no `let`, no
  assignment, and no other call that changes a local value, such as `push`
  on a local array. Each `const` is then one derived value whose inputs are
  the values its expression reads, and the compiler evaluates and keeps
  each separately (LANG-48). A `const` that reads such a `Map` or `Set` is
  an exception. Each export that uses it runs the loop as well. Code that
  needs another loop, or changes a local value in another way, is a
  function at module scope that the pattern function calls. It returns
  an array or a record, because a `Map` does not leave the function that
  made it ([The standard library](#the-standard-library)). The function
  may change its own locals. Each export is computed on its own, so a
  call that changes an array or a `Map` which another export reads is a
  compile error. A count, a sum, a minimum, or a maximum for each
  row of another collection is written inside the `map` over that
  collection, as `comments.filter((c) => c.topic === topic).length`,
  which the engine keeps as an aggregate. The same figures filled into
  a `Map` by a loop, in the body or in a helper, are recomputed from every
  row at each change, and get the cost notice of LANG-49.
- **LANG-46.** A derived value writes nothing and enqueues nothing except a
  repeatable effect (D14). A derived value that reaches a write through a
  helper is a compile error reported at the call. A derived position
  causes a change in one way only: it issues an event once (LANG-136),
  and the change is made by that event's handler, in that handler's
  commit.
- **LANG-47.** A derived value has no clock and no randomness. It may read
  the viewer from the context, and it may read the current date or a time
  bucket of a stated period from the context. The period is at least one
  minute. An author writes `time({ minutes: 15 })` or `time({ hours: 1 })`,
  which gives the start of the current period in seconds since 1970. The
  number is a literal and divides a day evenly, so every day has the same
  periods, counted from midnight UTC. The bucket is an input of the view, so
  the view is recomputed when the bucket changes
  ([Queries, views, and rules](07-queries-views-and-rules.md)). An open view
  is recomputed at the end of each period, with no write, so the period sets
  its cost.
- **LANG-48.** The compiler gives a derived value a better evaluation where
  it recognizes the expression's shape: a `filter` on a field becomes an
  index lookup, a count of a filtered collection inside a `map` becomes a
  maintained aggregate, and a sort followed by a `slice` becomes a window.
  [Compiler and plan](03-compiler-and-plan.md#lowering-derived-values) lists
  the shapes.
- **LANG-49.** A derived value the compiler does not recognize is recomputed
  from current rows. Where that happens over a collection with no bound, the
  compiler reports a cost notice at the expression, so the cost is visible
  to the author.
- **LANG-50.** A sort is written with a comparator. A comparator that
  compares several fields in turn, each ascending or descending, is an
  order by those fields. An author does not pack several order keys into
  one number.
- **LANG-127.** The distinct values of a field are written
  `[...new Set(rows.map((row) => row.field))]`. The engine keeps them as a
  derived collection with one element for each value some row holds, and
  does not build the set at a read.
- **LANG-128.** The first row of a group in an order is written inside the
  `map` over the collection of groups, as
  `messages.filter((m) => m.conversation === conversation).toSorted(newest)[0]`,
  and is absent for a group with no row (LANG-153 has the case of a group of
  `NaN`). In a view, over a stored list grouped by a required field that cannot
  be null, this is a _group query_: the engine reads the row from an index and
  sorts nothing. Where the groups are the distinct values of that field
  (LANG-127), a `toSorted` of the result by the same comparator followed by a
  `slice` is a window whose work is its count
  ([VIEW-89](07-queries-views-and-rules.md#aggregates)): the newest message of
  each of the 50 most recent conversations reads about 50 messages, whatever
  the collection holds.

  ```ts
  // Shown for illustration only.
  const newest = (a: Message, b: Message) => b.sentAt - a.sentAt;
  const conversations = [...new Set(messages.map((m) => m.conversation))];
  const threads = conversations
    .map((conversation) =>
      messages
        .filter((m) => m.conversation === conversation)
        .toSorted(newest)[0]
    )
    .toSorted(newest)
    .slice(0, 50);
  ```
- **LANG-51.** Data that follows from other stored data is a derived value
  and is not written by a handler. An index of mentions in a text is a
  derived value over the text, so editing the text changes it. Where an
  interface promises a value as it was at a moment, such as an invoice as
  issued, a handler writes it, and it is then an input.
- **LANG-83.** A derived collection is kept when its declaration is typed
  `Kept<T>`, as in `const tags: Kept<Tag[]> = notes.flatMap(...)`. The
  engine then stores it as a derived relation with one row per element,
  updated at each commit from the rows the commit changed, so that a
  search, a window, or a lookup over it reads an index (VIEW-19, VIEW-20).
  To the type checker `Kept<T>` is `T`, so the type changes no value, only
  how the engine evaluates it (LANG-2), and it names no index (LANG-7). The
  compiler refuses it, and says why, on a value that is not a collection;
  on a stored collection or a collection input, which is stored already;
  on a collection that reads the viewer, a value of the user or session
  scope, or the context's date or time bucket, which would be one
  collection per viewer or per moment; and on one that holds an operator
  with no incremental form, such as a sum over `number` (VIEW-25) or a text
  search (SEARCH-21). A map or a filter that a search already reads an
  index for needs no type
  ([Search](15-search.md#computed-collections)). The spelling is a
  placeholder that [the language survey](#the-language-survey) settles.

### Views

- **LANG-52.** A view is JSX in the record a pattern returns. The `[UI]`
  property names the default view. Each static member of the imported
  `UI` object, such as `[UI.web]`, `[UI.terminal]` or `[UI.swiftUI]`, names
  a separate presentation. Web clients prefer `[UI.web]` and use `[UI]`
  when the web presentation is absent. Names start with an ASCII letter
  followed by letters, digits or underscores, up to 64 characters in all.
  They are case-sensitive. An import alias preserves the key. A string or
  a member of another object cannot name a presentation. Each view uses
  the existing `cf-*` components and their two-way bindings, such as `$value`. A JSX expression is a _view
  value_, typed `JSX.Element`. A view value is held in a `const`,
  returned by a helper, chosen by a conditional expression, and placed as
  a child of an element. The two sides of a conditional child, and of `??`,
  `||` and `&&` in a child, can be of different kinds, such as an element and
  a text. The child shows the side that is chosen. The left side of `??` and
  `||` cannot be a list of elements or instances, because it is there without
  rows too, and `??` cannot have a left side that can be `null` before a side of
  another kind, because `null` stays (LANG-96). If the sides of `&&` are of
  different kinds, the child shows the right side or nothing, so it shows
  nothing for a count of 0 before a text. Sides of one kind give one value, as
  in JavaScript, so `count && total` can show 0. What the callback of a `map`
  in a child returns for a row follows these rules too. For `null` a child
  shows nothing and binds no event handlers. A child whose value is `null` or
  absent shows no text, and a boolean shows as `true` or `false`. A list of
  texts, numbers, or booleans shows them one after the other, and an element
  that is absent or `null` adds nothing. Any other value that is no view and no
  text, such as a row, a record, a `Map`, or bytes, is refused as a child,
  because a page would show nothing for it. No field, input, event, or output
  has a view type, and `[UI]` is a key of an object literal and of no written
  type.
- **LANG-53.** A list is `collection.map((row) => ...)`. Its elements are
  keyed by row identity. An author writes no key.
- **LANG-54.** An element named by an imported pattern is a sub-pattern. Its
  attributes are its inputs. Applied inside a `map`, it is applied per row,
  with its own state and its own handlers, and its state follows the row
  through a reorder
  ([Data model](05-data-model.md#state-owned-by-a-row)). When a page names
  the sub-pattern directly and leaves out an optional input, the sub-pattern
  reads its declared default or, without a default, `undefined`. Absence
  needs no evidence and supplies none (LABEL-92). Fields kept for a person
  or a tab, wishes and instance members have their own sources.
- **LANG-55.** An element name that resolves to none of a known component,
  a pattern, a pattern reference (LANG-89), and a member of a collection
  of instances (LANG-84) is a compile error.
- **LANG-56.** An event attribute is bound to a verb reference (LANG-111),
  which a handler applied to its state is, or to a field reference. It is
  written as the reference, where the component's event is the event the
  reference takes, or as an arrow function whose body is one call of a
  verb reference, as `() => cast({ option, color })`. The call's arguments
  are expressions over the row, the view's values, and the arrow's
  parameter, which is the component's event, as
  `(e) => rename({ row, name: e.value })`. The parameter has the type of
  what this event of this element sends, and an event that sends nothing
  takes an arrow without a parameter. An argument holds a value of the
  event unchanged, and the host supplies it as it does for a handler bound
  directly (CLIENT-30). An argument that computes with one is a compile
  error, because the handler can compute the same. The attribute's value may
  also be a conditional expression each of whose branches is one of
  these forms or `undefined`, as `canMove ? move : undefined`. Where the
  value is `undefined`, as it also is for an optional input typed
  `Verb<Event>` that nothing binds, the element has no binding for that
  event and sends none. The condition is a derived value of the view. It
  decides what the view offers and admits nothing: the handler stays
  bound (PLAN-97), a client can send it an event, and the handler makes
  its own check (CORE-108). An event attribute the compiler cannot bind
  is a compile error.
- **LANG-93.** An action on one item of a list passes the item: the
  attribute's argument is the row, as in `onCheck={toggle({ item })}`,
  which the compiler passes as a reference (DATA-10). The handler then
  takes no list, cannot test membership, and reads and writes that row
  alone. The reference is the item's opaque identifier: a row has no `id`
  field (LANG-3), and an event from a client names a row by a reference.
  A handler that is given the reference and the list, and finds the row by
  `list.find((r) => r === item)`, is treated the same way for labels and
  conflicts (CORE-103, CORE-104), and differs only in that its answer also
  carries the label of the row's membership in that list. One verb for a
  whole list that takes the item as an argument is therefore as narrow as
  a handler made per item.
- **LANG-94.** `Text` is the type of a field that several people edit at
  once (DATA-81). It has every read method of `string`. A handler writes
  it with `applyChanges`, which takes changes as `{ from, to, insert }`
  against the text the handler read, or by assignment, which replaces all
  of it. `Anchor` and `TextRange` are the types of a position and of a
  span in a text field. A handler makes them with `text.anchor(offset,
  version)` and `text.range(from, to, version)`, from the selection an
  editor reports, or with the version left out for an offset it found in
  the text it read (DATA-85). It reads `range.from` and `range.to` as
  numbers, and `text.version` as the number of edits committed to the
  field. The
  spellings are placeholders.
- **LANG-95.** An editor is bound to a text field as any input is bound to
  a field, `<cf-code-editor $value={note.body} />`, and that binding is
  what makes it a shared editor (CLIENT-81). Its `highlights` attribute
  takes rows that hold a range, as `comments.map((c) => ({ range:
  c.range, active: c === selected }))`, and its children that name a range
  are placed beside the text.
- **LANG-57.** View state, such as a draft or an expanded flag, is a field
  with a scope type, usually `PerSession`. There is no second kind of state
  for views.
- **LANG-138.** A link is the element `a`, and the type of its `href` decides
  what it opens. A reference to an instance or to a row, in the instance's
  space or in another, makes an _inside link_: it asks the host to show what
  the reference designates. A `string` makes an _outside link_: a location
  with the scheme `http`, `https`, `mailto`, or `tel`. A string is never read as an address
  ([ADDR-16](18-addresses.md#resolution)), so no text becomes an inside link
  (DATA-8). An `href` that is `undefined` opens nothing, and the element is
  drawn as its children. `href` on an `a` is the only attribute of the
  language that names a place for the host to open. Each of these is a compile
  error: a `target`, `rel`, `download`, or `ping` attribute on an `a`; an
  `href` of any other type, a reference to a field, a verb, or a pattern
  included; and an `action` on a form. The standard library has no function
  that opens a location. The spellings are placeholders.

  ```text
  rooms.map((room) => <li><a href={room}>{room.title}</a></li>);

  <a href={bookmark.url}>{bookmark.label}</a>
  ```
- **LANG-139.** A handler asks the host to show what it made or chose by
  returning `open(reference)`, where the reference is to an instance or to a
  row, as a handler that adds a room returns `open` of the row it added. The
  verb's result type is then `Opened<T>`, and the result of a committed event
  is the reference (CALL-11). Only the client whose person sent the event by a
  gesture acts on it
  ([CLIENT-109](09-client-and-rendering.md#links-and-the-title)). To every
  other caller, a rule, another handler, a row client, or an agent, the result
  is the reference and nothing more. `open` is written only as the operand of
  a handler's `return`. Anywhere else it is a compile error, so a derived
  value, a rule, and a handler that does not return it open nothing. A handler
  can return `open` in several places and end without a value in others. The
  result type is then `Opened<T | undefined>`. If one of its `return`
  statements has `open`, every other one with a value has it too, with a row
  of the same list or an instance of the same type.
- **LANG-140.** A pattern supplies a title as the `[TITLE]` property of the
  record it returns, beside `[UI]`: a derived `string`, or `undefined` for
  none. Like `[UI]`, it is a key of an object literal and of no written type.
  It is an output of the pattern, and the plan's interface lists it with the
  kind `title` ([READ-4](19-interface-and-reads.md#describing)), so a row
  client reads it as it reads any output. The pattern that applies another
  reads that pattern's title as `applied[TITLE]`. A title of any other type is
  a compile error.

### Composition

- **LANG-58.** A pattern is declared `pattern(fn)`. The function's first
  parameter is typed `PatternState<Input>`, which declares the pattern's
  inputs, and the type of the function's result declares its outputs, so
  neither is described a second time. `PatternState<T>` has the fields of
  `T`, with each array of a row type as a collection (LANG-11), and it is
  also the type of a handler's state. A pattern whose outputs are declared
  apart from its body is written `pattern<Input, Output>(fn)`, and the
  function's result is then assignable to `Output`, which does not list
  the views. In both forms every `return` gives a record with the same
  fields. Verbs and views (LANG-52) are properties of that record and
  of no record nested in it. A call of `pattern` with one type argument is
  outside the language, because TypeScript gives such a pattern no
  outputs. A pattern is applied by calling it with its inputs, or as a
  JSX element. Its result is its outputs, its verbs, and its views.
  `pattern` takes one option after the function,
  `{ runtimeUpdates: "never-relax" }`, written out at the declaration. With
  it, the source states that a runtime update never loosens the pattern
  ([LIFE-91](13-lifecycle-and-migration.md#saving-a-pattern)).
- **LANG-59.** An input is a value, a reference, or a query that takes
  parameters. Passing a field, a row, or a collection passes a reference to
  it and not a copy. Two sub-patterns that are passed the same field read
  and write the same field. A page can also pass an instance that it applies
  itself, as `note` in `const note = Note({})` and `<Card item={note} />`.
  If the instance only computes values, the page passes those values and
  the part can pass them on. If the instance has a view, no server makes
  that instance yet, so a server cannot open the page and the compiler
  says so in a notice.
  An input whose type is an `interface` refers to a row if a pattern that
  uses this one has rows of that `interface`, in a list or in an input.
  Otherwise it is a record if a use of the pattern gives it, or if a pattern
  reference leaves it to be given. An input that no use gives is a row of
  the pattern's own.
- **LANG-60.** An input may be typed as a function from parameters to rows.
  The caller passes a closure over its own collections, such as
  `(route) => orders.filter((o) => o.route === route)`. The recipient calls
  it with the remaining parameters. The closure is evaluated where its rows
  are, with the recipient's parameters, under the authority of the viewer or
  the acting principal of the call
  ([Data model](05-data-model.md#where-a-value-comes-from)).
- **LANG-61.** A recipient states the shape it needs and nothing about how a
  provider stores it. Two providers that store their rows differently
  satisfy the same input type.

  A pattern can spread one bound `InstanceRef` input into its result. In
  `{ ...page, [UI.terminal]: terminalView, [UI.swiftUI]: swiftView }`, the
  two named presentations belong to the wrapper. The default view and every
  other export come from the current instance bound to `page`, including
  exports added after the wrapper was compiled. The input type states the
  minimum the body can use. An explicit output type must be satisfied by
  that minimum and the local fields. A local declaration takes precedence
  in either source order, even if the caller cannot use it. Whoever may not
  read the input gets none of its exports through the wrapper. They can still
  bind the wrapper. The members that the input type declares then count as its
  exports, wherever the input leads. Pages and handlers get each value with
  the label of the input as well ([DATA-12](05-data-model.md)). A handler
  cannot send to a verb through an input that not everyone may read, because
  what the receiver stores would tell where the input leads.

  Only the result spread delegates. Spread inside a data expression copies
  its statically known fields. A pattern that names individual fields in
  its result exposes only the fields it lists. A wished reference or a
  choice between providers cannot serve as the delegate.
- **LANG-62.** A collection may hold instances of different patterns. The
  reader states the interface it needs from each member. A pattern installed
  after the reader was written can be a member if it exports that interface.
  The records in a list, and in an argument or a result of a query, are
  matched by the names of their fields. The cases of a union have no names in
  the plan, so no member could export an interface that has a union of record
  types there. Such an interface in the state of a pattern or the event of a
  handler, or inside another interface there, is a compile error that names the
  field. An optional field is refused too, because its value would always be
  absent.
- **LANG-63.** A reader's interface can state a minimum that every member
  provides: a stable reference, an order, and a text to show when no richer
  view is available. A member whose pattern the reader does not know is
  listed, quoted, and shown through that minimum.
- **LANG-84.** A member of a collection of instances is placed in JSX as a
  value, as `{member}` inside an element. That mounts the member's own view
  there. The reference can name an instance in any space on any server
  (CLIENT-41). A member that cannot be drawn leaves the rest of the page
  as it is, with a message or link in its place. The form holds inside an item
  of the reader's own sub-pattern, beside the reader's own elements, as in a
  chat message that frames a body of a kind the chat does not name. A
  reference that is absent or `null` has nothing in its place. In a
  conditional, one arm can be a reference and the other an element or a
  reference with another interface, and an element can follow a reference after
  `??` (LANG-96) or `||`. The spelling is a placeholder that
  [the language survey](#the-language-survey) settles.

  A `map` in a child can go over a list of an instance that an optional field of
  the state names, as in `s.board?.items.map(…)` and
  `(s.board?.items ?? []).map(…)`. When the field is empty or the viewer cannot
  read the reference, the list is `undefined` with the label of the field. If
  the reference is readable but the target projection is unavailable, the
  projection that needs it is also unavailable (VIEW-80). An empty field
  keeps the label of what emptied it. A viewer who may not read that label gets
  the list withheld, as any other value, whether the field is empty or not.
- **LANG-85.** An interface can export a field typed `Writable<T>` and a
  verb. A reader writes such a field with `set`, and sends such a verb an
  event, through any member. The reader's plan declares the write and the
  send against the interface's field and verb, as it declares a write
  through an input (LABEL-45), and the write is admitted or refused at
  commit like any write through a reference (D6).
- **LANG-111.** A _verb reference_ is typed `Verb<Event>` (DATA-79). An
  expression gives one in three ways: a handler applied to its state, as
  `rate({ ratings })`; a verb read from an instance or a member through
  its interface (LANG-85); and an input typed `Verb<Event>`. The record a
  handler is applied to has each field of the handler's `State`. It is
  the pattern's state, or an object literal each of whose properties is
  a field, a collection, or an input of the pattern, a row of a list the
  application sits in (LANG-93), or a spread of the pattern's state.
  Each is bound by reference (LANG-59). In a handler, a property may
  also be any value of the field's type, and it is bound as that value.
  A verb reference is used in four ways. A handler calls it with an
  event, which sends the event (LANG-41). An event attribute is bound to
  it (LANG-56). The pattern function returns it as a property of its
  result, which exports it as a verb under the property's name (LANG-42).
  It is passed as an input of a sub-pattern, an instance, or a pattern
  reference. No derived value calls one, no row holds one, and no event
  carries one.
- **LANG-112.** A verb reference passed as an input keeps the state it was
  bound to, and no event sent through it changes that state. A host can
  therefore hand a kind an operation that acts on one message for one
  participant, and the kind can act on no other. A view binds no value
  it computes into a handler's state. Such a value is an argument of the
  event, written in the arrow form of LANG-56, so everything a client
  chooses is in the event's type. A row of a list that a view binds is
  named by the client as a row in an event is, and proves nothing
  (LANG-32, DATA-61). A handler that the pattern function returns is
  applied to fields, collections, and inputs of the pattern alone.

- **LANG-113.** `Wish<T, From, Name>` on a field of a pattern's `Input`
  declares a wish (DATA-91). `T` is any type an input has, `From` is
  `"space"` or `"home"`, and `Name` is a string literal that names an
  export. To the type checker the field has the type `T`. A wish from
  `home` differs for each person, so it takes no scope type, and it is
  evaluated as a field of the user scope is. A pattern applied with the
  input bound uses the binding, which is how a test, and a pattern that
  composes another, supply the value themselves. This type is the one
  way a wish is written. The language has no `wish` function, and a wish
  has no query.
- **LANG-114.** A wished input is read as an input from another space is.
  An expression that uses no guard waits or propagates, and a guard tells
  apart a value that is pending, refused, or in error (LANG-92). An offer
  that is empty reads as `undefined` where `T` includes it. In a view or
  query an offer below the wish's integrity requirement also reads as
  `undefined` then (DATA-93). A view can use `undefined` to offer to make a
  missing profile if its wish has no integrity requirement. An offer the
  person may not read is unavailable in the view. While the server
  cannot open the home, the input reads as syncing, and an event whose
  handler uses it waits ([SERVER-36](11-server-host.md#faults)). The rest of
  the view does not need the wish and is shown. An event whose handler uses
  a wish that is refused or in error is refused with a message that names it
  (VIEW-84), except that an optional wish whose offer the caller may not read
  is `undefined` there (DATA-93).
- **LANG-115.** The name in a wish is a name that root patterns export.
  It has no meaning to the compiler, the core, or a host (SERVER-6), and
  this specification fixes none. Which names the root pattern of a home
  exports is a convention between patterns, and a wisher states the
  shape it needs from the export and nothing about how the root keeps it
  (LANG-61).

An invented example: a tasting sheet in a shared space shows each taster
their own name, and lets a person with no taster profile make one.

```tsx
// Shown for illustration only.
interface Taster { principal: Principal; name: string }
type Mine = RequiresIntegrity<
  Taster,
  readonly [{ kind: "represents-principal"; subject: CurrentPrincipal }]
>;
interface Chooser { label: string }

interface Input {
  taster?: Wish<Mine, "home", "taster">;
  chooser: Wish<InstanceRef<Chooser>, "home", "tasterChooser">;
}

export default pattern((state: PatternState<Input>) => ({
  [UI]: state.taster === undefined
    ? <section>{state.chooser}</section>
    : <p>Tasting as {state.taster.name}</p>,
}));
```

The sheet names no home, no space, and no pattern. A person whose home
offers another person's profile as `taster` sees the chooser, because the
value does not carry the integrity the sheet requires (LANG-91).

A pattern is also a value. A host that is handed a kind after it was
compiled can store it, pass it on, and make instances of it:

```tsx
// Shown for illustration only.
interface CardInput { flavor: Flavor; table: Table }
type CardKind = PatternRef<{ flavor: Flavor }, Card>;

interface Input {
  kinds: PerSpace<CardKind[]>;
  cards: PerSpace<Card[]>;
}

// Whoever offers a kind binds what it knows and leaves the rest open.
const offer = handler<{ table: Table }, { kinds: CardKind[] }>(
  ({ table }, { kinds }) => {
    kinds.push(TastingCard.bind({ table }));
  },
);

// The host supplies the rest. It never names `TastingCard`.
const add = handler<{ kind: CardKind; flavor: Flavor }, { cards: Card[] }>(
  ({ kind, flavor }, { cards }) => {
    cards.push(kind({ flavor }));
  },
);
```

- **LANG-86.** An expression that names a pattern is a _pattern
  reference_, typed `PatternRef<Input, Output>`: a pattern that still
  needs `Input` and exports at least `Output`. It can be a field, an
  element of a collection, an input, an event argument, and an operand of
  `===`. A pattern whose inputs and exports fit is accepted where the type
  is asked for, whichever pattern it is, so the holder need not name it.
- **LANG-87.** `kind.bind(inputs)` gives a pattern reference with those
  inputs bound and with them removed from its `Input` type. A bound input
  is a value or a reference, as an input of any instance is (DATA-33). An
  input that is bound cannot be bound again: the type no longer has it, so
  the call does not compile, and the core refuses it wherever a plan asks
  (DATA-73). Binding makes no instance and runs nothing.
- **LANG-88.** A handler makes an instance by calling a pattern reference
  with its remaining inputs, as it calls a pattern it names (LANG-41,
  LANG-58). Each call makes a new instance. One event can make several,
  also in a loop, and all of them are saved with it or none is. The bounds
  of [CALL-29](20-invocation-and-outcomes.md) limit how many, as they limit
  the rows that an event writes, and the refusal states the bound. The
  result of a call is a reference to the instance, typed by `Output`, and
  it is a member like any other of a collection typed by that interface
  (LANG-62).
- **LANG-89.** In a view, a pattern reference is applied as an element.
  The element is named by the path that reads the reference, as
  `<state.editor text={draft} />` for an input and
  `rows.map((row) => <row.kind flavor={row.flavor} />)` for a field of a
  row, or by a `const` that holds what such a path reads. The reference
  is an input of the pattern, a field of its state, or a field of a row.
  The site is a sub-pattern (LANG-54), and no instance is made. Inside a
  `map` its state belongs to the row. Anywhere else its state belongs to
  the instance whose view applies it. In both, state is kept apart for
  each site and for each plan the reference has named there (DATA-77). A
  pattern function that reads the outputs or the verbs of what it applies
  calls the reference with its remaining inputs, as
  `const editor = state.editor({ text: draft })`. That applies it once in
  the same way, and gives its outputs, its verbs, and its view, as
  calling a pattern by its name does (LANG-58).
- **LANG-119.** A site that applies a pattern reference is checked in
  two parts. When the host is compiled, the site's interface is the
  reference's type: the attributes are checked against `Input`, and the
  host reads only what `Output` declares (LANG-109, PLAN-88). A reference
  whose type includes `undefined` is narrowed before it is applied
  (LANG-106), so an optional input that nothing binds applies nothing and
  the host says what is shown in its place. An element with children is a
  compile error, because a view value is not an input (LANG-52): a host
  hands content over as a value, a reference, a verb reference
  (LANG-111), or another pattern reference. When the site first applies a
  plan, the core checks that plan against the site's interface
  (DATA-74). A plan that fails leaves that one site unavailable with the
  reason `error` (VIEW-79) and changes nothing else in the view. Each
  element and each call is a site of its own, so two sites that read one
  reference keep separate state. The pattern applied runs under its own
  plan. Its handlers count that plan in their integrity and not the
  host's, a write through an input the host passed is decided at commit
  against what the host's reference requires (LABEL-46, LABEL-47), and
  applying a reference lends it nothing (DATA-75). What the site shows
  carries the reference's label in its existence (DATA-76).
- **LANG-90.** The spellings `PatternRef` and `bind` are placeholders that
  [the language survey](#the-language-survey) settles. A handler applied
  to its state, as `rate({ ratings })`, stays the form for a handler, and
  a pattern needs another, because calling a pattern makes an instance.
- **LANG-91.** A reader requires integrity by type: `RequiresIntegrity<T,
  R>` on an input, on a field of a row type a query reads, or on an event
  argument. A value that does not carry `R` is withheld from that reader
  (LABEL-92): a handler is not run, a derived value is unavailable, and a
  row falls under the read's row mode, so a list of rows typed
  `RequiresIntegrity<Kind, Reviewed>[]` under `skip` holds the reviewed kinds
  only. An array of values is one value with the join of its elements' labels
  (LABEL-90), so for a `T` that is no row `RequiresIntegrity<T, R>[]` requires
  the same as `RequiresIntegrity<T[], R>`: one element without `R` withholds
  the array. A pattern that a view applies shows nothing at its position where
  the view gives its input a value without `R`, and the rest of the view is
  shown. An author is a claim about one value, as every claim except a
  certificate is, so no array of values that a view makes has it. The compiler
  refuses such an array where the input requires such a claim (PLAN-63).
  `hasIntegrity<R>(value)` is the guard for a reader that wants both cases: it
  is true when the value carries `R`, and where it is true the value's type is
  `Integrity<T, R>`. Its spelling is a placeholder. This requirement is
  proposed with LABEL-92.
- **LANG-92.** A value that is not available (VIEW-79) is read only through
  a guard: `isPending`, `isSyncing`, `isRefused`, `hasError`, and
  `isObsolete`, each a type guard over a value of any type, with `message`
  readable where `hasError` or `isObsolete` holds. An expression that uses
  no guard needs none: it waits or propagates, and the view shows nothing
  at that position. A guard is how a view shows "Loading" or an error. The
  spellings are placeholders.
- **LANG-123.** `principalOf(value, kind)` gives the principal that the
  label of `value` attests, or `undefined`. `kind` is the literal
  `"authored-by"`, `"authored-for"` or `"represents-principal"`. The result
  is the principal `p` for which the value carries the atom of that kind
  with the subject `p`, as `hasIntegrity` would test it (LANG-91), where one
  principal and no second does. `"authored-for"` therefore also gives the
  principal of an `authored-by` atom
  ([LABEL-112](08-labels-and-policy.md#the-acting-principal-and-evidence)),
  and a view that compares the two kinds can tell what a person wrote from
  what an agent wrote for them. `value` is a field, a row, or a
  reference, in this space or in another, and the label is the one the
  value has at the read (LABEL-92), so a row's label is over the fields
  that the reader's type names. A value that is unavailable gives a
  result that is unavailable for the same reason (VIEW-80). A handler and
  a derived value both call it, and a derived value is computed again
  when the label changes. It is how a pattern learns whose profile a
  reference names: a handler compares
  `principalOf(profile, "represents-principal")` with `issuer`, or with a
  principal an event names, before it acts on the profile (LANG-34). The
  core writes these atoms, for the acting principal, on a field declared
  `AuthoredByCurrentUser`, `AuthoredForCurrentUser` or
  `RepresentsCurrentUser`, and no code of a pattern supplies a subject. A
  statement's author is also its `issuer` (LANG-15). The spelling is a
  placeholder, and this requirement is proposed with LABEL-104.
- **LANG-124.** `BlobRef` is the type of a blob reference (EFFECT-56): a
  file's bytes, held outside the row. It is a field's type, an element
  of an array, an event's argument, and an output. `file.type` is its
  media type, a `string`, and `file.size` is its size in bytes, a
  `number`. Two are compared with `===`. No expression reads the hash or
  the bytes. The event of the file control carries, for each file a
  person picked, the name the person's device gave it and its `BlobRef`
  (CLIENT-92), and a handler stores a file as a row with whatever fields
  the pattern chooses, as `files.push({ name, file })`. An image, an
  audio or a video element, and a download control take a `BlobRef`
  where they take a source. The spelling is a placeholder.
- **LANG-125.** `myRole()` gives the reader's role in the space the
  instance is in, and `myRole(ref)` gives the reader's role in the space
  that holds the instance or the row `ref` names. Its type is
  `"sender" | "reader" | "writer" | "owner"`. A view and a derived value
  call it, and the reader is the viewer. It is a read of the `me` view of
  that space's instance
  ([SPACE-16](21-spaces-and-membership.md#the-space-instance)), so it
  changes when the role does, and it is evaluated for each viewer as a
  field of the user scope is. For a viewer whose role is `reader` or
  higher, the result carries that space's confidentiality label, as
  `members()` does (SPACE-21, LANG-129). A `sender` result and the `refused` result
  for a viewer with no role (XSPACE-56) are confidential to the viewer.
  With a reference, the role and the space label come from the space
  the reference names. A reference shows at most the role that the session's
  delegation allows. If its label is unavailable, the result stays
  confidential to the viewer. The reference's own label joins the result
  in every case. A call in a handler or in a rule is a compile error.
  What a principal may send is the role its verb declares
  ([SHARE-14, SHARE-23](23-sharing-and-invitations.md#sending-without-reading)),
  and what a handler decides about a person it decides from `issuer` and
  the pattern's own rows (LANG-30). The list of members is read with
  `members()` (LANG-129). No expression reads whether a space was deleted
  (SPACE-23). A handler can call `space().give`, `space().take`, `space().leave`
  and `space().delete` in its own space (SPACE-25). A reviewed control shows
  the changes that need evidence (CLIENT-93). Creation uses the shell.
  The spelling is a placeholder.
- **LANG-129.** `members()` gives the list of members of the space the
  instance is in, and `members(ref)` gives that of the space that holds
  the instance or the row `ref` names. It is a collection that a pattern
  reads and never writes. Each row has a `role`, typed as `myRole` is.
  A person's entry has a `subject` of type `Principal`. A group's entry has
  a `group` string that identifies the group. Only the `everyone` entry has
  both fields `undefined`. A plan whose member record has only `role` and
  `subject` sees no group entries, including in counts and insertion rules.
  A row's identity is the entry's identifier
  ([SPACE-9](21-spaces-and-membership.md#members-and-roles)), so a list
  keyed by it keeps a row's state while the entry's role changes. The
  rows have a stable order: no change of a role moves a row, so a view of
  them can be read in pages (READ-21). The order means nothing to a person,
  and a pattern that shows members sorts them itself. A view, a derived
  value, a handler, and a rule read it as they read any collection, each
  as its reader: the viewer in a view, and the acting principal in a
  handler and in a rule. A commit that changes the member
  relation is a change to it for every view, derived value, and rule
  that reads it. For a reader whose role in that space is below `reader`
  it is unavailable as `refused` (XSPACE-56), and a handler that reads
  it is then not run (VIEW-84). Every value read from it is labeled with
  the space
  ([SPACE-21](21-spaces-and-membership.md#the-space-instance)). It gives
  no cause of an entry and no record of a change, which owners read from
  the space instance. The spelling is a placeholder.
- **LANG-133.** A guest frame is declared with `guest<Contract>(files)`, which
  gives a component. `files` names the guest's `document`, its `script`, and
  optionally a directory of `assets`, each by a specifier relative to the
  declaring module, and each is a file of the bundle
  ([PLAN-104](03-compiler-and-plan.md)). It may also state `grants`, a list of
  what the frame is allowed to ask the browser for beyond drawing: any of
  `"pointer-lock"`, `"gamepad"`, and `"autoplay"`, and no other entry
  (CLIENT-74). A guest whose declaration states none is granted none.
  `Contract` is an interface with up to five members, each optional: `inputs`,
  a record of the values and collections the guest is given; `verbs`, a record
  of the event types it may send; `presence`, a record of presence value
  types; and `self` and `participants`, each a record type of the fields of a
  profile record it asks for (LANG-135). The contract is an ordinary module
  that the pattern and the guest's own source both import, so one declaration
  types both sides. A template places the component as an element. No template
  writes `cf-iframe` itself, which is a compile error: a frame with no
  contract is given nothing and can send nothing. The spelling is a
  placeholder.
- **LANG-134.** The element has one attribute for each member of `inputs`,
  `verbs`, and `presence`, and the compiler checks each against the contract
  as it checks a component's attributes. An input is bound to an expression of
  the view: a field, a derived value, a row, or a collection. A collection is
  given to the guest as rows through a window
  ([CLIENT-100](09-client-and-rendering.md#guest-frames)). A verb named `add`
  is bound by the attribute `onAdd`, to whatever an event attribute is bound
  to (LANG-56): a verb reference, the arrow form, or a field reference, which
  sets the field. What a guest sets for its own session, such as a viewport or
  a search text, is therefore an event bound to a `PerSession` field, and a
  view that reads that field is how a guest pages or filters what it is given.
  A presence member is bound to a presence field of the same type (LANG-130).
  An attribute the contract does not name, a required member that no attribute
  binds, and a type that differs are compile errors. The guest is given
  nothing else: no state, no field, and no verb that no attribute names. The
  compiler asks the kernel whether what the element binds in may flow to each
  field that the bound handlers write and to each bound presence field
  (PLAN-79). A destination that the join of the inputs' declared labels can
  never flow to is a compile error that names the input and the destination
  (PLAN-80), because everything a frame sends carries the label of everything
  it was given (CLIENT-75). The usual correction is two guests, or one input
  fewer.
- **LANG-135.** A _profile record_ is a record or a row with `principal:
  Principal` and `displayName: string`, and whatever further fields its type
  has. The authoring module exports that type as `Profile`. It describes a
  principal, which is a person or a profile of
  [IDENT-11](22-identity-and-delegation.md), and a pattern keeps such records
  as it keeps any rows. The contract members `self` and `participants` each
  state the further fields the guest asks for, and `{}` asks for none. The
  element has the attribute `self` where the contract has the member, and
  `participants` likewise, and has neither otherwise. A guest is therefore
  told who is looking, and who is in the space, only where the pattern's
  source says so, and each apart from the other. `self` with no value gives
  the guest a handle for the viewer and nothing more. `self={record}`, with
  a profile record of the contract's fields, adds the record's fields where
  its `principal` is the viewer. `participants` with no value gives a handle
  and the role of each member (LANG-129). `participants={records}`, with a
  collection of profile records, adds to each member the fields of the
  record whose `principal` is that member. A guest is given a principal as
  an opaque handle
  ([CLIENT-103](09-client-and-rendering.md#guest-frames)), so that it keys
  what it keeps about a person by that and never by a name. A principal's
  identifier is text to a guest's code no more than to a pattern's
  (LANG-81). The spellings are placeholders.

  An invented example:

  ```text
  // contract.ts, imported by the pattern and by the guest's source
  export interface BoardGuest {
    inputs: { title: string; items: Item[] };
    verbs: {
      add: { text: string };
      move: { item: Item; x: number; y: number };
    };
    presence: { pointer: { x: number; y: number } };
    self: { color: string };
    participants: {};
  }

  const Board = guest<BoardGuest>({
    document: "./board.html",
    script: "./board.js",
    assets: "./assets",
  });

  <Board
    title={state.title}
    items={state.items}
    onAdd={add(state)}
    onMove={move(state)}
    pointer={state.pointer}
    self={state.taster}
    participants={state.tasters}
  />
  ```

- **LANG-64.** A pattern that returns a record built from its inputs, its
  stored fields, and its derived values exports each as an output. A reader
  of an output does not declare whether the field behind it is stored,
  computed, or kept elsewhere (D7).

### Effects as derived values

- **LANG-65.** `fetch`-like and `generateObject`-like functions are called
  in a pattern's body with a request and return a value that is pending,
  then a result or an error. The request is an ordinary expression over the
  pattern's values.
- **LANG-66.** Such a call in a derived position is limited to repeatable
  effects (D14). An effect that changes the outside world is enqueued by a
  handler. [Effects and agents](10-effects-and-agents.md) owns the mechanism,
  the labels, and the budget.
- **LANG-150.** A call of LANG-65 inside a `map` over stored rows makes one
  request for each row, and the request may read the fields of the row. The
  `map` is applied to a stored collection, or to a `filter`, `toSorted`, or
  `slice` of one, and its callback does not use the index. In a list that the
  pattern returns, the callback does not use a value computed before the `map`
  either; the request can hold that expression itself. The call stands in the
  callback's own body, outside a helper, an inner loop, and an `if` statement.
  A call in any other loop, helper, or `if` statement is a compile error that
  says where to make the request. The value of a call can decide the event of
  `once` (LANG-136). That is how a pattern stores each answer while nobody has
  it open ([EFFECT-19](10-effects-and-agents.md)).
- **LANG-151.** A pattern used as an element of another pattern's view makes
  no request. Using a pattern that calls a function of LANG-65 as an element
  is a compile error. The outer pattern makes the request and passes the
  answer as an input. This is a limit for now. The [feature
  plan](../../plans/language-and-runtime-features.md#after-the-cutover) lists
  requests in sub-patterns.
- **LANG-136.** `once(verb, event)` in a derived position sends `event` to
  `verb` at most once. `verb` is a reference to a verb that the pattern
  returns (LANG-111), and `event` is an expression over the pattern's values.
  This is how something that is true
  of the data, and not a person's gesture, causes a change: the change is the
  verb's handler's (D14), and the derived value still writes nothing
  (LANG-46). The event is sent once for each instance and call site, for each
  row where the call is inside a `map` over a collection, for each user where
  the call is in the user scope, and for each value of `key` where a third
  argument gives one, as `once(verb, event, key)`. A key is a scalar, a
  reference, or a record of those. A call has a scope, as a field has
  (LANG-12). It is in the space scope unless a scope type wraps its result
  type argument, as `once<PerUser<Result>>(verb, event)`. A space-scope call
  whose event reads a field of the user scope is a compile error that offers
  `PerUser`. What an instance shows has the scope of the field that holds the
  instance. In the space scope the event is sent after the commit that first
  makes `event` a value other than `undefined` for a key under which none was
  sent. Nobody has to be reading: what sends it is the data and not demand. In
  the user scope it is sent for a user by that user's own act: a commit of
  theirs after which the event has a value for them, or their first read of
  the call's value while it has one. A reader's commit sends the event, but
  opening a view sends it only for someone who may write to the space.
  No person's event is sent because another person wrote
  or looked ([EFFECT-61](10-effects-and-agents.md)). An author
  holds a send back by making the event `undefined`, and asks for another by
  changing the key. A later change of `event` under the same key sends
  nothing. In the space scope the event runs as the creator of the instance,
  whoever's change made it due, also where that person may only send events to
  the space, and it reads what the creator may read. An author who wants the
  event to run as a person puts the call into the user scope, where it runs as
  that user
  ([VIEW-90](07-queries-views-and-rules.md#rules)). The call's value reads as
  an effect's does (LANG-65): pending, then the verb's result, or an error
  that holds a refusal's reason, and a refused event is not sent again. The
  error carries the label of what the refusal depends on (LABEL-32), as the
  result carries that of what the verb returned. If the verb returned nothing,
  a call that names a type for its result has neither a result nor an error,
  and `pending` is false. A call that names no type reads `true` once its event
  ran. That `true` carries only the label of what decided that the handler ran
  to its end. If the result type of the verb includes a boolean, such a call
  reads the boolean that the verb returned, no result if the verb returned
  nothing, and `true` for any other value, with the label of what the verb
  returned. A row of a list that cannot be evaluated does not hold back
  the events of the other rows where each callback reads only its own row
  ([VIEW-110](07-queries-views-and-rules.md#rules)). An event that reads a
  session-scope or a presence field is a compile error (CLIENT-56). So is
  `once` in a handler, which sends a verb an event by calling it (LANG-41).
  The spelling is a placeholder.
- **LANG-137.** `agent<Result>(request)` asks an agent harness for a run and
  reads as a generation reads (LANG-65): pending, then a value of `Result`, or
  an error. It differs from `generateObject` in where the work is done. A
  generation is one request to a model. A run is done by the harness of the
  person it runs for, with the tools that harness offers, and it reads and
  calls what that person's delegation to the harness covers
  ([EFFECT-62](10-effects-and-agents.md)). `request` holds these fields, and
  only `prompt` is required:

  | Field | Holds |
  | --- | --- |
  | `prompt` | A string, or a nonempty array of strings that are its parts |
  | `inputs` | A record of references the run may read, under the names the model sees them by: rows, collections, and instances. Each reaches the harness as a reference and never as a value |
  | `tools` | The names of tools the run may use, from those the requester's harness offers |
  | `profile` | The name of a profile the harness holds |
  | `progress` | `true` where the run is to report milestones |
  | `key` | As for `once` (LANG-136) |

  What a run reads through `inputs` it reads as the requester, at the time it
  reads, and the labels of those rows do not join the request's label. Data
  written into the prompt does join it, so an author passes what the run
  should look at through `inputs` and says what to do with it in the prompt. A
  run belongs to one person, as that person's harness does, and by default it
  reads whatever its requester may read. Its result carries the label of what
  the run read, and a reader who may not read that is shown none of it. A call
  narrows this with a _ceiling_: `MaxConfidentiality` on `Result`. A ceiling
  that names the space the call is in keeps the run to what every reader of
  that space may read, so its result can be shown to all of them. A ceiling
  only narrows what the requester may read and never widens it. While it is
  pending and afterwards, the call's value has `progress` where the request
  asked for it: the latest milestone the run reported, with `message`, a
  `sequence` number, and the time (EFFECT-63). Starting a run is not
  repeatable, so a call in a derived position is issued as `once` issues an
  event (LANG-136), and its scope decides how many runs there are.
  `agent<Result>` is in the space scope: there is one run for each instance,
  call site, row, and key, started when a write first gives the request a value, for the person whose event began the chain that led to the write (VIEW-90), and one result that each reader is shown where its
  label allows. A failure gives the caller's message in `error` and its class
  in `stopClass` (EFFECT-62), both under the result label. A pending or
  successful request has neither. `agent<PerUser<Result>>` is in the user scope: each user has a
  run and a result of their own, done by their own harness, started by their
  own write or their first read. The request is evaluated then, and a later
  change of it under the same key starts no second run. A part of the prompt
  is a direct command where the person the run is for gave exactly this text by
  the press that started the run, in a field that declares it (LABEL-129). The
  run may then change something ([AGENT-30](26-agent-harness.md)). No other text
  is a command, whoever wrote its words and whatever they say, and the request
  then gives the run no authority to change anything. The command is a part of
  its own: a text that the pattern puts together from it and other words is
  none. A part whose
  label names another person or an outside source reaches the model marked as
  quoted material, and every other part is context. An author who quotes
  somebody stores that person's words in a field that declares authorship,
  such as `AuthoredByCurrentUser<string>`, and passes the field as a separate
  part. The label of any other field, or of a composed part, names no author.
  The spelling is a placeholder.

  An invented example:

  ```text
  interface Task {
    text: AuthoredByCurrentUser<string>;
    ready: boolean;
  }

  tasks.map((task) => {
    const run = agent<Summary>(
      task.ready
        ? {
          prompt: [task.text, "Summarize what is still to bake."],
          inputs: { loaves },
          progress: true,
        }
        : undefined,
    );
    return (
      <li>
        {run.pending
          ? run.progress?.message ?? "Working"
          : run.result?.text}
      </li>
    );
  });
  ```

### Proposed model control for one tab

The [one-tab proposal](../../plans/session-model-requests.md) is a display
control with a text prompt, a fixed local model and a submit label. For
example, a baker could combine a shared menu with a preference typed in this
tab. The final view stage supplies the preview. Only a confirmed gesture
starts computation. The control exposes no result value, event, status
property or child slot to the pattern.

The compiler and the independent plan verifier would reject any path from
the control's state to a pattern expression, handler, template input, guest
or export. They would also reject use as a derived request. An unsupported
client rejects the plan before mount. There is no authoring syntax yet.
LANG-65 and LANG-66 still describe persistent requests, and CLIENT-56 still
excludes session rows from rules.

### Search

- **LANG-82.** `searchText` orders the rows of a collection that match a
  query's words by relevance, and `nearest` orders them by the distance of
  each row's vector from a target, which `embed` requests from a sink. Each
  has a reference implementation in the authoring package.
  [Search](15-search.md) defines both, and the `Vector` type.

### Types and inference

The Rust compiler decides whether a pattern compiles. It types the source
by the rules of this section, lowers it and verifies every emitted plan.
Editors and the compiler's agreement tests (T-LANG-20) use the TypeScript
declarations. Compiling a pattern requires no TypeScript type check.

- **LANG-99.** The compiler types a module by these rules and by no other.
  The rules accept a subset of what the TypeScript compiler accepts under
  its `strict` setting. A module the compiler accepts is one TypeScript
  accepts, and each declaration has the type TypeScript gives it, as the
  table of LANG-100 relates the two. T-LANG-20 tests this compatibility
  requirement during compiler development. Where TypeScript accepts an expression
  and these rules give it no type, the compiler reports "Unresolved type"
  at the expression, with the written type that would give it one. It
  never substitutes a wider type. An expression whose type is not
  assignable where it is used is a "Type error".
- **LANG-100.** These are the types of the language, with the type each has
  in a plan ([Compiler and plan](03-compiler-and-plan.md#the-function-representation)):

  | Written as | In a plan |
  | --- | --- |
  | `boolean`, `number`, `bigint`, `string` | `Bool`, `Number`, `Int`, `String` |
  | A union of string literals | `Enum` |
  | The decimal type, bytes, `Principal`, and the context's time and date | `Decimal`, `Bytes`, `Principal`, `Time`, `Date` |
  | An object type, written in place or named by a type alias (LANG-8) | `Record` |
  | A tuple of fixed length | `Record`, with its positions as fields |
  | `T[]`, `readonly T[]`, and `Array<T>` over a value type | `Array` |
  | `T \| undefined`, and an optional property | `Optional` |
  | `null` and `T \| null` | `Null` and `Nullable` |
  | A union of records that share one property, the _tag_, typed in each record as a string literal or a union of string literals, with no literal in two records | `Union`, tagged by that property, with one member for each literal |
  | An interface (LANG-8), as the type of a value | `Row` |
  | An array of a row type, in declared state or as an input | `Collection` |
  | `Writable<T>` | `FieldRef` |
  | `BlobRef` | `Blob` (LANG-124) |
  | `Verb<Event>` | `VerbRef` (LANG-111) |
  | A function type, as the type of an input (LANG-60) | `QueryRef` |
  | `Map<K, V>` and `Set<T>`, local to a function | `Map`, `Set` |
  | `unknown` | `Opaque` (LANG-21) |
  | `void`, as a function's whole result and as the type of an event that carries nothing, and `undefined` as a function's whole result | `Unit` |

  The scope, default, and policy types, `Kept`, `Text`, `Anchor`,
  `Vector`, `PatternRef`, `JSX.Element`, and the type a guard narrows to
  are types of the authoring module, and each has the meaning its own
  requirement gives it. The arguments of a scope, default, or policy
  type after its first are declarations and not types of values: a
  literal type or a tuple of row literals (including `[]`) for a default
  (LANG-14), and for a policy a
  `readonly` tuple of object types whose fields are literal types and
  subject types of the authoring module, or `typeof h` for a handler `h`
  (LANG-23, LANG-27). The exclusions that follow do not apply to them. A
  function type is also the written type of a `const` that holds a
  function or a handler, where it has no type in a plan (LANG-102).
  Nullability follows LANG-96. Every other form of
  type is outside the language: an intersection that LANG-101 does not
  compute, a conditional type, a mapped type that LANG-101 does not name,
  a template literal type, an index signature, `keyof`, a union that is
  none of the three in the table, a function type in any other position,
  `object`, `symbol`, and a class.
- **LANG-101.** A type alias and an interface, generic or not, are
  expanded where they are used, and an interface that extends another has
  the fields of both, and declares a field of the other again only with
  the same type. A field name occurs at most once in the same declaration
  or as an explicit key in the same object literal. An explicit key may
  override a spread. A later spread cannot include an explicit key, even
  as an optional field. A union that names another union has the members
  of both. `Partial`, `Required`, `Readonly`, `Pick`, and `Omit`
  over a record or a row type, with their keys written as string literals,
  are computed by their definitions. `A & B`, where each operand is a
  record type or a row type, is the record type with the fields of both,
  which is the type of an interface that extends both, and a field that
  both operands declare has the same type in each. It lets a handler
  state the fields it takes as the fields a helper reads together with
  the fields the handler writes. An intersection with any other operand,
  or one whose operands give a field two types, is outside the language.
  `T["field"]` with a constant key is the field's type, and `typeof name`
  is the type of the binding. A type refers to itself only through a row
  type, where the use is a reference.
- **LANG-102.** These positions carry a written type: a parameter of a
  function, unless the function is a callback in a position that gives its
  parameters a type; the type arguments of `handler` (LANG-8); the first
  parameter of the function given to `pattern`, or both type arguments of
  that call (LANG-58); a `let` with no initializer; an empty array literal,
  `new Map()`, and `new Set()` where no expected type reaches them; and
  the result of a function that calls itself, directly or through other
  functions. Every other type is inferred. A `const` that holds a handler
  has the type `(state: State) => Verb<Event>`. It is written where
  TypeScript requires it, which is where a policy type in the handler's
  own state names the handler by `typeof`.
- **LANG-103.** The type of an expression is computed from its parts, in
  one pass over a function in source order, with no fixed point. An
  _expected type_ flows down from a written type, a parameter's type, a
  function's result type, or a field's type, into an object literal, an
  array literal, a conditional expression, the parameters of an arrow
  function, and a literal. The left side of `??` and `||` gives an expected
  type to a literal on the right side that has an empty array where the left
  side has an array. A literal has its literal type where its
  expected type is a literal union or where it is the whole initializer of
  a `const`, and its base type elsewhere. The type of an array literal's
  elements, of a conditional expression, and of a function with several
  `return` statements is the one type every part is assignable to, or the
  union of the parts' types where that union is a type of LANG-100. A
  `const` has its initializer's type. A `let` has its written type, or
  its initializer's type with a literal type widened to its base. Use
  `const` or `let` for variables. The language excludes `var`. A value
  use of a local variable in the same function or module must follow its
  initialization. A destructuring default can read an earlier binding of
  the same declaration. A nested function can capture a later binding and
  a named export can precede its declaration. A literal initializer narrows a
  declared string union until an assignment invalidates that fact.
- **LANG-104.** A type is assignable to itself. A literal type is
  assignable to its base type and to a union that lists it, `T` to
  `T | undefined`, and a member of a tagged union to the union. A record
  or a row is assignable to a record type when it has each of that type's
  fields with an assignable type, and an object literal written where a
  record type is expected has no field the type lacks. A row type is
  assignable to no other row type, whatever fields the two declare, and a
  record is assignable to no row type. A collection of one interface is
  therefore not a collection of another, and the fields and policies of a
  relation are declared on one interface. An instance is assignable to
  an interface whose fields and verbs it exports (LANG-62). A tuple is
  assignable to a tuple of the same length, position by position. An
  array is assignable to an array type with the same element type, or
  with an assignable element type where the target is `readonly`. A
  function is assignable to a function type with the same parameter types
  and an assignable result. A type assertion is accepted where the
  expression is assignable to the asserted type, and `as const` gives a
  literal its literal type (LANG-69). No assignment converts a value: a
  number is not a string, and `undefined` is not `false`.
- **LANG-105.** A generic function, type alias or interface must type-check
  at its declaration, including when unused. Each type parameter stands
  for a distinct type. A constraint permits reads of fields its bound
  declares, arithmetic and ordering operations the bound supports and
  assignment to the bound. A parameter can compare equal to a literal
  that fits its bound. A value of the bound alone cannot stand for the
  parameter. This rule also applies to the result of a compound assignment.
  A generic function is a named module-level declaration. Each use also
  checks the body or expands the type with the actual arguments substituted.
  The compiler checks a declared default against its constraint. Supply
  every argument explicitly for a generic type. Function type arguments
  are written at the call or found by matching each argument's type against
  the parameter's written type where the type parameter stands alone, as
  an array's element, as a record's field, or as a callback's parameter or
  result. A call whose matching leaves a type parameter with no type, or
  with two, is an error that asks for written type arguments. A constraint
  `T extends X` holds when the argument is assignable to `X`. Callback
  parameters receive their expected types from the other arguments before
  the compiler infers the callback's result. No plan holds a generic function.
  Each call runs the body with its own type arguments, also beside a call with
  different ones.
- **LANG-106.** A type is narrowed, from a test to the end of the branch the
  test guards, by these forms and no others: a comparison with `undefined` or
  `null` by `===` or `!==`; a comparison by `===` or `!==` of a literal with a
  value typed as a literal union or with the tag of a tagged union; a `switch`
  over such a value; the truth of a value whose type includes `undefined` or
  `null`; `?.` and `??`; and a guard of the authoring module (LANG-91,
  LANG-92). A test that finds a value through an optional chain also narrows
  the receivers of its `?.`, so `r` is there after `if (r?.name === text)`,
  and a last field that the test finds is there too. `if (shape?.kind === "a")`
  narrows a tagged union as `if (shape.kind === "a")` does. The first value of a
  `let` with a written union type narrows it too. After an `if` whose guarded
  branch always ends in `return`, `throw`, `break`, or `continue`, the rest of
  the block has the narrowing of the other branch. Where a test leaves no
  case, as in the last `else` of a chain over every case, the code never runs
  and the tested value has its declared type there. The records around the
  value stay narrowed, unless only their declared types give it another case.
  What is narrowed is a variable, a parameter, or a field read from one of
  these through constant property names, and also a group of a match and an
  element of a tuple read by a constant number. An assignment to the binding
  ends its narrowing, unless the assigned value has the narrowed type too. A
  function expression that assigns the binding ends its narrowing also, and so
  does each later call of a function that changes a variable outside it.
  Inside a function expression, only what is never assigned keeps its
  narrowing. Inside a function declaration, nothing from outside is narrowed,
  because a call can come before the test. The narrowing of a field ends at
  the next write, at the next assignment to any field, and at the next call of
  a function that writes (LANG-73) or changes a variable or a record outside
  it, because the field may then hold another value. A field of an event and a
  group of a match keep their narrowing, because nothing can change them. The
  right side of `&&` or `||` runs after the test on its left, so a change
  there ends the narrowing by that test. In a condition only the truth of the
  operands of `&&` and `||` counts, so they need no type in common, as in
  `if (found && count > 1)`. Comparing distinct literal types by `===` or
  `!==` is a type error even where both widen to the same base type. A
  comparison with `undefined` is accepted also where the value is always
  there, as in TypeScript.
  - In a loop, a narrowing from before the loop holds if it also holds at the
    end of every round, because the next round starts there. So a variable
    that the loop assigns, or a field when the loop writes, has its declared
    type at the start of the body, unless every round ends with the narrowing.
    An error at such a variable or field names it as changed by the loop. The
    author can test the value in the loop, or read it into a `const` before the
    loop.
  - After a loop, a narrowing holds if it holds on every way out of it, also at
    each `break`.
- **LANG-107.** `value.name` is typed by the type of `value`: it is a
  field of a record or a row, or a member the language's table lists for
  that type (PLAN-5). Of a tagged union that has not been narrowed, an
  expression reads the tag and each field that every member declares
  with one type. An operator is typed by the standard library table's
  row for the types of its operands. The target of a call is a function
  the bundle declares, an export of the authoring module, a member of the
  table, or a pattern reference (LANG-70). A pattern's own function has
  one signature, and an overload declaration is outside the language.
  Where the table gives a member several signatures, the number and the
  types of the arguments select one, as the table states.
- **LANG-108.** A module imports and exports by `import` and `export`
  declarations with constant specifiers: named, default, namespace, and
  type-only imports, and exports of declarations and of names from
  another module. A specifier is the authoring module's, or a relative
  path that resolves, against the importing module's specifier, to a
  module of the bundle (PLAN-91). Ambient declarations, declaration files,
  `require`, and an import of JSON or of any other kind of file are
  outside the language.
- **LANG-109.** A JSX element is typed by what its name resolves to
  (LANG-55). For a component, each attribute's value is assignable to the
  type the language's table gives that attribute. For a pattern or a
  pattern reference, the attributes are its inputs, and they are checked
  as the arguments of a call are.
- **LANG-110.** Syntax that TypeScript has and JavaScript lacks is in the
  language where removing it leaves the same program: a written type, an
  interface, a type alias, type arguments, `satisfies`, a type assertion
  that LANG-104 accepts, and a type-only import. `enum`, `namespace`, a
  parameter property, a decorator, and `import =` are outside the
  language. This is what lets a JavaScript engine run a function
  with its types removed (LANG-5).

### Typing rules

- **LANG-67.** `number` is a JavaScript number. `bigint` is a signed 64-bit
  integer, and an operation whose result leaves that range is a fault. A
  `bigint` literal is written with the suffix `n`, as `10n`, and one
  outside that range is a compile error. A decimal is a library type with
  a stated scale and explicit rounding. Each numeric type has one
  representation.
- **LANG-68.** An operation that mixes two numeric types is a compile error.
  A comparison is such an operation. `<`, `<=`, `>`, `>=`, `===`, and
  `!==` compare two values of one numeric type, so `count < 10n` compares
  two `bigint` values, and `count < 10` and `count === 10` over a `bigint`
  are compile errors that offer `10n`. A conversion is written:
  `Number(n)`, `BigInt(x)`, or the decimal type's constructors. A
  conversion that cannot be exact where exactness is required is a fault.
- **LANG-69.** `any`, a type the checker cannot resolve, a non-null
  assertion, and a type assertion that the checker cannot prove are compile
  errors. `unknown` is permitted only as the type of an opaque value.
  Interfaces, object literals, discriminated unions, `satisfies`, and
  generics whose declarations satisfy LANG-105 and whose uses resolve to
  concrete types are in the language.
- **LANG-70.** The call graph of a pattern is closed. Every call resolves at
  compile time to a method of the standard library table, to a function of
  the authoring types, or to a function in the pattern's own modules. A
  function value is passed only to a standard method that takes a callback,
  as a sub-pattern's input of a function type, or as a query input. The
  one call that does not resolve at compile time is a call of a pattern
  reference (LANG-88, LANG-89): its target is the plan the reference
  names, and the core checks that plan against the site's interface when
  the call is made (DATA-74).
- **LANG-71.** A closure captures values that do not change after capture.
  Capturing a variable that is assigned after the closure is created is a
  compile error.
- **LANG-72.** A choice among behaviors at run time is written as a tagged
  union and a `switch` on its tag. The compiler checks that the `switch` is
  exhaustive: its cases name every variant, or it has a `default`. The same
  holds for a `switch` on any other type with a known list of values, such
  as a literal union or a `boolean`. A `switch` on a string or a number
  needs no `default`.
- **LANG-73.** The effects of a function are inferred through the helpers it
  calls: which fields it reads and writes, what it creates, which effects it
  enqueues, and whether it reads the context. An author declares none of
  them.
- **LANG-74.** The functions the language gives special meaning are
  recognized by their declarations (PLAN-4) and never by the spelling of a
  name. Renaming a helper, renaming a row type, or reordering
  declarations changes no behavior.
- **LANG-75.** Strings keep JavaScript's semantics for length and indexing,
  which are by UTF-16 code unit, and for iteration, which is by code point.
  Comparison with `<` and `>`, and a sort with no comparator, are by code
  point, which is the order of the string's UTF-8 bytes and this
  repository's rule for an order that is the same on every platform. It
  differs from JavaScript's order for one kind of pair: a character outside
  the basic plane against a character from U+E000 to U+FFFF.
- **LANG-117.** A regular expression literal takes the flag `v` where it
  would take `u`, and a literal with both is a compile error, as it is in
  JavaScript. Under `v` a class may hold nested classes, the difference
  `--` and the intersection `&&` of two classes, strings written
  `\q{...}`, and a property of strings, each with the syntax and the
  meaning ECMAScript gives it. The properties of strings are the seven
  ECMAScript lists: `Basic_Emoji`, `Emoji_Keycap_Sequence`,
  `RGI_Emoji_Modifier_Sequence`, `RGI_Emoji_Flag_Sequence`,
  `RGI_Emoji_Tag_Sequence`, `RGI_Emoji_ZWJ_Sequence`, and `RGI_Emoji`.
  Each is a finite set of strings, taken from the emoji data of the
  build's Unicode version (CORE-90, CORE-113), and a class that holds
  strings matches the longest of them that matches at the position. A
  match is therefore still bounded as CORE-71 bounds it. A handler tests
  that a reaction is one emoji with `/^\p{RGI_Emoji}$/v.test(text)`.
- **LANG-118.** `Number.isFinite`, `Number.isInteger`, `Number.isNaN`, and
  `Number.isSafeInteger` each take one value typed `number` or
  `number | undefined`. The value is a constant or is computed, in a
  handler, a derived value, a predicate, and a view alike. Each returns
  what JavaScript returns, which is `false` for `undefined`. An argument
  of any other type is a compile error, because the test would have one
  result for every value. None of them narrows its argument's type
  (LANG-106).
- **LANG-152.** The literal of a regular expression gives its matches their
  type.
  - `text.match(regexp)` and `regexp.exec(text)` give the first match, or
    `null` if there is none. With the flag `g`, `match` gives an array of the
    matched texts or `null`, and `matchAll` gives an array of the matches.
    `search` gives the index of the first match, or -1.
  - A match `m` has `m.index`, `m.input` and `m.length`. `m[0]` is the matched
    text and `m[1]` the text of the first group. `m.at(1)`, `m.groups.name`
    and `const [whole, first] = m` read the same texts. The number is a
    constant, and the number of a group that the literal lacks is a compile
    error, as is the name of one.
  - TypeScript declares `m.index` and `m.input` as optional for `text.match`
    and not for `regexp.exec`. The compiler accepts both, and an editor asks
    for `m.index ?? 0` after `text.match`.
  - The text of a group has the type `string` if the group takes part in every
    match of the literal. It has the type `string | undefined` if a match can
    leave it out, as in `/a(b)?/` and `/(a)|(b)/`. `split(regexp)` puts the texts
    of the groups into its array. If a match can leave one of them out, each
    element of the array has the type `string | undefined`.
  - `??` keeps `null` (LANG-96), so a fallback for a missing match is written
    `text.match(/a/g) || []`. An optional chain gives `undefined`, as in
    `text.match(/(a)/)?.[1] ?? ""`.
  - A match is a local value. It cannot be stored, sent in an event or
    returned by a pattern, its type cannot be written, and it has no methods of
    an array. The texts read from it have no such limits.
  - A `const`, also one of a module, can hold a literal or
    `new RegExp("a", "g")` with constant texts. In JavaScript such an
    expression with the flag `g` keeps a position from one call of `test` or
    `exec` to the next, so these calls are compile errors.
  - A regular expression reads a text of any length that a text can have
    (CORE-112). Its cost grows with the length of the text and not faster
    (CORE-71). The fuel of a handler is enough to search about 100,000
    characters once, and a few thousand with a class of whole texts such as
    `\p{RGI_Emoji}`. The text `m.input` is the text that was searched, and costs
    nothing. A result has at most 4,096 matches, as an array has at most 4,096
    elements. A search for more ends the event with a `Range` fault, so a
    handler first takes a part of the text.
- **LANG-153.** `list[i]` has the type `T | undefined`, as `list.at(i)` has. A
  position without an element gives `undefined`, which includes a negative or
  fractional one.
  - An editor gives `list[i]` the type `T` unless its project sets
    `noUncheckedIndexedAccess`, so the compiler refuses code here that the
    editor accepts. The author writes
    `const row = rows[i]; if (row !== undefined) …`, `rows[i]?.name` or
    `rows[i] ?? other`. A test of `rows[i]` says nothing about the next
    `rows[i]`, so the tested value needs a name.
  - `list[i]!` is a compile error, because nothing checks `!` when the pattern
    runs.
  - `const [first, ...others] = list` reads elements in the same way, and
    `const [first = "none"] = list` gives a value for an absent one. The first
    segment of a text, as in `text.split(",", 1)[0]`, is always there. So is
    the first row of a group (LANG-128) if the groups are the distinct values
    of the field in the same rows, and nothing has changed before. A group of
    `NaN` is the exception, because `NaN` equals nothing. Where the compiler
    turns the expression into a group query (LANG-128), that group has the first
    of its rows. Anywhere else, the read stops as `throw` does.
- **LANG-154.** Code can change an array that it made: with `push`, `pop`,
  `shift`, `unshift`, `splice`, `sort`, `reverse`, `fill` and
  `list[i] = value`. A helper can change the array that its caller made and
  passed. An array that comes from the state or from an event is not changed,
  and trying to is a compile error. The author copies it first, as in
  `const copy = list.slice()`.
  - A change shows through every name of the array, and through every record and
    array that holds it, as in JavaScript. An assignment to the state stores the
    elements that the array has then, and later changes do not reach the state.
  - `list[i] = value` replaces an element, or appends one if `i` is the length.
    Any other position ends the event as `throw` does, where JavaScript would
    leave a hole or add a property.
  - `list[i] += value` and `list[i]++` are compile errors, because the element
    can be absent. `list[i] = (list[i] ?? 0) + value` says what to add to.
  - `push`, `pop` and `list[i] = value` cost the same at every length. `shift`
    costs little more, so a loop can use an array as a queue. The cost of the
    other methods grows with the length of the array. A record, another array or
    a `Map` that holds the array changes none of these costs, so a loop can
    group entries in the arrays of a `Map`.
  - `for (const x of list)`, and the same over `list.entries()`, `list.keys()`
    or `list.values()`, sees every change that the body makes. A method such as
    `forEach` or `map` goes through as many elements as there were at the call,
    and it is a compile error if its callback takes elements out of that array.
  - A default in `const [a = first(), b] = list` cannot change `list`. That is a
    compile error.
  - The body of a pattern changes no array. A function at module scope makes the
    array, changes it and returns it.
  - An array inside the result of `JSON.parse` is copied before it is changed.
  - `push`, `Math.min` and `Math.max` take a list as `...list`. No other call
    does.
- **LANG-155.** A local record is not changed. The author makes a new one, as in
  `{ ...record, count: 2 }`. A later field replaces an earlier one with the same
  name. A field that a spread record leaves out keeps its earlier value, and so
  does one that is `undefined` there, because a record does not tell the two
  apart. JavaScript would set the field to `undefined`.
  - `const { title = "none", ...others } = record` takes the default if the
    field is absent. A `null` stays `null`.
  - `Object.keys`, `Object.values` and `Object.entries` list the fields that the
    type of the record names and that have a value, in the order in which
    `JSON.stringify` writes them (LANG-141).
  - `Object.assign(target, patch)` changes the state or a stored row, and stands
    as a statement of its own. It evaluates the whole patch before it writes, so
    `Object.assign(row, { a: row.b, b: row.a })` exchanges two fields. LANG-19
    says what an absent entry does. With a record literal as its target it gives
    a new record.
- **LANG-156.** A function on a text costs what it reads.
  - `length`, a read by index, `at`, `charAt`, `charCodeAt` and `codePointAt`
    cost the same at every position of a text of any length. In a text with
    characters outside ASCII they cost a little more.
  - `slice`, `substring`, `startsWith` and `endsWith` cost in proportion to the
    length of the part that they copy or compare. `indexOf`, `lastIndexOf` and
    `includes` cost in proportion to the distance from the position where they
    start to the match, or to the end of the text. A loop that finds each line
    of a text with `text.indexOf("\n", start)` therefore reads the text once. A
    search for half of a surrogate pair reads the whole text.
  - `+`, `concat` and a template literal copy all their parts. A loop that
    appends to a text copies the text in each pass. An array with one `join`
    after the loop copies it once.
  - Every other function reads the whole text.
- **LANG-141.** `JSON.parse(text)` takes its type from the declaration that
  receives the result, as in `const page: Page = JSON.parse(text)`, or from
  `as`. The type is built from booleans, numbers, strings, `null`, literals of
  these, arrays, tuples, records, unions of scalars, and unions of records
  that a field with a string literal type tells apart. A `bigint` is refused at
  compilation, as is an `interface` in a union, which declares a row.
  - A value that does not match ends the event as `throw` does. In a derived
    value it is a fault, so that value is unavailable (VIEW-79). The
    message gives the place in the value, the declared kind and the kind
    found, for example `JSON.parse at items[3].count: expected a number,
    found a string`. It lists at most 8 declared values and has at most 500
    characters. A text that is not JSON gives the UTF-16 code unit at which
    reading stopped, counted from 1. The message repeats none of the text, and
    it carries the label of the text.
  - An object may hold fields that the type does not declare. They are not
    kept, so a pattern declares the fields it uses.
  - `JSON.stringify(value)` writes the fields of a record in ascending order
    of their names, because a record has no order of its own. Names that are
    array indexes come first, as in JavaScript. Absent fields are left out,
    and an absent element of an array or tuple is written as `null`.
    A value of a row type is refused, because it can be a reference to a
    stored row. The author copies the fields into a record. A value that can
    be absent as a whole is refused, because the result would not be a string.
  - A JSON `null` is read where the declared type has `null`, and only there
    (LANG-97). `null` for a field declared `note?: string` does not match.
  - One text has at most 1,048,576 UTF-16 code units, 4,096 entries in one
    array or object, 32 levels of nesting, and 32 MiB of values. The message
    for a larger one names these limits. The work follows the length of the
    text, the number of its values and the number of its field names, declared
    or not. A text that an event carries pays for its own length (CORE-111).
    One event can read 4,096 records with three short fields each with less
    than a third of its work, and 1,000 records with twenty fields each with
    about two thirds.
- **LANG-142.** `decode<T>(item)` checks one item of parsed JSON. The item has
  the type `unknown`, as in `const page: { items: unknown[] } =
  JSON.parse(text)`. The result is `{ status: "fulfilled", value }` or
  `{ status: "rejected", reason }`, the names that `Promise.allSettled` uses,
  so one item that does not match leaves the others usable.
  - `T` follows the rules for the declared type of `JSON.parse` (LANG-141), and
    the reason is the message that `JSON.parse` would give. The place in it
    starts at the item.
  - Both the value and the reason carry the label of the item. A branch on
    `status` depends on the item too.
  - An array inside a value that `decode` or `JSON.parse` returns cannot be
    changed. `value.slice()` gives a copy that `push` can change.
  - A value of type `unknown` keeps the JSON text that `JSON.stringify` would
    write for it. A record's fields are in the order of their names, and `-0`
    is `0`. `decode` and `JSON.stringify` are the operations that read it. It
    cannot be compared, stored, sent or shown, except that a value which can be
    absent is compared with `undefined`.
  - Only `JSON.parse` and `decode` make a value of type `unknown`. No other
    value converts to it, and it covers `null`, so a union does not contain it.
    The compiler applies these rules. A plan gives such a value the type
    `Opaque`, whose content no instruction but the two operations reads.
  - The work follows the length of the item's text. `JSON.parse` and `decode`
    each read it once, and the event pays for most of both (CORE-111). One event
    can decode and store about 2,900 items with 3 short fields each, or about
    700 with 20. Text outside ASCII costs more: with 12 Japanese characters in
    each of 20 fields, about 350 items fit. The handler's base pays for decoding
    an `unknown` value that `decode` returned.
- **LANG-143.** `Uint8Array` is the type of bytes. A function makes bytes from
  text with `Uint8Array.fromBase64(text)`, `Uint8Array.fromHex(text)` and
  `new TextEncoder().encode(text)`, and text from bytes with `toBase64()`,
  `toHex()` and `new TextDecoder().decode(bytes)`. Each gives the result that
  ECMAScript and the Encoding Standard define.
  - The options are constants in the call: `alphabet` for both base64
    directions, `omitPadding` for `toBase64`, and `fatal` and `ignoreBOM` for
    `TextDecoder`. Another option is a compile error that lists these.
    `lastChunkHandling` is not supported: `fromBase64` accepts missing padding,
    as the default `"loose"` does. `TextDecoder` reads UTF-8 only.
  - A `TextEncoder` and a `TextDecoder` are not values. The call is written on
    the new object.
  - Text that is not base64 or not hexadecimal, and bytes that are not UTF-8
    with `fatal: true`, end the event as `throw` does. The message names the
    conversion and what it expects, and repeats none of the text. In a derived
    value it is a fault, so the view that reads the value is unavailable.
  - The result carries the label of the source, and so does the message.
  - A text has at most 1,048,576 UTF-16 code units. So one base64 text holds
    786,432 bytes, and one hexadecimal text 524,288. A conversion to a longer
    text is refused with that limit. The work follows the length of the source.
    An event that carries the source pays for decoding it (CORE-111), so a
    handler can decode a text of the longest length. Further work on the bytes
    comes out of the handler's own fuel, at up to about four units for each byte
    that is converted and stored.
  - `sha256(bytes)` gives the SHA-256 hash (FIPS 180-4) as 32 bytes. JavaScript
    offers this only as an asynchronous function, and a function of a pattern
    does not wait. It takes two units for each byte, so a handler can hash up to
    about 490,000 bytes.
  - A field stores bytes in its row, and every reader of the field receives all
    of them. `BlobRef` (LANG-124) is the type for a file that a person picks.
- **LANG-144.** `htmlToMarkdown(html)` converts the visible content of an HTML
  document or fragment to CommonMark text, with the tables and strikethrough
  of GitHub's dialect. It accepts any string, however malformed, and has no
  options.
  - It reads the tags as the HTML standard's tokenizer does, and keeps text,
    bold, italic, struck and code text, links, images, headings, paragraphs,
    line breaks, rules, quotes, lists and preformatted text. Text that
    Markdown would read as formatting is escaped. Markdown has no raised or
    lowered text, so `10<sup>3</sup>` becomes `103`.
  - It leaves out scripts, styles, comments, templates, `noscript`, form
    fields, drawings, media and embedded frames, elements with the `hidden`
    attribute, a `dialog` that is not `open`, and elements whose own `style`
    hides them. It keeps the text of a button. It reads no style
    sheet, so content that a page hides in another way is kept. It does not
    find the main content of a page, and it is not a filter for text that
    tries to mislead a reader or a model.
  - A table becomes a Markdown table when its first cell is a `th`, and its
    first row has several cells and none of them holds a heading, a list, a
    quote, preformatted text or another table. The cells of another table are
    paragraphs, because mail and older pages use tables for layout. A cell in
    Markdown is one line, so these elements, paragraphs and rules become text
    in the rows of such a table. Where a cell takes several columns or rows,
    empty cells keep the others in their places, for the first 64 columns.
  - A space is added beside bold, italic, struck or code text where Markdown
    would otherwise not see the end of it. Code text that a reader of Markdown
    could take for a link becomes ordinary text. A link around several blocks
    stays on the first one.
  - A link or image keeps its address if that is relative or has the scheme
    `http`, `https`, `mailto`, `tel` or `cid`. Otherwise only its text is
    kept. A relative address stays relative. An image at most one pixel wide
    or high is left out.
  - The work and the memory follow the length of the text. Elements nested
    deeper than 256 levels keep their text and lose their formatting. An end
    tag there can end an outer element of the same name. A line is indented by
    at most 16 quotes and list items. A result longer than 1,048,576 UTF-16
    code units is a fault.
  - An event pays for reading the text that it carries (CORE-111). The fuel of
    the handler's base pays for the result, once to write it and once to store
    it, which is enough for about 450,000 bytes of Markdown.
  - The browser build leaves the function out, because it would take about 58 KB
    of the size limit (CORE-17). So only a handler can call it, and a call in a
    view, a derived value or an event that a view sends is a compile error. The
    server alone runs such a handler, and the browser shows the result when that
    arrives. The server keeps no `PerSession` state, so it is also a compile
    error if such a handler changes any.
- **LANG-148.** `parseMail(raw)` reads the bytes of one mail message, as
  RFC 5322 and MIME define it, and gives a `Mail`: its headers, addresses, date,
  subject, identifiers, text, HTML and attachments. It accepts any bytes and has
  no options.
  - `headers` lists each header in the order of the message, with its lines
    joined and its encoded words decoded. `subject` and `date` are the first
    header of that name, and `messageId` comes from the first one that can be read. The address lists and
    the lists of identifiers collect every header of their name. A text from a
    header has a space in place of each control character, such as a line break
    in an encoded word.
  - The identifiers are those in angle brackets, without the text around them.
    In a header without brackets, a word that is alone or holds an `@` is one.
  - An address list holds the members of each group without the group's name,
    which ends in a colon where a semicolon ends the group. Its addresses are
    written as in the message, and comments are left out.
  - `date` is the text of its header. `decode<Temporal.Instant>` reads the time
    in it (LANG-167).
  - `text` and `html` join the parts of their type that are neither attached nor
    named, in their order. Their lines end in a line feed, and a paragraph that
    the sender split over several lines stays split. Every other part is
    in `attachments` with its bytes. That includes each part of an attached
    multipart, and a message inside the message, which another `parseMail` can
    read. `text` can be less than what a reader sees, such as the footer that a
    mailing list adds to a message in HTML.
  - The character sets are those of the Encoding Standard. Text that declares
    none or `us-ascii` has the encoding of its byte order mark. Without a mark
    it is UTF-8, or Windows-1252 if it is not valid UTF-8.
  - `filename` is what the message says and can hold a path. The sender of a
    message controls everything in it, also the address in `from`.
  - What cannot be read is left out or kept as it is written, and `problems`
    says so in a sentence for a person. The sentences are not an interface.
  - Multiparts are followed 8 levels deep. A message can have up to 4096
    parts, each header block up to 4096 headers and each address or identifier
    list up to 4096 entries. A text is cut at 1,048,576
    UTF-16 code units, and a header ends before the line that would take it past
    1,048,576 bytes. The work and the memory follow the length of the message,
    and each value of the result counts toward the fuel and the memory of the
    run.
  - An event pays for reading the bytes that it carries (CORE-111). Bytes that
    the handler decodes from text, or reads from a field, come out of its own
    fuel. For example, a handler can read a message with 1,200,000 bytes of a
    base64 attachment directly from an event. When the handler first decodes
    the message from base64, the same budget covers about 500,000 bytes with
    a file or 300,000 bytes of text that it stores. The message structure and
    other work in the handler affect these sizes.
  - The browser build leaves the function out because of its tables of character
    sets (CORE-17). So the last rule of LANG-144 holds for it too: only a handler
    can call it, the server alone runs that handler, and the handler cannot
    change `PerSession` state.
- **LANG-165.** A pattern has a part of the standard `Temporal` object, with the
  names, the arguments and the results of the standard. It counts whole
  milliseconds, so finer digits of a text are dropped, and its calendar is that
  of ISO 8601. Any other member is a compile error that names it.

  | Type | Members |
  | --- | --- |
  | `Temporal.Instant` | `from`, `fromEpochMilliseconds`, `compare`; `epochMilliseconds`, `equals`, `add`, `subtract`, `toString`, `toZonedDateTimeISO` |
  | `Temporal.PlainDate` | `new` with year, month and day, `from`, `compare`; `year`, `month`, `day`, `dayOfWeek`, `daysInMonth`, `equals`, `add`, `subtract`, `until`, `since`, `toString`, `toPlainDateTime`, `toZonedDateTime` |
  | `Temporal.PlainDateTime` | `new` with the parts from year to millisecond, `from`, `compare`; the properties of a date, `hour`, `minute`, `second`, `millisecond`, `equals`, `add`, `subtract`, `toString`, `toPlainDate`, `toZonedDateTime` |
  | `Temporal.ZonedDateTime` | `from`, `compare`; the properties of a date and time, `epochMilliseconds`, `timeZoneId`, `offset`, `add`, `subtract`, `startOfDay`, `withTimeZone`, `toString`, `toInstant`, `toPlainDate`, `toPlainDateTime` |

  - A duration is a record of `years`, `months`, `weeks`, `days`, `hours`,
    `minutes`, `seconds` and `milliseconds`, all optional. A part that would have
    no effect, such as `days` for an instant, is a compile error, and so is a
    duration without parts. `until` and `since` give `{ days }`.
  - `from` takes a string, and a text that it cannot read ends the event as a
    `throw` does. It does not read an offset with a fraction of a second. There
    are no options: a day that a month does not have becomes its last day, and a
    local time that a zone skips or repeats is resolved as `"compatible"` says.
  - There is no `Temporal.Now`. A handler reads the time of its event from its
    context, and a view the start of a period.
- **LANG-166.** The four types can be the type of a field, an event, an input, an
  output or a local value. A plan and a stored row hold the plain value: a
  number of milliseconds since 1970 for an instant, a number of days since 1970
  for a plain date, the milliseconds that UTC would show for a plain date and
  time, and `{ instant, zone }` for a date and time in a zone. A caller outside
  a pattern sends and receives these values.
  - A field that held milliseconds can become a `Temporal.Instant` in the next
    version of a pattern without a change to its rows.
  - The plan does not record which of the four types a number stands for. When
    the next version changes a plain date to a plain date and time or to an
    instant, or back, the stored numbers stay and mean another date. The
    compiler cannot see this. Such a change needs a new field.
  - A number from outside can stand for no date, such as 0.5 or one beyond the
    years that the standard covers. Reading its text, its date or its zone ends
    the event as a `throw` does.
  - The compiler refuses each use in which the plain value would act unlike the
    object of the standard: arithmetic, `===` and `<` between two values, a value
    as a condition, `includes`, `indexOf`, `join`, `sort` without a comparator,
    `String`, a template literal, `JSON.stringify`, a child of an element in a
    view, and a key of a `Map` or `Set`.
  - A sort whose comparator returns `Temporal.Instant.compare(a.at, b.at)`, or
    the same for a plain date or a plain date and time, reads an index as
    `a.at - b.at` does.
- **LANG-167.** `decode<T>(text)`, where `T` is one of the four types, reads a
  text that may not be a date. The result has the form of LANG-142.
  - It reads the texts that `T.from` reads, with an annotation for the zone and
    one for the ISO calendar.
  - For `Temporal.Instant` it also reads the dates of mail (RFC 5322), in the
    current and the obsolete forms: without a weekday or seconds, with a day of
    one digit, a year of two or three digits, comments, folded white space, and
    `GMT`, `UT` or one of the North American zones by its letters. The RFC lets
    a reader treat any other letters as `-0000`, a time in UTC whose zone is not
    known, and so they are read here.
  - No other form is read, and no text of more than 200 characters.
  - There are three reasons: the text is no date of the type, it names an
    unknown time zone, or the zone does not have the offset of the text at that
    time. A reason does not repeat the text. It carries the text's label.
- **LANG-168.** Time zones come from the snapshot of the time zone database that
  the operation library pins ([Core execution](04-core-execution.md)), never
  from the host. A zone is named by its identifier, such as `Europe/Zurich`, in
  any case, or by an offset, such as `+05:30`. `timeZoneId` gives the name as
  the database writes it. An unknown name ends the event as a `throw` does, or
  gives the second reason of LANG-167. The snapshot follows the rules of each
  zone for all later years. It adds about 16 KB to the compressed browser build
  (CORE-82), for clocks in the zone of a reader or of a sender.

### The standard library

The compiler maps each supported method to an operation of the pinned
operation library ([Core execution](04-core-execution.md)). A method that is
not in this table is a compile error that names the method. The last column
lists the supported entries that the compiler still refuses. A test compares it
with the fixtures that the compiler refuses.

| On | Supported | Not supported | Not yet compiled |
| --- | --- | --- | --- |
| `string` | `length`, index, `at`, `charAt`, `charCodeAt`, `codePointAt`, `slice`, `substring`, `indexOf`, `lastIndexOf`, `includes`, `startsWith`, `endsWith`, `trim`, `trimStart`, `trimEnd`, `toLowerCase`, `toUpperCase`, `padStart`, `padEnd`, `repeat`, `concat`, `split`, `replace`, `replaceAll`, `match`, `matchAll`, `search`, `normalize`, iteration and spread by code point, `+`, template literals, comparison with `<` and `>` | `localeCompare`, `toLocaleLowerCase`, `toLocaleUpperCase`, `substr`, `anchor` and the other HTML methods, a `replace` or `replaceAll` whose replacement is a function (use `matchAll`) | |
| Regular expressions | Literals of the supported subset, with the flags `g`, `i`, `m`, `s`, `u`, and `v` (LANG-117); `test`, `exec`; use in `match`, `matchAll`, `replace`, `replaceAll`, `split`, `search` | Backreferences, lookbehind, and any construct without a time bound linear in the input; `new RegExp` on a value that is not a constant; `lastIndex`, and so `test` and `exec` on a named expression with the flag `g` | |
| `number` | Arithmetic, comparison, `Number(x)`, `Number.isFinite`, `Number.isInteger`, `Number.isNaN`, and `Number.isSafeInteger` (LANG-118), `Number.parseFloat`, `Number.parseInt` with a radix, `toFixed`, `toString` with an optional radix, `String(n)` | `toLocaleString`, `toPrecision`, `toExponential`, bitwise operators on `number` | |
| `Math` | `abs`, `ceil`, `floor`, `round`, `trunc`, `sign`, `min`, `max`, `sqrt`, `pow`, `hypot`, and `log`, `log2`, `log10`, `exp` through the operation library's own implementations | `random`, and any function whose result the operation library does not fix bit for bit | |
| `bigint` | Arithmetic within 64 bits, comparison, `BigInt(x)`, `String(n)`, `BigInt.asIntN(64, n)` | Mixed arithmetic with `number`, shifts beyond 63 bits | |
| `boolean` | `!`, `&&`, `\|\|`, `??`, `Boolean(x)` on a typed value | | |
| Local arrays | Literals, `length`, index, `at`, `push`, `pop`, `shift`, `unshift`, `splice`, `sort`, `reverse`, `fill`, `slice`, `concat`, `includes`, `indexOf`, `lastIndexOf`, `find`, `findLast`, `findIndex`, `findLastIndex`, `some`, `every`, `filter`, `map`, `flatMap`, `flat` to a constant depth, `reduce`, `reduceRight`, `forEach`, `join`, `toSorted`, `toReversed`, `toSpliced`, `with`, `entries`, `keys`, `values`, spread, destructuring, `Array.from` on an iterable of known type, `for ... of` | Holes, a `length` assignment, `copyWithin`, and methods on an array whose element type is not resolved | |
| Collections | Every read method of local arrays, with the same results; `push`, `remove`, and the insert and move methods; assignment to a field of an element | `sort`, `reverse`, `splice`, `fill`, `pop`, `shift`, index assignment, and any other method that would rewrite order or membership in bulk | `insertBefore`, `insertAfter`, `moveBefore` |
| Records | Literals, property read by a constant name, spread, destructuring, `Object.assign` with a typed patch, `Object.keys`, `Object.values`, and `Object.entries` on a record of known fields | A property name computed from a value, `delete`, getters, setters, and prototypes | |
| `Map` and `Set` | Local values created and used inside one function with scalar keys, including literal unions and row references. Both support `has`, `delete`, `size` and iteration in insertion order. A `Map` supports `get` and `set`, and a `Set` supports `add` | A `Map` key or `Set` element that requires object identity, such as an array, record, `Map` or `Set`. A `Map` or `Set` as a field type, or one that leaves the function that created it | |
| `JSON` | `JSON.parse` into a declared type at a boundary, with a refusal on a value that does not match; `JSON.stringify` of a typed value that holds no principal and no reference (LANG-141) | `JSON.parse` whose result type is not declared, a reviver, a replacer, and `JSON.stringify` of a value that holds a principal or a reference | |
| `Uint8Array` | `length`, `Uint8Array.fromBase64`, `Uint8Array.fromHex`, `toBase64`, `toHex`, `sha256`, and `new TextEncoder().encode(text)` and `new TextDecoder().decode(bytes)` for UTF-8 (LANG-143) | Index, iteration, `slice`, the other array methods, `===`, a place in `JSON.stringify`, `new Uint8Array`, `ArrayBuffer`, and a character set other than UTF-8 | |
| HTML | `htmlToMarkdown` (LANG-144), in a handler | A parsed document, and options that select elements or a dialect | |
| Mail | `parseMail` (LANG-148), in a handler | A message as it is written, and options that select parts | |
| Search | `searchText`, `nearest`, `embed`, and `toVector`, as [Search](15-search.md) defines them | Reading a vector's components by index, and an option that names an index, a tokenizer setting, or a number of candidates | |
| Dates | The context's coarse time and its day in UTC, `Date.now()` in a handler (the event's whole seconds times 1,000), `Temporal` (LANG-165), `decode` of a date (LANG-167), `new Date(ms).toISOString()`, and `Date.parse` of the ISO 8601 forms of ECMAScript and of the dates of mail (LANG-167). `Date.parse` is `NaN` for any other text, for a day that the month does not have, for a time without an offset, and for letters of a zone that RFC 5322 does not define | `Date.now` outside handlers, `Temporal.Now`, `new Date()` with no argument, and any method that reads the host's time zone or locale | |

A `for ... of` loop over a local array reads its length before each step and
visits elements appended during the loop. A `for ... of` loop over a stored
collection visits the rows the collection held when the loop started, so it
does not visit a row that its body adds. A loop that takes its work from an
array which its body extends can also use an index:
`for (let i = 0; i < queue.length; i++)`. An `Array.from` mapper over a
`Map` or `Set` cannot mutate that collection, including through an alias.

Whether a string is segmented by grapheme, and by which pinned Unicode
version, is an open question below.

### What is excluded

Each exclusion has a replacement in the language or outside it.

| Excluded | Why | What replaces it |
| --- | --- | --- |
| `async`, `await`, promises, timers | A function has run completely when its event ends, and a derived value has no time | An effect request and its response as a later event; a rule; a time bucket from the context |
| `Date.now()` outside handlers, `Math.random()` | A function's result follows from its inputs | The context's coarse event time and seeded random source in a handler; the context's date or time bucket in a derived value |
| `try`, `catch`, `finally` | A refusal ends its event | `throw` to refuse; an explicit test before the operation that could fail |
| `eval`, `Function`, dynamic `import()`, `Proxy`, `Reflect`, prototype changes | The call graph is closed | A sub-pattern chosen through a tagged union; a pattern installed as an instance; a pattern reference (LANG-86) |
| Classes with fields, inheritance, getters, setters, `this` | State is rows, and every value has a layout | Interfaces, records, and functions |
| Module-level variables that change | A function has no state outside its arguments | A field with a scope type |
| A property name computed from a value | Fields are known when the pattern is compiled | A collection of rows with a field to look up by; a local `Map` |
| `any`, unresolved types, unchecked casts, non-null assertions | Every value has a static type | A declared type and a decode at the boundary; narrowing |
| `never`, and a union whose records are told apart by a nested field or by a field that one of them forbids | A union has one tag, on its own records | A tag on the union's records; an optional field that the handler empties in the same event |
| A key built from strings, numbers, or principals | The system mints identity | A reference; a lookup among rows the code may read |
| A list encoded in a string | Arrays and records are in the language | An array |
| A numeric identifier for a relation, a field, or a label class | The system assigns them | Nothing. The compiler derives them. |
| A write from a derived value | A view has no effects on state | A handler; an event issued once (LANG-136) |
| Two interfaces for the rows of one collection, one with the policy types and one without, or an inherited field declared again with a policy type | A relation's policy is declared once (LANG-104) | One interface that holds the policy types, and the written type of the handler's `const` where TypeScript asks for it (LANG-102) |
| `satisfies` on a pattern's result, with a type that lists the view | The view is not an output | `pattern<Input, Output>(fn)`, which checks the result against `Output` (LANG-58) |
| Verbs returned in a nested record, or only on one path | A pattern's exports are one record | Verbs returned as properties of the result on every path, each making its own check of who acts |
| A wish that searches by a tag, a type, or a text, or that is written as a call | A wish names one export (DATA-92) | `Wish<T, From, Name>` on an input; a collection that the root exports, which the wisher filters |
| A `let`, an assignment, a loop other than `for ... of`, or a changed local other than a `Map` or `Set`, in a pattern function | Each `const` is one derived value, except where a loop fills a `Map` or `Set` (LANG-116) | A function at module scope that the pattern function calls; an aggregate written inside `map` |
| A value a view computes, bound into a handler's state | Everything a client chooses is in the event's type | An argument of the event, in the arrow form (LANG-56) |
| A handler exported for tests or repair only | Every verb is callable by a client | Seeding through the pattern's verbs; a migration |
| Code that holds a credential or waits on a network | A pattern does not wait | A connector, reached through a sink |
| Unrestricted browser code | The language is closed | A guest frame |
| Labels, and `break` or `continue` with a label | A jump leaves one loop or one `switch` | The inner loop in a function of its own, which ends with `return` |
| `for ... in` | It visits property names, and the names of a record are known when the pattern is compiled | `for ... of` over the array, or over `Object.keys(record)` |
| `var` | A name belongs to the block that declares it | `const` or `let` |
| Recursion with no end, or a loop with no end | Work is bounded | Fuel and a call depth. Recursion that ends is permitted (PLAN-44). An event that exhausts either is refused. |

### The language survey

The language is settled by writing the hardest existing patterns in it
before a compiler exists, as
[the language lane](../../history/plans/compiled-row-runtime/language-lane.md) of the
implementation plan sets out.

- **LANG-76.** Lunch Poll, a FabriChat room with its message rows, Home, and
  Topics are written in the language, each with a list of what it needed and
  what it could not say.
- **LANG-77.** A pattern that has to encode a list in a string, build a key,
  name a helper so that the compiler notices it, or state an authorization
  fact in an event is a finding against the language, and the language is
  changed.
- **LANG-78.** Each rewritten pattern passes the tests of the pattern it
  replaces, including the tests of who may act and who may see
  ([Lifecycle and migration](13-lifecycle-and-migration.md)).
- **LANG-79.** For each existing pattern, inventory the changes a rewrite
  requires per module. Count compiled rewrites in the
  [language census](03-compiler-and-plan.md#the-census).

## Failure modes this design rules out

| Failure | Prevented by | Found by | Evidence |
| --- | --- | --- | --- |
| The source language is a new set of declaration functions and operator chains, and no pattern reads as ordinary TypeScript | LANG-1, LANG-8, LANG-45, LANG-52 | T-LANG-1, T-LANG-2 | C-001, C-008, C-009, C-017, A-070 |
| A pattern cannot run or be tested as plain JavaScript | LANG-2, LANG-5 | T-LANG-2 | C-002, A-024, A-075 |
| A pattern takes no inputs, and a sub-pattern takes no arguments | LANG-58, LANG-59 | T-LANG-12 | C-003 |
| A sub-pattern applied per row cannot keep state of its own | LANG-54 | T-LANG-13 | C-004 |
| Handlers have no arrays or records, so lists and identities are passed as encoded strings | LANG-9, LANG-35, LANG-77 | T-LANG-1, T-LANG-5 | B-004, C-005 |
| A scan with a literal limit is treated as complete, and the rows past the limit are left | LANG-39 | T-LANG-8 | B-007, C-006 |
| The language has its own function names where JavaScript has a method | LANG-1, the standard library table | T-LANG-3 | C-007 |
| An author assigns numeric identifiers to relations and label classes | LANG-7 | T-LANG-1 | C-010 |
| A row's identity is a string the pattern or the client supplies, and a composite key is rebuilt by hand in two encodings | LANG-3, LANG-10, LANG-38 | T-LANG-6 | B-006, C-011, A-023 |
| A create handler given an existing identity overwrites the row that has it | LANG-37 | T-LANG-6 | B-015, B-016 |
| A statement's key omits its issuer, so a second issuer overwrites the first, or one sender replaces another's row | LANG-15 | T-LANG-7 | B-017, B-018 |
| A handler takes the author, the time, a sequence number, a profile, or a clearance from its event | LANG-32, LANG-33, LANG-34 | T-LANG-9 | B-012, B-013, B-014, C-012 |
| A handler that changes rows or access has no statement of who may call it, or is a maintenance operation any client can call | LANG-27, LANG-30, LANG-42 | T-LANG-9, T-LANG-10 | B-019, B-020 |
| Holding or knowing an identifier gives access to what it names | LANG-10, and D6 through [Data model](05-data-model.md#references) | T-DATA-3 | B-021, B-022 |
| A per-user value is written into a shared relation | LANG-12, LANG-13 | T-LANG-11 | B-023, B-134, C-013 |
| A write refers to a row that does not exist, or a removed row's dependents stay and attach to a later row | LANG-10, LANG-44 | T-LANG-6 | B-024, B-025 |
| A handler keeps a derived index by hand, and it goes stale | LANG-51 | T-LANG-14 | B-026 |
| Authorization logic is copied between handlers because helpers cannot read and write | LANG-43, LANG-73 | T-LANG-4 | B-027, B-005 |
| Three numeric representations share the type `number`, and a mixed operation has no defined result | LANG-67, LANG-68 | T-LANG-3 | B-001 |
| A value of unresolved type is compiled | LANG-4, LANG-69 | T-LANG-4 | B-002 |
| An absent row, a field with no value, and a field left out of an update are not told apart | LANG-17, LANG-18, LANG-19 | T-LANG-5 | B-003 |
| Several order keys are packed into one number, and the order breaks at size | LANG-50 | T-LANG-14 | B-008 |
| A view is said to have no clock and is given one | LANG-47 | T-LANG-15 | B-009 |
| A pattern cannot be given a query as an input | LANG-60, LANG-61 | T-LANG-12 | B-010 |
| A message type added after a room shipped has no place in the room | LANG-62, LANG-63 | T-LANG-12 | B-011 |
| An author has to learn fuel limits and handle operations | LANG-7 | T-LANG-1 | C-015 |
| A consumer restates a provider's fields, and a pattern file changes the language's types | LANG-22 | T-LANG-12 | C-016 |
| Every example opts out of the restrictive policy default, so the default is untested | LANG-29, LANG-31 | T-LANG-10 | C-014 |
| Authorization is a fixed list of host checks that grows with each application | LANG-30 | T-LANG-10 | C-018 |
| A policy clause cannot state alternatives or an expiry, three writer declarations become one flag, and an integrity requirement is a bare string | LANG-23 to LANG-27 | T-LANG-10 | B-055, B-056, B-057 |
| A policy type's meaning depends on the spelling of a pattern's own alias | LANG-28, LANG-74 | T-LANG-4 | B-031 |
| An effect or a write is reached through a helper and nothing reports it | LANG-46, LANG-73 | T-LANG-4 | B-113 |
| A durable write made from reactive code has no place in the language | LANG-46, LANG-51, the exclusions table | T-LANG-14 | B-114 |
| The supported language equals what the example patterns happen to use | LANG-6, LANG-76, LANG-77 | T-LANG-1 | C-039 |
| A rewritten pattern lets a person act who could not act in the original | LANG-78 | T-LANG-16 | B-131 |
| Two sub-patterns cannot share one writable field | LANG-16, LANG-59 | T-LANG-12 | B-132 |
| A member is stored as the text of an identifier or as a copy of a name, because a row has no type for a principal, and a serializer turns a principal or a reference into text | LANG-81, and the `JSON` row of the standard library table | T-LANG-17 | D-028 |
| Controls sit in a list that is sorted by the value they change, so a card moves under the pointer when a vote is counted | The bakery example keeps the ranked list apart from the cards | T-LANG-17 | D-029 |
| A derived value is specified as plain JavaScript over the rows a viewer may read, which drops withheld contributors everywhere and compares strings by code unit | LANG-2 | T-LANG-2 | D-026 |

## Tests

- **T-LANG-1. The survey compiles.** The four workload patterns type-check
  against the authoring types with the ordinary TypeScript compiler and pass
  the checker with no report. A scan of their source finds no key built from
  strings, no list encoded in a string, no numeric identifier, and no fuel
  or handle operation.
- **T-LANG-2. Plain evaluation.** Generated functions over scalars and
  arrays give in a handler and in a live view what a JavaScript engine gives
  for the same arguments. After every event of a generated sequence,
  generated queries over a stored collection give a viewer what a JavaScript
  engine gives over arrays that had the same changes.
- **T-LANG-3. The standard library.** For every row of the table, each
  supported method has a fixture whose result under the engine equals its
  result in a JavaScript engine, and each unsupported method has a fixture
  that fails to compile with a diagnostic naming the method. The numeric
  fixtures include a mixed `number` and `bigint` operation, which fails to
  compile, and `1 + 0.5`, which gives `1.5`. They include `count < 10n`
  and `count === 10n` over a stored `bigint`, a comparison of a `bigint`
  with `10`, which fails to compile and offers `10n`, and each of the
  four tests of LANG-118 over a stored `number`, over a computed one,
  over not-a-number and both infinities, and over `undefined`. The
  regular-expression fixtures include `/^\p{RGI_Emoji}$/v` over a keycap,
  a flag, a family joined by zero-width joiners, a skin-tone modifier,
  two emoji in a row, a lone regional indicator, and a letter, a class
  difference and an intersection, and a literal with `u` and `v`
  together, which fails to compile.
- **T-LANG-4. Typing.** Fixtures for `any`, an unresolved type, an unproved
  cast, a non-null assertion, a captured variable assigned after capture, a
  call that does not resolve, and a derived value that reaches a write
  through two levels of helper each fail to compile at the stated location.
  A fixture that renames every helper and type alias and reorders every
  declaration compiles to a plan with the same behavior.
- **T-LANG-5. Absence.** A lookup that finds nothing, a row whose optional
  field holds no value, a row whose field holds zero and the empty string,
  and an update that omits a field are four fixtures with four different
  results, through an outer join as well as directly. `mine?.note` gives
  absence for the first two, `null` for a `note` that holds it, and a check
  of `mine` tells the first two apart.
- **T-LANG-6. Identity.** No fixture can create a row under an identity it
  chose. Creating twice gives two rows. After a row is removed and another
  is created by the same handler, nothing that referred to the first refers
  to the second. A handler given a typed order number finds the order or
  finds nothing.
- **T-LANG-7. Statements.** Two principals who rate the same flavor hold two
  rows. Neither can change or remove the other's. The `issuer` a handler
  tries to set is rejected by the compiler.
- **T-LANG-8. Completeness.** A handler that clears 10,000 rows clears all
  of them or is refused and clears none. No fixture can leave part of a
  collection processed without an error.
- **T-LANG-9. The event proves nothing.** For each workload verb, an event
  that names another principal, another author, a time, a sequence number,
  or a clearance in its body has no more effect than the same event without
  them.
- **T-LANG-10. Policy.** "Either of two tasters, until Friday" compiles to
  one clause with two alternatives and a separate expiry. Authorship, the
  represented principal, and the authorized writers compile to three
  declarations. An integrity requirement with four parameters reaches the
  plan with four. A policy given through a constant that does not resolve
  fails to compile. A policy type under a local alias compiles to the same
  policy, and a pattern-local type with a policy type's spelling compiles to
  none. Each policy type is exercised at each value, including the
  restrictive default of a row-set read.
- **T-LANG-11. Scope.** With two tabs of one user and a second user: a
  draft typed `PerSession` stays in its tab, a preference typed `PerUser`
  follows the user and is not visible to the second user, and a shared field
  reaches both. A handler that copies the preference into a shared field
  compiles, and fails to compile once the preference's field declares a
  policy that the shared field's does not admit.
- **T-LANG-12. Composition.** One consumer, unchanged, reads from two
  providers that store their rows differently and pass it a query. Two
  sub-patterns passed the same field each see the other's write. A card
  pattern installed after a room was compiled is listed, quoted, and shown
  through the minimum interface, and removed again without rebuilding the
  room.
- **T-LANG-13. Rows with state.** A sub-pattern with a `PerSession` flag and
  a handler, applied in a `map`, keeps each row's flag through a reorder, a
  filter that hides and shows the row, and a reload.
- **T-LANG-14. Derived, not written.** Editing a note that mentions two
  orders changes the derived list of mentions with no handler writing it. A
  board ordered by two fields keeps its order with 1,001 rows. A fixture
  whose derived value writes fails to compile.
- **T-LANG-15. Time.** A derived value that calls `Date.now()` fails to
  compile. One that reads the context's date or a period changes when the
  date or the period changes and at no other time.
- **T-LANG-16. Parity.** Each rewritten workload pattern has tests of the
  behavior it keeps from the pattern it replaces, run headlessly and through
  the rendered controls (LIFE-39).
  The first case is a poll in which a person who has not joined cannot vote.

- **T-LANG-17. Principals and stable lists.** A row type with a `Principal`
  field compiles. Reading the principal as text, building one from a
  string, and `JSON.stringify` of a value that holds one or holds a
  reference are each compile errors. In the bakery example, a vote that
  changes the ranking moves an entry of the ranked list and moves no card.
- **T-LANG-19. Pattern references.** A host that names no card pattern
  stores a bound reference, passes it through a second pattern, and makes
  two instances from it. Binding
  a bound input, calling a reference with an input missing, and passing a
  pattern whose exports lack a field of `Output` each fail to compile, with
  the input or the field named. A row's reference applied as an element
  has state per row.
- **T-LANG-24. A slot.** A composer pattern has an input typed
  `PatternRef<{ text: Writable<string> }, { title: string }>`. It applies
  the input as an element outside any list and reads `title` from a call
  of it. Two hosts bind two editor patterns to the input, and the
  composer's plan is the same bytes for both. Each editor keeps a
  `PerSession` flag, and two sites that read the one reference keep
  separate flags. A host changes its binding to the other editor and
  back, and the first editor's flag is as it was left. An optional slot
  that nothing binds shows the host's fallback, and applying it with no
  narrowing fails to compile, as do an attribute the reference's `Input`
  lacks and an element with children. A reference to a plan that exports
  no `title` leaves that site unavailable with the reason `error` and the
  rest of the view drawn. The editor's handler writes `text`, and the
  write is refused at commit when the host passed the field with a
  requirement the editor's plan does not carry.
- **T-LANG-25. Whose profile.** A room's handler takes a profile
  reference and a principal in its event, and adds the member only where
  `principalOf(profile, "represents-principal")` is that principal. It
  refuses a profile that represents another principal, one that
  represents none, and one whose fields attest two. A profile kept in
  another person's space is read through its reference with the same
  results, and while that space cannot be reached the handler is not run.
  A view that shows `principalOf(message, "authored-by")` beside each
  message changes when a message is written again by another principal.
  `String(viewer)`, a template literal that holds a principal, and
  `JSON.stringify` of a row that holds one each fail to compile, and the
  diagnostic names the control that shows an identifier.
- **T-LANG-26. The viewer's own role.** A room's view shows a control
  where `myRole() === "owner"`. An owner and a writer who read one
  instance are sent different values for it, and the writer's frame holds
  nothing of the owner's. A grant that raises the writer to `owner` shows
  the control on the connection that is open. A conditional control, a
  disabled control, and a guest frame input that depend on `myRole()` each
  carry the space's label for a `reader` or higher, so clicking the
  control commits a space-scope write (including a reviewed write with
  captured arguments) and the guest renders and sends space-scope events.
  A list of ten rooms in ten spaces shows `myRole(room)` for each, labeled
  with each room's space for a `reader` or higher (and refused if written
  into another space that cannot read it) and confidential to the viewer
  alone for a `sender`; a room in a space where the viewer has no role
  reads as `refused`, in equal bytes with a room whose space was deleted.
  A writer can also update session state from a role-dependent button.
  A sender's role, a refusal, and a role read from a space with a narrower
  audience cannot flow into an ordinary shared field of the room.
  A call in a handler and one in a rule fail to compile.
- **T-LANG-28. Presence in the language.** A board declares a pointer typed
  `Presence`. With two tabs of one person and a second person, a view over
  `present` shows three entries, two with one principal, and each tab's own
  entry is marked `own`. A handler that writes only the pointer compiles to a
  handler that sends no event. A drop handler that writes an item's position
  and the pointer compiles to one event. A field with a default gives each
  session an entry with no handler. Each of these fails to compile: a write to
  another session's value, a collection or a blob reference in the record, a
  write policy that names a handler, and a read of `present` in a rule, in
  an export,
  and in a handler that writes a stored field.
- **T-LANG-29. A guest declared.** A board declares a guest with two inputs,
  two verbs, one presence member, `self`, `participants`, and the grant
  `"gamepad"`, and places it once. The plan holds one guest node with those
  bindings, that grant, and the hash of each file. Each of these fails to
  compile: an attribute the contract does not name, a required input with no
  attribute, a verb bound to a handler of another event type, a presence
  member bound to a field of another type, `self` on an element whose contract
  has none, a `self` value with no `principal`, a file the bundle does not
  hold, a grant other than the three, a `cf-iframe` element in a template, and
  a guest whose input is a note confidential to its viewer and whose one verb
  writes a field of the space, where the diagnostic names the note and the
  field. With the contract's `self` removed and nothing else changed, the
  guest node states no `self`. The guest's source, compiled against the same
  contract, fails to type-check where it reads an input the contract lacks.
- **T-LANG-30. Issued once.** A pattern lists tasks and, for each, calls
  `once` with a verb that stamps the task, and `agent` with the task's text.
  Adding three tasks sends three events and starts three runs, with no view
  read. Changing a task's text sends nothing and starts nothing. Changing a
  task's key sends one more. A task whose event is `undefined` sends nothing
  until a write makes it a value. The value of each call reads pending and
  then the result, and a refused event reads as an error and is not sent
  again. Each of these fails to compile: `once` in a handler, an event that
  reads a session-scope field, an event that reads a presence field, a verb
  argument that is not a verb reference, and a key that holds a collection.
  The plan of the pattern holds, for each call, a derived value, a marker
  relation, and a rule that has the issue's principal, and holds no request to
  a non-repeatable sink in a derived value. A space-scope call whose event
  reads a field of the user scope fails to compile, and the same call with
  `PerUser` around its result type compiles to an issue in the user scope.
- **T-LANG-31. Links, opening, and the title.** A pattern lists rooms, each as
  an `a` whose `href` is the room's row, shows a bookmark as an `a` whose
  `href` is the bookmark's string, exports a verb that returns `open` of a
  room it adds, and gives `[TITLE]` from a field. Its plan holds one hole of
  the inside-link class over a reference, one hole of the outside-link class
  over a string, a verb whose result type is `Opened`, and an output of the
  kind `title`. The verb's result is the room, and the
  title reads as the field and changes with it. Each of these fails to
  compile: a `target` and a `rel` on an `a`, an `href` that is a number, an
  `href` that is a verb reference, an `action` on a form, `open` in a derived
  value, `open` of a string, `open` that is not the operand of a `return`, a
  `[TITLE]` that is a number, and `[TITLE]` in a written type.
- **T-LANG-32. Matches.** A helper reads a match by number, by name, with `at`
  and by destructuring, in a handler and in a view, and gives what JavaScript
  gives for a text with the match, with a group left out, and with no match.
  Each of these fails to compile: a group that the literal lacks, by number
  and by name, a computed number, a group that a match can leave out where a
  `string` is needed, a match in a field, `matchAll` without the flag `g`, and
  `test` on a named expression with it.
- **T-LANG-18. Kept collections.** `Kept` on a `flatMap` and on a join
  compiles, and gives the same values with the type and without it. `Kept`
  on a value that is not a collection, on a stored collection, on a
  collection that reads the viewer, a session-scope value, or the context's
  date, and on one that holds a sum over `number` is each a compile error
  that names the reason.
- **T-LANG-20. Agreement with TypeScript.** The check runs over every
  fixture of this module's tests and of
  [Compiler and plan](03-compiler-and-plan.md#tests)'s, the four workload
  patterns, the chat extensions, and programs from the generator of
  T-PLAN-1. Where the compiler accepts a module, the TypeScript compiler,
  under `strict` and against the declarations in `base/pattern-language/`,
  reports no error. The type TypeScript gives each exported declaration,
  each derived value, and each handler's event and state, mapped to a plan
  type by the table of LANG-100 in the test's own code, equals the type in
  the compiler's plan. The names the authoring package exports, each with
  its kind and its number of type parameters, and the members it declares
  on collections, rows, and field references, equal those the compiler's
  table prints (PLAN-5), in both directions. Each component the table
  lists is one that `runtime/ui` registers, with the attributes the table
  gives it.
- **T-LANG-21. Types and inference.** Each rule of LANG-100 to LANG-110
  has a fixture the compiler accepts and one it rejects with "Unresolved
  type" or "Type error" at the stated location. The rejected fixtures
  include each excluded form of type; an intersection of a string with a
  record, one of a record with a union, and one of two records that give
  one field two types; an object literal assigned to a field of a row
  type; a collection of one interface given where a collection of another
  with the same fields is expected; a record added to a collection of an
  interface that declares a verb; a field whose policy type is written
  outside its scope type; a call of `pattern` with one type
  argument, and one whose function's first parameter has no written
  type; a parameter with no written type; an empty array literal that no
  expected type reaches; a function that calls itself with no written
  result; a generic call whose matching leaves a type parameter open,
  which compiles once the argument is written; an object literal with a
  field its expected type lacks; an array assigned to a mutable array of
  a wider element type; a read after a narrowing was ended by an
  assignment, by a write, and by a call of a helper that writes; an
  overload declaration; `never`; a union of records told apart only by
  a field nested in each; a pattern function whose two `return`
  statements give different fields; a verb in a record nested in a
  pattern's result; `[UI]` in a written type; a field typed
  `JSX.Element`; an interface that declares an inherited field again
  with another type; `enum`; and a pattern function that holds a counted
  `for` loop, one that holds a `let`, and one that calls `push` on a local
  array, each reported with its rewrite. The accepted fixtures include an
  intersection of two records, which has the plan type of the interface
  that extends both, a tagged union one of whose members has two
  literals as its tag, narrowed by each literal and read for a field
  every member declares before any narrowing, a row and an instance each
  added by reference to one collection of an interface that both
  provide, a pattern function that fills a local `Map` in a `for ... of`
  loop, one that calls a module-scope function which fills a local `Map` in
  a loop and returns an array, a view value held in a
  `const` typed `JSX.Element | undefined`, a handler whose state holds a
  field with a policy type that names the handler, with the handler's
  `const` given its written type, a pattern with a written
  `Output` whose result also has a view, and a pattern declared by its
  function's parameter, whose outputs have the type of the function's
  result. Each accepted fixture gives the value a JavaScript
  engine gives.
- **T-LANG-22. Verb references.** A host applies a kind and binds, as one
  of its inputs, a handler applied to one message and one participant.
  The kind's button sends through that input, and the event acts on that
  message for that participant. An event a client sends to the same input
  with other state in its arguments acts on the same message. An event
  attribute bound to an arrow function that calls a verb reference sends
  the arguments the arrow computes. An element whose event attribute is
  `canMove ? move : undefined` sends no event while the condition is
  false, and an event a client sends to that handler then is admitted
  and refused by the handler's own check. A verb reference as a field of a row
  type, as part of an event's type, and called in a derived value each
  fail to compile, as do a handler applied in a view to a value the view
  computes and one applied to a spread of a local record.
- **T-LANG-23. Wishes.** The tasting sheet compiles, and its plan states
  two wishes with their sources and names. These fail to compile: a wish
  on a field of a row type, a wish whose name is not a string literal, a
  wish from `home` with a scope type, and a view that reads a wished
  collection as rows with no account of a refusal (XSPACE-39).

- **T-LANG-27. Lookups and groups.** A handler that looks up each of
  1,000 records by a field, changes the row it finds, and creates a row
  for a record it does not find reads 1,000 index ranges and no other row,
  at 1,000 rows and at 1,000,000. The three expressions of LANG-127 and
  LANG-128 compile to the operators of the lowering table with no `Apply`,
  and each gives the value its plain evaluation gives, on generated rows
  that include empty groups, groups whose rows tie in the order, and a
  group with every row.

## Interfaces to other modules

- [Compiler and plan](03-compiler-and-plan.md) implements this language:
  the checker, the lowering, and every diagnostic.
- [Core execution](04-core-execution.md) implements the operation library
  that the standard library table maps to, and the fuel that bounds a
  function.
- [Data model](05-data-model.md) defines references, identity, scopes,
  collections, instances, and state owned by a row.
- [Queries, views, and rules](07-queries-views-and-rules.md) defines the
  operators a derived value becomes, and rules.
- [Labels and policy](08-labels-and-policy.md) defines what the policy types
  decide and how a write through a reference is admitted.
- [Client and rendering](09-client-and-rendering.md) defines templates and
  how components bind.
- [Effects and agents](10-effects-and-agents.md) defines effects, dialogs,
  and agents.
- [Search](15-search.md) defines the search functions and the `Vector`
  type.
- [Lifecycle and migration](13-lifecycle-and-migration.md) defines what a
  change to a row type does to stored rows, and parity of a rewrite.

## Open questions

- **Binding by position.** JavaScript's own `bind` binds leading
  arguments, and a pattern takes one record. Whether the survey keeps the
  name or picks one with no existing meaning is open.
- **A value that is passed and not read.** A pattern that routes or lays
  out values it has no need to read still holds them as readable values or
  as references it can compare. A wrapper type, `Opaque<T>`, would let it
  store and pass a value or a reference with no read and no `===`, checked
  by the compiler and the verifier. It is not designed, and what label such
  a handle carries is a CFC question.
- **The spellings of the added names.** `Statement`, `issuer`, `remove`,
  `Writable`, and the collection's insert and move methods are placeholders.
  The survey settles them.
- **A comparison function for strings.** JavaScript's only function that
  compares two strings is `localeCompare`, which is excluded. A comparator
  can be written with `<` and `>`, which compare by code point (LANG-75).
  Whether the language adds a `compare` function is for the survey.
- **Graphemes.** Whether segmentation by grapheme is in the standard
  library, through `Intl.Segmenter` with a pinned Unicode version, depends
  on whether the workload patterns need it.
- **Whether a cost notice has to be acknowledged in source.** LANG-49
  reports it. Requiring an acknowledgment would add a name to the language.
- **Work over a whole large collection.** LANG-39 refuses an event that
  cannot finish. Whether the language gives a direct way to write the
  cursor form is for the survey.
- **Write-once fields.** Whether a type can declare a field that is set when
  its row is created and never changed is not decided.
- **How much of TypeScript's inference the rules cover.** LANG-99 rejects
  what its rules cannot type, where TypeScript would infer a type. Each
  "Unresolved type" that the survey's patterns and the rewrites report on
  code TypeScript accepts is recorded, and a rule is added where the
  record shows a general need (LANG-6).
- **A language that is too small.** When a construct is missing, authors
  write around it, and the code written around it costs more than the
  construct would have. The four workload patterns are the first check, and
  each later rewrite is another. A rewrite that needs something the
  language lacks stops and brings the need here.
