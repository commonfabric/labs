# Compiled row authoring types

Import declarations from `@commonfabric/pattern-language`. TypeScript checks
assignability and the data types visible at these declarations. The
[Rust compiler](../../docs/specs/compiled-row-runtime/03-compiler-and-plan.md)
checks the source against the compiled-row language rules, including
restrictions on stored values, symbol resolution, and reference provenance.
Those rules disallow `any` and reserve `unknown` for opaque values. The package
uses the policy definitions in `@commonfabric/api/cfc-authoring`.

Use `[UI]` for the default view. A pattern can also return JSX under `[UI.web]`,
`[UI.terminal]`, `[UI.swiftUI]`, or another static member of the imported `UI`
object. Web clients prefer `[UI.web]` and use `[UI]` when `[UI.web]` is absent.
An explicit address selects the named export. Names start with an ASCII letter
and contain up to 64 ASCII letters, digits, or underscores. Clients discover
these as separate views in the instance description. A data field named
`terminal` remains an ordinary output.

To add presentations to an existing page, bind it as an `InstanceRef` input and
return `{ ...page, [UI.terminal]: terminalView, [UI.swiftUI]: swiftView }`. Web
clients use the page's `[UI.web]` if present and fall back to its `[UI]`. The
input type guarantees what the wrapper can read. Clients can also discover
provider exports added later. List individual fields instead of spreading the
instance to expose a fixed set of names.

The [reference tests](test/README.md) cover plain evaluation, agreement with
strict TypeScript and binary plan compatibility.

For plain evaluation, import the dialog handlers, tool schemas and transcript
types from `@commonfabric/pattern-language/dialog`. These helpers run in the
host and are outside the compiler's authoring language.

The
[presence and nullability requirements](../../docs/specs/compiled-row-runtime/05-data-model.md#values-and-absence)
await compiler, codec and store support. The authoring declarations use
`undefined` as the empty stored value. They reject nullable data types where
TypeScript can see them, including in rows, inputs, outputs, event payloads, and
query parameters. `null` remains a distinct JavaScript value inside functions
and in decoded external data. Map it to `undefined` or another permitted value
before passing it into stored state. Creation inputs may omit fields whose types
include `undefined` or declare a `Default<T, Value>`.

An entry pattern can give a shared collection starting rows. For example,
`Default<Book[], [{ title: "Dawn" }, { title: "Dusk" }]>` creates two stored
books when the caller omits the collection. Supplying `[]` starts it empty. The
rows can be edited or removed, and reopening the instance leaves those changes
in place. Use plain per-space records with string, number, boolean or string
enum fields. Keep private data out of these literals because the plan contains
them.

To preserve the type of a pattern's outputs for composition, use
`pattern<Input, Output>(body)` or let TypeScript infer both parameters from an
annotated input parameter. With inference, the check walks the body's full
inferred return type. When `Output` declares fields, TypeScript checks each
union branch against its declared types. Fields declared as `object`, `unknown`,
or `any` get a recursive stored-value context, including in nested records and
arrays. Fields can use interfaces, including nested interfaces and arrays of
interfaces. A body can omit optional fields and include `[UI]` alongside its
declared fields. TypeScript compares an unannotated callback's return type
structurally, so extra fields can pass when the declared fields match. Use an
explicit return annotation or `satisfies` on the returned record literal to
check for excess properties.

With `pattern<Input>(body)`, the exposed output type is `object`. A body whose
output type declares no keys can return arbitrary stored fields alongside
`[UI]`. The contextual return type checks those fields recursively.

A handler body finishes synchronously and returns `void`, `undefined`, plain
data, or `open(...)`. `Verb<Event>` is callable only when the event type passes
the stored data check.

When a pattern has one editing tier (alongside any read-only viewers), use
`handler<Event, State>` even when only one person edits. It admits `writer` and
`owner` and refuses `reader`. Reserve `handler<RequiresOwner<Event>, State>` for
a second editing tier with owner-only actions that must also exclude writers,
such as finalizing a board.

`handler<AdmitsSender<Event>, State>` sets the minimum role to `sender`. It
admits `sender`, `reader`, `writer`, and `owner`, subject to deployment
configuration and policy. Export the bound handler as `Verb<Event>`. The
compiler recognizes aliases of either wrapper. Use only one, as the outermost
type of the handler's event. The declaration leaves the event fields and their
labels unchanged.

In a view or derived value, `myRole()` reads the viewer's role in this space.
Pass a row or instance reference to `myRole(ref)` to read the role in its space.
For a reader, writer, or owner the result carries that space's label, so a local
role can control a button that updates shared state or a guest input. A sender's
role and a missing role (`refused`) are confidential to the viewer. The
reference's own label also applies. Show ordinary editing controls when
`myRole() === "owner" || myRole() === "writer"`. Use `myRole() === "owner"` only
for controls whose handlers enforce access with `RequiresOwner`. Handlers and
rules cannot read `myRole`. A plain evaluation supplies a `role` function in its
fixture.

Use `<cf-space-act act="grant" subject={person} role="writer" verb="record" />`
to propose a membership change. The shell shows its own confirmation. The
exported verb named by `verb` receives `{ role: string; subject: Principal }`
for a grant or a revocation and no arguments for leave or delete. The optional
`space` is an address on this deployment. A result event carries ordinary client
input and cannot establish that an act took place.

`<cf-space-view address={profile.address} />` embeds the view of another
instance on the deployment, in this space or another. The shell draws it and
checks each click and key press: a view that is faded, clipped, covered, or
under 80 pixels wide ignores them. Embedded views can embed others, up to four
levels deep and 32 on a page.

Use `subject="everyone"` to grant or revoke access for every authenticated user
on the deployment. The role can be `reader`, `writer`, or `sender` where
enabled. Only a principal can be an owner. Revoking the `everyone` entry leaves
individual grants in place. For actions that can include `everyone`, declare the
result verb's `subject` as `string`. It receives the literal `everyone` or a
principal DID. The shell rejects a proposal for `everyone` if the result verb
requires a `Principal`.

For `act="create"`, supply the address of an installed instance as `root`, an
array of `{ id, value }` input bindings using the compiler lock's input IDs, and
an array of `{ subject, role }` entries as `subjects`. The shell installs the
same plan from a release or readable source. The result verb receives the new
root address and the granted subjects as `{ root, subjects }`. The creator's
Home keeps the unfinished run. A second device can resume it from My Spaces and
review any remaining grants. The same subject choices apply to initial grants.
When the list can include `everyone`, declare the result's `subjects` as
`{ role: string; subject: string }[]`. Only named principals receive offers.
Each destination Home must admit the creator to its offer verb.

TSX sources use `@jsxImportSource` and `@jsxImportSourceTypes` with the
package's JSX declarations. Put an instance from `Members<Interface>` in JSX as
`{member}`. Use a `PatternRef<Input, Output>` in a field or input to hold a
pattern by its remaining inputs and minimum outputs. Call
`kind.bind({ field: value })` to bind an input and remove it from the remaining
inputs. A pattern call returns an `InstanceRef<Output>`. In JSX, a reference
taken from a row may appear as `<row.kind ... />`; `PerRowRef<Input, Output>`
names the same type at such a site.

When binding a union, every branch must supply the same keys so the remaining
inputs are known at the next call.

## Row references

Every stored row has its own identity. Use row references for selection, handler
arguments and foreign keys. You can skip the `id` field and `nextId` counter
even when two rows have identical contents. A bare row type resolves to a
reference only when it identifies one collection unambiguously, so use distinct
interfaces for separate collections.

- Store a tab's selection as `selected: PerSession<Row | undefined>` and look it
  up with `rows.find((row) => row === selected)`.
- Pass `{ item }` to a handler taking `{ item: Item }`. Check membership with
  `items.includes(item)` before editing, or remove it with `items.remove(item)`.
- Link collections with a field of the parent row type. For
  `interface Note { item: Item; body: string }`, append
  `notes.push({ item, body })` and match `notes.filter((n) => n.item === item)`.

In a [guest frame](../../patterns/examples/guest-list/), declare
`inputs: { items: Item[] }` and `verbs: { bump: { item: Item } }` in the
`guest<Contract>` contract. A row handle must be a required, direct field of the
verb's event record, such as `{ item: Item }`, matching exactly one projected
collection input in that frame. Optional handles, arrays of handles, nested
handles, row-valued presence and multiple matching collections are unsupported.

Inside the guest, `connect<Contract>()` types the verb's `item` argument as a
frame-local `GuestRowHandle`. For a row from `conn.inputs.items`, call
`conn.verbs.bump({ item: conn.rowId(row) })`. The native handler receives the
corresponding row reference. Because the host embeds the declared `script` as a
classic inline `<script>`, avoid top-level `export` and top-level `await` (use
`connect<Contract>().then(...)` or an async IIFE) and bundle `guest.ts` into
`guest.js` with `deno bundle --platform browser --minify guest.ts -o guest.js`
(or add `--format iife`) so no module or TypeScript syntax remains.

Nested records, arrays of values, and tagged unions are ordinary TypeScript
field types. A policy type can wrap a nested field independently of its parent.

`InterfaceRow<Interface>` represents independently available fields from an
interface relation. An `Available<T>` field holds `T` or an unavailable reason,
including when `T` legitimately includes `undefined`. Use `isPending`,
`isSyncing`, `isRefused`, `hasError`, or `isObsolete` to inspect a reason. Error
and obsolete reasons are the ones that can expose a message. The
plain-evaluation harness shares these guards.

## Search reference

`searchText` and `nearest` consume the rows supplied by the caller. `toVector`
constructs the finite, single-precision numeric vectors accepted by `nearest`.
Give the reference functions the rows readable by the fixture's viewer.

`searchText` returns up to 1,000 hits. Scores use statistics over all readable
rows. For an all-word query the reference scores the 10,000 most recent matches.
For an any-word query it also scores every row containing a word found in at
most 10,000 rows, before counting the 10,000 remaining matches. The plain
evaluator's `searchNumber` callback supplies each row's index entry number.
Without that callback the reference takes input order as entry order. Ties in
the final ranking always keep input order.

Embedding requests need supplied responses. In a test, use
`createEmbedForTestingOnly` from the package's `/for-testing-only` entry to
create an `embed` function for fixture responses. The same sink can have vectors
from more than one model, so `nearest` compares the target's model and dimension
before measuring distance.

The tokenizer uses Unicode 17.0.0 data from the
[versioned character database](https://www.unicode.org/Public/17.0.0/ucd/). The
generated JSON contains category bounds, script bounds, canonical
decompositions, and full case-fold mappings. The Unicode license accompanies the
tables. Run `python3 scripts/generate-unicode.py` from this package to rebuild
the JSON. The tokenizer source also holds the nonzero canonical combining
classes and the script ranges intersected with the letter or number categories.
Those come from the same version of
[`UnicodeData.txt`](https://www.unicode.org/Public/17.0.0/ucd/UnicodeData.txt)
and [`Scripts.txt`](https://www.unicode.org/Public/17.0.0/ucd/Scripts.txt).
Token ranges include adjacent combining marks, so highlights cover the original
text. Prefix mode gives the final token its own match and score contribution,
even when an earlier term has the same spelling.

The BM25 logarithm uses the software algorithm from
[fdlibm e_log.c](https://netlib.org/fdlibm/e_log.c). The shared language-lane
vectors hold the resulting scores and distances for the operation library.

## Pattern tests

Run `cf test main.test.ts` from the pattern directory. See
[Testing a compiled row pattern](../../docs/development/pattern-tests.md) for
setup, examples, and failure reports.

Put exported tests in a sibling `*.test.ts` or `*.test.tsx` module. Import
patterns, their types, and the test declarations from
`@commonfabric/pattern-language/test`. Each test declares its own principals,
applies the pattern with its creation inputs, and returns steps in run order.

```ts
import {
  button,
  field,
  including,
  test,
  wait,
} from "@commonfabric/pattern-language/test";
import Menu from "./main.tsx";

export const addsItem = test("a reader sees an added item", (t) => {
  const owner = t.owner("Ada");
  const reader = t.reader("Ben");
  const menu = Menu({ title: "Desserts" });
  return [
    owner.fills(field("Item"), "Plum tart"),
    owner.presses(button("Add", menu)),
    reader.sees(menu.items, including([{ name: "Plum tart" }])),
    wait({ minutes: 5 }),
    reader.sends(menu.clear, {}).refused("policy"),
  ];
});
```

Use `t.writer(name)`, `t.sender(name)`, or `t.stranger(name)` for other roles. A
send expects a commit. Append `.returns(expected)` to compare its result or
`.refused(reason)` to require a refusal class. A row compares only the fields
you state. A list compares all rows in order. Use `including(rows)` to allow
other rows, or a predicate such as `rows => rows.length === 2`. Use
`.given(parameters)` on a query expectation. A callback such as
`({ read }) => ({ name: read(menu.names)[0] })` computes a value from the acting
principal's exports at that step.

Use `control(role, name)` for other accessible roles and `actor.lacks(target)`
to check absence. A selector's last argument selects an instance when the test
applies multiple patterns. Pass milliseconds or a sum of `ms`, `seconds`,
`minutes`, `hours`, and `days` to `wait` to advance the test clock.

The native compiler exposes `compile_test_file` and `compile_test_bundle`. Pass
the result to `commonfabric_core_workloads::pattern_test::run_tests` with a seed
and optional store directory. The report supports human-readable display and
`json()`. Its `kind.exit_code()` returns 0 on success, 1 for a failed test, and
2 for a compilation error.

Each test uses an isolated SQLite store and a space journal in a temporary
directory. The runner removes the directory when the test finishes unless you
supply a store directory. In that case the report gives the path to each
retained database. Keep the files beside it together when inspecting a run. The
seed reproduces the test keys, so use them only in the test space.
