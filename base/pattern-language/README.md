# Compiled row authoring types

Import declarations from `@commonfabric/pattern-language`. TypeScript checks
assignability and the data types visible at these declarations. The planned
[L.3 strict checker](../../docs/plans/compiled-row-runtime/language-lane.md#l3-the-strict-checker)
checks the source against the compiled-row language rules, including
restrictions on stored values, symbol resolution, and reference provenance.
Those rules disallow `any` and reserve `unknown` for opaque values. The package
uses the policy definitions in `@commonfabric/api/cfc-authoring`.

For plain evaluation, import the dialog handlers, tool schemas and transcript
types from `@commonfabric/pattern-language/dialog`. These helpers run in the
host and are outside the compiler's authoring language.

The authoring declarations use `undefined` as the empty stored value. They
reject nullable data types where TypeScript can see them, including in rows,
inputs, outputs, event payloads, and query parameters. `null` remains a distinct
JavaScript value inside functions and in decoded external data. Map it to
`undefined` or another permitted value before passing it into stored state.
Creation inputs may omit fields whose types include `undefined` or declare a
`Default<T, Value>`.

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

A handler body finishes synchronously and returns `void` or `undefined`.
`Verb<Event>` is callable only when the event type passes the stored data check.

The plan requires `writer` by default. To declare that a verb also admits
`sender`, use `handler<AdmitsSender<Event>, State>` and export the bound handler
as `Verb<Event>`. The compiler recognizes aliases of `AdmitsSender` and requires
it to be outermost on the handler's event type. The declaration leaves the event
fields and their labels unchanged.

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

Read a point by its row reference. For example, a collection lookup may use
`rows.find((row) => row === selected)`. Nested records, arrays of values, and
tagged unions are ordinary TypeScript field types. A policy type can wrap a
nested field independently of its parent.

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
