# Row pattern compiler

This compiler checks TypeScript against the existing pattern authoring types and
lowers a small subset into the local row engine's verified plan format. It never
evaluates the source while compiling.

Compile the public message-count fixture from the repository root:

```sh
deno task --cwd base/pattern-compiler compile test/fixtures/public-message-count.ts
```

The source declares the row schema, handler, and view in TypeScript. The
compiler resolves the authoring functions through their TypeScript symbols,
derives the storage schema from the declared types, and translates an append to
a row write. The engine supplies issuer and request identity. The source's
viewer-specific count lowers to a row query constrained to the current viewer.
Per-user statement tables restrict reads to the issuer. A separate fixture saves
drafts through a conditional append and verifies that other viewers cannot read
them.

Run the compiler tests and verify the compiled examples against JavaScript and
the two engine builds:

```sh
deno task --cwd base/pattern-compiler test
cargo build --locked --manifest-path runtime/core/Cargo.toml -p commonfabric-core-engine
cargo build --locked --manifest-path runtime/core/Cargo.toml -p commonfabric-core-wasm \
  --target wasm32-unknown-unknown --profile wasm-release
deno run --frozen --allow-read --allow-env \
  --allow-run=runtime/core/target/debug/commonfabric-core-engine \
  base/pattern-compiler/test/run-native.ts \
  runtime/core/target/debug/commonfabric-core-engine \
  runtime/core/target/wasm32-unknown-unknown/wasm-release/commonfabric_core_wasm.wasm
```

The last command accepts the native executable alone for a native-only run. The
harness runs the checked-in fixtures as ordinary JavaScript over the rows each
viewer can see and compares the views and rows with native results after each
event. With the WebAssembly build supplied, it also compares each raw response
across the two engines. It does not load arbitrary source as JavaScript.

The source checker and corpus census use `createPatternBatch()` to reuse
TypeScript's diagnostics for its standard library between independent modules.
Each root and its authored imports are resolved and checked again. Ordinary
single-pattern compilation uses a fresh program.

## Query inputs

A module-local read pattern can take a query along with a scalar input.
[Route board](../../row-patterns/samples/route-board.ts) applies the same
results pattern to public departures and issuer-only reminders. Each binding
supplies an arrow of the form
`(key) => relation.filter(row => row.field ===
key)`. The window inside the
results pattern calls that query with the current viewer’s saved route, then
sorts, limits, and projects the results. The verified row query reads the
provider relation under the current viewer’s authority, so two viewers can
select the same route and see different reminders.

The compiler accepts a statically resolved provider relation and one or two
declared scalar equalities in these bindings. Consumers call them inside an
explicit sorted window of at most 4096 rows. The installed host recognizes views
composed of these windows when they sort by ascending row key and obtain the
equality value from an authorized point read. The host seeks the parameter and
reads only each authorized window through SQLite indexes.

[A route board with a default](../../row-patterns/samples/route-board-captured.ts)
binds named query closures and forwards them through another read pattern. A
closure can capture an immutable scalar as the fallback in
`row.field === (parameter ?? fallback)`. A missing parameter selects the
fallback. A present value, including an empty string, keeps its ordinary
meaning. For a verified authorized point read and matching literal fallback,
SQLite uses the same bounded equality seek. This form adds no operator binding.

[Services by route](../../row-patterns/samples/route-board-composite.ts)
combines two declared fields through ordinary `&&`. The host reads both
parameters from one authorized snapshot and uses a composite index with the
caller’s issuer scope where required. The same pattern’s handler sees its staged
write through the ordinary relation overlay before a compound precondition can
commit or roll back. Only the prepared view uses the composite seek.

[Route headline](../../row-patterns/samples/route-headline.ts) uses
`rows.find(row => row.route === route)?.caption ?? "No departure"` and can hold
the selected row in a local. On a keyed `LocalRelation`, duplicate matches
select the first visible row in canonical row-key order. The prepared host
recognizes a String or Integer equality on an authorized point parameter and
loads at most one matching source row. The ordinary evaluator uses the same
order when it needs to examine the available rows. The compiler accepts scalar
fields and an explicit scalar fallback for a missing row.

[Thread window](../../row-patterns/samples/thread-window.ts) filters visible
rows, sorts by their recorded time, projects keyed cards, and takes the first
three. Stable ties follow the keyed relation's canonical order. For
`toSorted(...).map(...).slice(0, limit)`, the projection may select or rename
row fields, preserve identity with `rowKey(row)`, or add a literal. The compiler
can then take the prefix before evaluating the projection. The installed host
can combine up to two scalar equalities with a bounded integer order, using the
caller's authorized point input and literal conditions such as `!row.removed`.
Public and issuer-only results use the same lowering. Unsupported prepared
shapes keep ordinary verified evaluation.

[Tab draft](../../row-patterns/samples/tab-draft.tsx) declares
`PerSession<Writable<Default<T, Value>>>` fields and changes them with ordinary
typed handlers. A pattern can own up to sixteen tab-local String, Integer, or
Boolean scalars in this subset. The installed host verifies the client plan and
its plain-display template. It serves an inert durable plan and supplies the
client plan on the first screen. The browser runs the local handlers and the
reactive view with the shared Wasm core. Browser document memory holds the rows.
Reloading or switching principal resets them independently of the durable
browser session cookie. An authenticated first frame contains the initial view
for a session-only pattern. The browser fetches Wasm when the first local action
needs it and preserves the local values during in-document navigation.

[Tab board](../../row-patterns/samples/tab-board.tsx) adds an ordinary public
keyed collection and filters it with a tab-local choice. The compiler splits
verbs by storage scope. The host supplies an authenticated public row frame, and
subscriptions refresh those inputs as durable writes land. Each tab applies its
own choice in Wasm. On first open, the host evaluates the tab's default choice
using only that actor's projected public rows. The browser fetches Wasm when a
local action or a changed public input requires evaluation. Reader sessions can
use local controls. Durable forms have static control structure and accept
explicit form input or fixed literals.

Both versions use a separate installation. A mixed plan can supply up to four
public relations, at most 100 rows per relation and 64 KiB per frame. An
oversize result is refused with no truncated fallback. Protected inputs, local
inputs to rules, effects, and trusted or non-display sinks are outside this
subset.

Run
`python3 -B runtime/core/server/tests/tab_draft.py /path/to/commonfabric-row-server --browser`
or
`python3 -B runtime/core/server/tests/tab_board.py /path/to/commonfabric-row-server --browser`
to exercise independent same-cookie tabs and host restart.

[Tab send](../../row-patterns/samples/tab-send.tsx) reads a declared session
draft, writes an ordinary public row, and ends with an unconditional clear of
that same draft. The compiler lists the transferred string and emits a
client-only clear. Wasm applies the clear while the request is outstanding. A
refusal restores the earlier tab snapshot against the latest public frame. A
transport retry repeats the captured input with the same request ID. Server
admission treats the string as explicit writer-supplied input and retains a
request fingerprint for replay. The public message changes after authoritative
commit. Session rows stay in tab memory, which resets on reload.

This send path supports one text draft, an empty-string clear, and an ordinary
public durable handler. It uses the same plain-scope and display restrictions as
Tab board. Run
`python3 -B runtime/core/server/tests/tab_send.py /path/to/commonfabric-row-server`
for delayed acceptance and refusal, an incoming durable update during the
refusal, response loss after commit, and exact replay after restart.

[Room drafts](../../row-patterns/samples/room-draft.tsx) keeps a
`PerUser<Writable<Draft | null>>` in each admitted room. In a handler,
`const saved = draft.get()` captures the presence and declared scalar fields
before later writes. A null check narrows the captured record, and its declared
fields keep their earlier values. The sample mints a revision on each edit and
clears the draft in the append transaction only when both the submitted text and
revision match. A newer edit remains saved even when the older message commits.

The existing roster admits the installed workload and resolves the room. Two
tabs of the same member share the draft. Other members can read delivered notes
without reading that member's draft. The sample explicitly saves edits, with a
small fixture collection. FabriChat's live editor, attachments and replies
remain outside this sample. Run
`python3 -B runtime/core/server/tests/room_draft.py /path/to/commonfabric-row-server --browser`
for a delayed stale send, actor and room boundaries, revocation, and reopen.

Separately installed patterns can declare a local persisted query input. An
`exportQuery` declaration chooses a public relation, its String equality key,
the exported fields, and a fixed window limit. An `inputQuery` declaration
identifies a read-only input relation and a self-keyed parameter field. The
consumer projects input rows as an ordinary relation in its view. See the
[operator binding instructions](../../runtime/core/server/README.md#bind-a-local-query-input)
for the independent source and reader. Cross-space query inputs and
protected-field policies remain outside this subset. Use `exportReference` and
`inputReference` for a read-only input representing one previously selected
provider row. An operator supplies its String or Integer natural key at binding
time. The host follows the source's opaque row identity afterward. The
consumer's input relation has one row or is empty when that row is removed. The
provider must use fresh engine allocations for inserts and check existence
before updating a row by a supplied identifier.

Handlers on an installed public reference provider can use
`rows.filter(row => row.number === event.number).length` to check whether a
natural key is present or available. The native host counts the indexed base
rows in the writer transaction. The evaluator then applies that handler's staged
inserts, changes, and deletions to the count. Portable evaluation uses the same
plan. Issuer and self reads retain their existing row checks.

A handler can also write `orders.find(row => row.number === event.number)` on
the provider's declared natural key. It can narrow and read the result through
the ordinary row field syntax. The selected row identity is captured once. Later
reads follow that row, and a later lookup accounts for staged changes. The first
visible row is the one with the earliest opaque key in canonical relation order.
This also handles legacy duplicate values. A missing row reads as `undefined` at
the lookup boundary.

## Scalar helpers

Call a module-local function or arrow with named parameters from a row
projection or a handler expression. A helper can use an expression body or
Boolean guards that return a value on every path. The compiler resolves the
helper by symbol and lowers each guard to a conditional that evaluates only its
selected return branch. Pass only a literal, event argument, or current row
field to a guarded helper so the compiler can inline it without skipping a
potentially failing argument. Scalar helpers can select a return value with
literal switch cases and a final default return. Handlers can destructure named
event fields, rename them locally, and use shorthand fields in row writes. A
switch in a scalar helper accepts a scalar argument or row field. Mutable locals
and recursion remain outside this subset.

## Switching on a handler value

A handler can end with a switch on a scalar expression. The handler evaluates
the expression once. String, number and Boolean case labels can share a body.
End each nonfinal body with an unlabeled break or a throw, and place a default
last when one is present. A case can check, write or remove a row. The field
lock identifies case writes by their sorted labels, so reordering cases or the
labels within a group preserves their write identities.

A top-level handler guard can use `if (condition) return;` to finish the event.
Writes staged before this guard commit. The condition must be a Boolean.

## Refusing an event

A handler can throw the built-in `Error` with a literal reason of up to 512
UTF-8 bytes. It can use a guard before a write or refuse after staging a write.
A refusal discards all of the event’s writes. On a direct request in an
unlabeled public space, the host returns the authored reason when the guards
leading to it use only the caller's request scalars. A refusal reached after a
stored read, a staged write or within a nested conditional returns the uniform
precondition message. The host also keeps the uniform message on a bound,
protected or internally generated event.

## Checking and writing helpers

Call a module-local `void` helper as a handler statement. Pass named relation
bindings and scalar arguments. Each scalar argument is evaluated once, in call
order, before the body reads or writes. The helper's checks and writes run in
the caller's transaction under the supplied relations' policies. A failed check
refuses the caller's event.

The compiler follows calls by their TypeScript symbols and includes each
helper's reads and checks in the caller's flow report. This subset accepts
straight-line checks, writes, immutable locals, and calls to other helpers. A
handler can expand up to 128 helper calls within the usual local-slot budget.
Reactive code cannot call these helpers. Declare scheduled effects in the
handler itself.

## Handler captures

A handler can capture a scalar row value in a `const` before writing and use
that original value after the write. A new read in the same handler sees the
staged write. Refusal discards the whole transaction, including its captures.

When a write overlaps a relation read, the compiler emits local slots in
declaration order. Local slots are confined to the handler and branch where they
are bound. The evaluator permits up to 32 active slots. Use scalar fields for
captures that cross a write. A whole row or collection is outside this subset.
Handlers whose reads can be inlined keep their existing plans.

## Held row assignments

A handler can find a row by comparing `rowKey(row)` with a literal or event key.
Inside `if (held !== undefined)`, assign a declared field on `held`. Use `+=`,
`-=`, `*=`, or `%=` on an Integer field.

The guard uses an indexed existence check under the relation's read policy. The
assignment updates that existing key under the normal write policy and preserves
other fields. An absent or invisible row skips the branch. Write through the
held row itself. A copied or destructured value cannot write back.

A handler may also use `Object.assign(held, { ... })` inside the same guard. The
compiler checks each property against the existing row field type and lowers the
object literal to a single partial write. A literal can use
`satisfies Partial<Row>`. Its values see the row before the patch.

## Removing a stored statement

A handler that finds a statement in its declared collection can call
`notes.remove(note)` inside `if (note !== undefined)`. The write carries the
found row's identity and checks the collection's write policy. Two statements
with the same fields can be retracted independently. The current scoped-array
lowering gives each created statement one occurrence in its owning collection.
Shared placements and removing a particular occurrence of a repeated row need
the ordered membership representation.

## Structured event inputs

An event can carry a closed record with nested records and arrays of String,
Integer, and Boolean values. Access fields by property path, or destructure
named and renamed fields in the event parameter and in each array element. A
scalar field can be optional, nullable, or both. Strict checks against
`undefined` and `null` distinguish omission from an explicit null. Use `??` when
both should select the same default. Empty strings, zero, and false remain
values. Open records, tuples, untagged unions, references, and aggregate helper
arguments are outside this subset.

A record field can declare a union of two to eight closed records with one
shared, required string-literal discriminator. Use an exhaustive handler
`switch` on the input field and a separate case for each tag. The verifier
checks variant fields against the selected branch, and admission validates the
whole payload against that variant before applying writes. A tagged switch can
write the same relation in separate arms using distinct locked write sites.

A handler can use `for (const change of event.batch.changes)` to process a
required array in input order. It can check or read the selected existing public
row by the element's required String key, then update that same row with one
write site. Repeated keys see the preceding staged update. A failed argument
check or a late refusal leaves the entire event without writes. The schema
allows up to six levels, 32 fields per record, 128 elements per array, 4,096
value nodes, and 256 KiB of UTF-8 string and key data per event.

A button can bind a checked structured input using record and array literals.
Use a static tag for a tagged record, and use scalar literals or the current row
key for its members. The host checks the authored binding against the event
schema before installation. The event still validates the resolved payload
before writing. See the
[Tool Cabinet](../../row-patterns/samples/tool-cabinet.tsx) for tagged movements
and a multi-row delivery.

Handlers can use `.includes(needle, fromIndex?)` on a required event array of
scalar values, including nullable elements. The array is searched in input order
with JavaScript's SameValueZero comparison. A numeric start position is
truncated toward zero, with negative positions counted from the end. An omitted
start or explicit `undefined` starts at zero. A missing optional needle is
distinct from a null member. Event admission bounds the dense array before any
row write. The [dispatch fixture](test/fixtures/dispatch-membership.ts) compares
the current visible row state to such a list.

Handlers can use `.some(element => condition)` and
`.every(element => condition)` on required scalar or record event arrays.
Conditions support Boolean operations, scalar comparisons and integer
arithmetic. They can read element fields, destructure a record, and capture
immutable scalar locals or enclosing callback elements. Evaluate elements in
input order, stopping at the first true result for `some` or the first false
result for `every`. An empty array gives false for `some` and true for `every`.
Use at most four nested predicates. Invocations and inspected string bytes use
the shared handler fuel budget. Read any table values into scalar locals before
invoking the callback; callback bodies are expressions.

## Delimited text in handlers

A handler can split a string with a literal or typed string separator, map or
filter the result with scalar callbacks, and join the resulting string array.
Chain the calls or bind intermediate arrays with `const`. For example, the
[route labels fixture](test/fixtures/route-labels.tsx) splits a list, trims each
label, drops empty labels, and persists a formatted string. The default join
separator is a comma. Join accepts string elements, so a mapping can explicitly
choose the representation of other scalar values.

Split follows JavaScript's unsigned 32-bit limit conversion and preserves
leading, trailing, and adjacent empty fields until an explicit filter removes
them. An empty separator addresses UTF-16 code units. Handler locals and array
callbacks preserve those units, so joining adjacent surrogate halves with an
empty separator reconstructs the Unicode scalar. Exporting or storing a string
that still holds an unpaired surrogate fails at the row JSON boundary. A split
can yield at most 128 elements. Splits, callback work, and join output bytes use
the shared handler fuel. The transaction refuses before publishing any changed
rows if a bound or representation check fails. RegExp separators and coercion of
arbitrary join elements are outside this lowering.

## Sibling helper modules

Import scalar helpers with a named import such as
`import { eligible } from "./dispatch-policy.ts"`. The pattern entry point and
helper must be in the same directory. Use a plain `.ts` filename with an ASCII
letter, digit, hyphen, or underscore stem. Named function declarations and
`const` arrow functions accept and return checked scalar types. They can call
other scalar helpers declared in that file. The compiler follows renamed imports
by TypeScript symbol, checks helper bodies at calls, and bundles the helper
source in the artifact and its optional debug digest.

To move an existing helper out of a pattern, keep its parameters and callers,
add a named export in the sibling, and update imports. Run the existing artifact
command with the root pattern and its field lock. A source-only move that
preserves the emitted plan keeps relation, field, and write-site identities.
Check the resulting digest before installation. Start with leaf helpers using
supported scalar operators. Helper modules contain function and type
declarations. Their own imports, re-exports, top-level execution, recursion, and
directory traversal are unsupported. At call sites pass scalar literals, event
arguments, or current row fields. The compiler bounds inlined sibling calls by
count and depth. General package imports remain outside this authoring path.

The [parcel dispatch fixture](test/fixtures/dispatch-with-policy.ts) tests two
helper exports from one sibling module. Workbench's
[session-key helper](../../patterns/product/workbench/session-key.ts) resolves
as a sibling but requires lowering for `encodeURIComponent` inside its template
expression.

A handler can also capture a dense scalar array literal in a `const` binding.
Elements are evaluated once, in order, before subsequent writes. A local array
and its immutable aliases support `.length`, `.includes`, `.some`, and `.every`.
A required scalar event array or a local array supports
`array[position] ?? fallback`; the fallback runs for a null member or a missing
index. Use up to 128 elements. Holes, spread, nested objects, and array mutation
are outside this slice. The
[dispatch choices fixture](test/fixtures/dispatch-choices.ts) reads an earlier
captured state after changing the source row.

Capture `.map` or `.filter` results in another `const` array. A `.map` callback
takes a scalar or record element and returns a scalar expression. A `.filter`
callback takes a scalar element and returns a Boolean. The operations preserve
input order, use the same scoped captures as `.some` and `.every`, and bound the
output by the input size. Retained text is metered as well as inspected text.
The [dispatch planner](test/fixtures/dispatch-transforms.tsx) maps structured
event records to quantities and labels, filters them, and reads the results by
index.

## Handler iteration

A handler can use `for (const row of relation.toSorted(compareRowKeys))` over
one complete public writable relation of scalar rows. Each iteration reads its
row as it was at loop entry. The body can select rows with conditions and write
or delete the current row at most once on a path. Use scalar row fields,
immutable locals declared in the loop, or event arguments inside the body.

The host refuses the whole event before writing if the complete relation exceeds
1,024 rows or 8 MiB of logical row data. The body has a 32-step limit and
another 8 MiB budget for staged row output. A late refusal discards earlier
writes in the loop. Iteration is available in public unlabeled spaces, with
ordinary writer and owner checks. Filtered or truncated loops, general
iterators, and resumable cursors remain outside this subset.

## Binary64 numeric expressions

Use `/`, `Math.floor`, `Math.round`, `Math.min`, and `Math.max` on checked
numbers in a handler or row projection. Min and max accept up to 32 operands.
Arithmetic and comparisons that combine those numeric expressions use the pinned
JavaScript binary64 operations. Their operands run left to right. Immutable
numeric locals preserve fractions, negative zero, infinities, and NaN for later
numeric operations. `Number.isFinite`, `Number.isNaN`, and
`Number.isSafeInteger` can test intermediate values before a write.

Stored `Integer` fields require an exact safe integer. A final fractional,
nonfinite, or negative-zero value is refused at that boundary. A view can
project finite fractional values and negative zero in JSON. Nonfinite results
must be handled in the expression first. For example, an explicit
`Math.min(limit, Math.max(0, ratio))` bounds infinities and chooses positive
zero. A NaN still propagates. Event inputs retain the declared safe-integer
schema, and existing integer-only arithmetic retains its checked behavior. The
[route fixture](test/fixtures/route-planning.tsx) demonstrates rounding,
clamping, division, and a rendered fractional projection.

## String scalars

A row projection or handler expression can read a string's `.length` or call
`.includes`, `.startsWith`, `.endsWith`, `.indexOf`, and `.lastIndexOf` with a
string needle. A needle can be a literal or come from a checked field or
argument. `.slice` and `.substring` take numeric UTF-16 bounds. Slice counts
negative positions from the end, while substring clamps negative bounds and
swaps reversed bounds. An omitted or explicit `undefined` end uses the length.
An omitted or explicit `undefined` position in `lastIndexOf` searches from the
end, and a failed search returns `-1`. These operations use the existing 32 MiB
text input budget.

Use `.charAt(position)` for a single UTF-16 code unit as text or an empty string
beyond the end, and `.charCodeAt(position)` for the numeric code unit. Test a
missing code unit with `Number.isNaN(text.charCodeAt(position))` before using it
as a number. Installed JSON cannot store NaN. Use
`text.codePointAt(position) ?? fallback` to handle a missing code point
explicitly. Within a surrogate pair, a leading position gives the complete code
point and a trailing position gives the numeric low surrogate. Numeric positions
truncate toward zero. These operations share the text input budget.

Installed JSON strings require well-formed Unicode. A range or `charAt` that
would return an unpaired surrogate is refused. An empty range within a pair is
valid. The standalone portable operation library can represent unpaired
surrogates. `trim`, `trimStart`, and `trimEnd` use the ECMAScript white-space
set. The [label fixture](test/fixtures/label-glyph.ts) uses these operations in
both a handler and a row projection.

String interpolation and string addition combine well-formed text, safe
integers, Booleans and null in a handler or projection. JSX text also accepts
interpolation and `slice(start, end)` using UTF-16 offsets. String operations on
a projected text field never grant access to the representation of a
`Principal`.

## Relation quantifiers

`some` and `every` can compare a declared scalar field of a visible local
relation using `===` or `!==`. The predicate takes one row and compares the
field with a compatible scalar literal. A statement's `issuer` can be compared
with the runtime viewer. The verified evaluator stops at the first witness or
counterexample without building a projected list. Either side of the equality
can hold the row field. A Boolean field can be tested directly or negated. The
same Boolean predicates work in a filtered collection count. Empty visible
relations produce false for `some` and true for `every`.

## Supported source

- A default pattern with named handlers exposed as bound verbs. A parent can
  import a child component and its handler from an adjacent `.child.tsx` file,
  pass it a kept row, and bind the handler under a parent verb name. The catalog
  includes the parent and imported child sources for inspection.
- Required `PerSpace<Row[]>` and `PerUser<Row[]>` statement tables with string
  Boolean, or prototype Integer fields. The prototype's PerSpace rows are public
  to admitted fixture viewers. PerUser rows use the engine's issuer scope.
- One statement append per handler path, optional Boolean branching, and literal
  or event field values. A new public, unseeded append-only collection can also
  accept multiple pushes in one handler. Distinct direct event argument names
  identify sites independently of statement order. Give indistinguishable sites
  different TypeScript statement labels before creating the field lock. The host
  allocates from the admitted operation and each locked site. The portable
  evaluator takes the corresponding identities from a trusted host. The
  collection keeps insertion order separately from row keys. The SQLite host
  uses an index for ordinary JSON and locked primitive relations. It considers
  staged changes from the same handler before choosing the next position. The
  portable evaluator and unsupported physical layouts scan the available rows. A
  previously installed single-append relation needs a migration before adopting
  the new layout.
- Named scalar view fields, immutable derived values, collection counts, and
  counts filtered by a strict equality over one row field.
- A sorted row projection can compute safe integer fields with addition,
  subtraction, multiplication, remainder, and unary negation. The Line Prices
  fixture computes a price and its remainder in cents.
- `some` and `every` test a scalar equality or inequality over admitted rows.
  `joinRows` matches two public relations on scalar keys. Its result keeps both
  input row keys, including when several pairs project identical values.

Type errors and unsupported constructs report a file, line and column and
produce no plan. All four local service workloads compile from source at Cargo
build time. Rust verifies the artifacts at installation and the server tests pin
the canonical plan digests used by existing SQLite stores.

| Source                                                   | Behavior                                                            |
| -------------------------------------------------------- | ------------------------------------------------------------------- |
| [FabriChat](../../row-patterns/playable/fabrichat.tsx)   | Issuer-stamped sends and flat thread replies, ordered messages      |
| [Home](../../row-patterns/playable/home.tsx)             | Actor-scoped profiles, activated room and personal room listing     |
| [Topics](../../row-patterns/playable/topics.tsx)         | Consecutive numbering, windowed board, author-controlled references |
| [Lunch Poll](../../row-patterns/playable/lunch_poll.tsx) | Membership, three-color votes, own marks, and ranking               |

The local compatibility types describe existing storage keys and indexed row
surfaces. They preserve the wire contracts and do not specify a production
capability, portable policy, or language-level identity. Full relation, export,
and site history, portable CFC and label derivations, general numeric
expressions and independently installed child plans remain open. Playable
patterns use checked JSX templates. The Topics host supplies its search index.

## Field identity and evolution

The four local sources have committed `.lock.json` files beside them. The
checker and Cargo build read those locks. The emitter resolves source field
names to their physical columns. A change to a declared field requires an
explicit lock edit. A rename records the previous name and keeps the field
identifier and physical column.

To review a rename, run the compiler with
`--rename-field LOCK RELATION FROM TO`. It prints the updated lock to stdout.
Compile the rewritten source with `--field-lock LOCK` to check it. New lineages
start with `--create-lock LINEAGE`. Neither command edits an existing file.

The offline field-evolution code checks lineage, revision, type, access, and
field history before preparing a new snapshot. Additions on populated data
require a typed default. Retired columns are returned separately from active
rows, and their IDs stay reserved. The local engine still uses whole-plan
digests for installation. This code does not authorize live plan upgrades, apply
policy changes, or claim production field-label migration, historical site
identity, or concurrent schema rewrites.

For a disposable snapshot, `--migrate-rows OLD_LOCK NEW_LOCK SNAPSHOT DEFAULTS`
prints the candidate active rows and the retired rows. Defaults are keyed by the
new stable field ID. For example, a retained physical column can be read by the
renamed plan without rewriting its value. The command does not open SQLite or
write any files.

Use `--collections SOURCE.ts FIELD_LOCK` to inspect the separate physical
membership metadata. The compiler derives append order only when every write to
the relation follows the same event-keyed sequence rule and the view reads that
order. A parent field must be declared as a prototype `LocalRowLink`. The
sidecar leaves executable plan hashes unchanged.

Use `--add-relation SOURCE.ts LOCK RELATION [RELATION ...]` to assign physical
identities to selected new relations. It preserves the lock's existing export
and write-site entries, including when the source adds verbs that write to those
relations.

Use `--lock-declarations SOURCE.ts LOCK` to add or update export and write-site
entries. Existing locks without these entries remain valid. The compiler matches
a write by bound verb and relation. Multiple writes to one relation within a
verb can use separate request roles or stable literal addresses for identity.
Give indistinguishable keyed writes distinct TypeScript statement labels. When
extending an existing unlabelled site, keep it unlabelled and label the new
sites so the lock preserves the original identity. The stock receipts fixture
writes the receipt before testing for an early exit and posts it after the stock
update when execution continues. Its `posted:` label separates the later write
from the original receipt write. Removing an export or write retires its entry.
Adding the same declaration again allocates a fresh ID. The local evaluator
still uses the executable plan's existing event identity scheme.

Use `--artifact SOURCE.ts LOCK "Display title"` to produce an installable
artifact. It carries the exact checked source and a display signature derived
from handlers' event types. A caller supplies a title when the pattern will be
listed in the catalog. The [local server](../../runtime/core/server/README.md)
verifies the emitted plan and its identities before opening it.

### Authored templates

A compiled pattern can put a `template` callback in its `[UI]` slot. The
callback receives the authorized output values and the exported verbs. The
compiler emits a bounded DOM descriptor in the artifact display metadata. The
server checks that descriptor before serving it. The executable plan and its
digest stay the same when a change only edits the template.

The local subset covers allowlisted native tags and attributes, scalar slots,
conditional regions, and lists keyed by their projected `$key`. A button can
call one exported verb with typed literal or projection arguments. A form can
bind an exported verb’s named string arguments with `submit`. Native number and
date controls bind integer arguments. A number is submitted as a safe integer
and a date as its UTC day number. Dynamic text and attributes stay within the
current row, root projection, or one `some` callback; they do not run an
authored JavaScript callback in the browser.

[Shared checklist](../../row-patterns/samples/checklist.tsx) uses a generated
text form and item actions.
[Lunch Poll](../../row-patterns/playable/lunch_poll.tsx) also uses keyed rank
positions, the viewer's own mark, and conditional join controls.
[Home](../../row-patterns/playable/home.tsx) binds personal profile fields and
local links to General or personal rooms.
[Topics](../../row-patterns/playable/topics.tsx) authors its board and selected
item screens using checked public window, scalar, reference, and child bindings.
[FabriChat](../../row-patterns/playable/fabrichat.tsx) authors its room,
selected thread, reaction menus, and composer using the shared template
renderer. `scopedRows` filters a checked keyed projection in the ordinary view
or the currently admitted related view. `groupedChoices` tallies configured
values from projected issuer rows. The browser exposes a count and the current
viewer's membership in each group. The server restricts built-in presentation
adapters to retained displays for their corresponding packaged patterns.

### Local effect fixture

The prototype `scheduleLoopback(payload)` intrinsic targets the local loopback
fixture connector. It is available in a public handler with a locked effect site
and takes a string literal or a declared string event argument, optionally
trimmed. The compiler rejects nested scheduling, actor-scoped relations, and
multiple indistinguishable sites in one verb. The emitted schedule records the
stable site ID from the pattern lock. Connector setup and dispatch remain host
operations.

The [loopback fixture](test/fixtures/loopback-effect.tsx) schedules delivery
after validating a message and writing its public row.

### Declared flow report

After building the portable WebAssembly module, run from the repository root.

```sh
deno run --frozen --allow-read --allow-env runtime/core/workloads/report-flows.ts \
  runtime/core/target/wasm32-unknown-unknown/wasm-release/commonfabric_core_wasm.wasm \
  base/pattern-compiler/test/fixtures/declared-flow.ts
```

The report lists writes and explicitly labeled outputs with their known inputs.
It attributes a filtered row count, selected membership, and stored-column
ordering to their source expressions. A public projection or unfiltered count
can omit a confidential field. The report compares declared `Confidential` field
floors to the sink’s declared audience using literal User atoms and `AnyOf`
clauses. The declared verdict describes the fixed input subset. The effective
verdict remains `not_static` for stored labels, handler arguments, context, and
other unresolved inputs. The command emits diagnostics only. Annotated
execution, runtime refusal-site mapping, and activation of static derivations
require the remaining verifier and policy work. The
[query fixture](test/fixtures/query-observations.ts) demonstrates the separate
influences and an output with a matching declared audience.

### Nested kept applications

Use `keptChildren(view.tasks, board.$key, "board", "placement")` as the mapped
list inside a kept public board row and apply a viewer-owned child component at
each resulting key. Declare both kept inputs as direct public row projections.
The leaf's board and placement fields are projected strings. Creation and
movement set both fields together, using `requestId()` for the placement. A
parent is created at an actor-and-request key. A parent edit uses a stable
argument and verifies that the parent still exists.

The browser groups the already-authorized leaf projection by its parent key. A
move retains viewer state keyed by the leaf while replacing its placement token.
Removing the parent detaches the leaf. Removing the leaf deletes its sparse
viewer state. This form supports one parent level and a single nested
application site per child binding.

### Writable fields on a child’s owning row

Bind a child handler input typed `Writable<T>` from the parent using
`childField(relation, "ownerArgument", "field")`. The relation must be the
child's keyed, issuer-scoped projection. The handler uses `get()` and
`set(value)`, and two keyed children may point to the same physical field. This
subset supports one Boolean, string, or integer field per verb, with a scalar
literal, a required argument of the same type, a read of that field, or a
Boolean comparison of that field to false as the value to write.

The compiled application declares the reference-taking verbs. The host verifies
each verb's one-field write and its resource binding before installation. During
commit it verifies the actor's child token and current row ownership inside the
writer transaction. The reference applies in a local, unlabeled store and
requires an existing row. General references, separate supplier integrity,
independently labeled targets, and cross-space writes need the full reference
checks in
[Labels and policy](../../docs/specs/compiled-row-runtime/08-labels-and-policy.md#writes-through-a-reference).

### Locked child applications

A source with keyed child applications records each kept output, resolved child
module, and child declaration in the field lock. The root module is spelled `.`
in this path. `--create-lock` records those sites for a new pattern. Use
`--lock-child-sites SOURCE LOCK` to register new applications and retire removed
ones. For a pattern previously installed with the local fixture's legacy child
tokens, use `--adopt-child-sites SOURCE LOCK` on its existing source to keep
those tokens in the first locked revision.

Use `--rename-child-site LOCK OLD_PATH NEW_PATH` to retain the identity through
a component or module rename. Pass each path as a JSON array of the containing
kept output name, the module name, and the declared component name. This retains
the old path in the lock's history. The offline host upgrade checks that
history.

## Measuring the existing pattern corpus

Run `deno task -q compiled-row-census` from the checkout to produce a JSON
report for the same modules as `deno task cfcheck`. Each entry records the row
compiler's whole-module result, diagnostic codes, and named constructs reported
by the language checker. It resolves calls to the host clock, randomness, timers
and selected excluded library methods by their TypeScript declaration. It also
locates async functions, await, try and dynamic imports. These diagnostics are
collected across authored modules even when another site has a type error. The
census also counts function bodies, including nested handlers and projections. A
diagnostic belongs to its innermost enclosing body. A module can fail at its
imports before the compiler checks its handlers. Bodies without a reported
diagnostic in a rejected module therefore have unknown individual status.
Whole-module acceptance by the checker still requires separate native, Wasm and
plain-source execution evidence for the plan census.

## Immutable captured items

A checked public item route can declare
`publicItemArchive(output, fields,
"immutable")`. Supply the existing window and
summary fields before `"immutable"` when the archive also contributes a board
summary. An authorized event that attempts to write a captured key in the
declared record relation receives an ordinary durable refusal. All changes from
that event are discarded, including writes to companion relations. The check
uses one indexed lookup per distinct attempted record key in the current
workload. Public read and writer authorization continue to come from the
verified item route and executable plan. The declaration requires authoritative
evaluation.

## HTTP link inputs

`webLinkInput(verb, url, label, kind, kinds)` binds three distinct required
string arguments of an ordinary durable verb. Supply the verb and field names
and a literal list of one to sixteen distinct allowed kinds. The host checks a
trimmed absolute HTTP(S) URL up to 2,048 UTF-8 bytes, without user information,
whitespace, controls, or backslashes. The trimmed label may use up to 160 UTF-8
bytes. The kind must match an allowed literal exactly. The event receives its
original arguments and decides how to store or display them. A refusal discards
the event changes and records the event receipt. This admission check requires
authoritative evaluation.

## Replayable handler draws

Bind each draw to an immutable local with `const value = context.random()`. A
destructured context callback works the same way. The operation returns a
binary64 value in `[0, 1)`. Running a handler consumes draws in statement order,
and evaluates draws in the selected branch only. For example, an integer bucket
can use `Math.floor(value * 16)`. Avoid using these values as identity tokens.
The sampler uses SplitMix64 for deterministic numerical sampling.

The host selects and journals one seed before running the handler. Exact retries
use the recorded seed and outcome. Browser prediction is unavailable for plans
with seeded handlers. Derived values, inline draws, and collection iteration do
not support this operation. See
[Quality sampling](../../row-patterns/samples/quality-sampling.tsx).

## Mutable scalar handler locals

Declare an initialized scalar `let` in the handler body and assign it a new
value with `=`. A branch that only updates locals may appear before later reads
and writes. Nested local-only conditionals can read earlier updates. A `const`
that copies a local still holds the value at the time it was declared.

The compiler keeps each captured value in its own slot and selects branch values
lazily. Numeric captures retain binary64 intermediates until projection to a
checked field. The existing limit of 32 captures includes initial values,
assignments and branch tests. Use only scalar updates in a local conditional.
See [Delivery estimate](../../row-patterns/samples/delivery-estimate.tsx).
