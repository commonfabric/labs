---
status: historical
created: 2026-04-14
archived: 2026-12-14
reason: "Superseded by the compiled row runtime at cutover."
superseded-by: docs/specs/compiled-row-runtime/03-compiler-and-plan.md
---

# CFC Authoring Contract

**Status:** Implemented direct-authoring contract
**Scope:** `base/api`, `base/ts-transformers`,
`base/schema-generator`

This document specifies the compile-time contract for CFC-aware TypeScript
authoring. It is intentionally narrower than the runner CFC specs: the concern
here is how authored types and JSX lower into schema metadata and helper calls.

## Source Of Truth

This document is normative for the CFC-specific TypeScript authoring surface.

Related contracts:

- `docs/specs/ts-transformer/cfc_ui_helper_contract.md`
- `docs/specs/ts-transformer/ts_transformers_current_behavior_spec.md`

## Goals

- Give authors a type-level way to express CFC metadata without hand-writing
  raw `ifc` JSON for common cases.
- Keep lowering deterministic across `toSchema<T>()`, inferred `pattern()`
  schemas, and explicit `pattern(..., outputSchema)` paths.
- Preserve implementation identity where the schema must refer back to a local
  binding, especially for `WriteAuthorizedBy`.
- Preserve the defining module identity and exact compiler-emitted manifest
  digest for `PolicyOf<typeof rules>`.

## Non-Goals

- Model every possible CFC construct as TypeScript sugar.
- Infer arbitrary runtime expressions into schema metadata.
- Treat the transformer as a trust boundary.

## Canonical Surface

### Base Carrier

The canonical compiler-facing carrier is:

```ts
type CfcStamp<T, Meta> = {
  readonly meta?: Meta;
  readonly of?: T;
};

type CfcTag<T, Meta, Stamp = CfcStamp<T, Meta>> = [T] extends [unknown]
  ? { readonly __ct_cfc__?: Stamp } | Extract<T, null | undefined>
  : { readonly __ct_cfc__?: Stamp } | Extract<T, null | undefined>;

type Cfc<T, Meta> = T & CfcTag<T, Meta>;
```

`Cfc<T, Meta>` must preserve the runtime/schema shape of `T` and only add to
the emitted `ifc` metadata. The stamp records the payload `T` beside the
metadata. TypeScript merges the carrier into whatever the value is merged
into, and the recorded payload is what tells the schema generator which part
of the merged value the policy names (mapping spec §11).

The tag leaves `null` and `undefined` beside the stamp, since an intersection
with the stamp alone would reduce them to `never`, and the intersection
distributes over `T`'s members. So `Confidential<string | null, L>` is
`(string & carrier) | null`, holds `null`, and keeps the alias name a reader of
its type finds the declaration by. While `T` holds a type parameter the tag is
a conditional the checker defers, so `Cfc<T, Meta>` around a bare type
parameter is one intersection, whose members are read through it; around
`T | null` it is a union, as around any other union. The conditional checks
`[T]`, and both its branches are the same type, so a value of the payload's
type is assignable to `Cfc<T, Meta>` while `T` is a type parameter whose
constraint excludes `null` and `undefined`, as it is once `T` is known:
`function label<T extends {}>(value: T): Confidential<T, L>` may return
`value`. An unconstrained `T` may be `null` or `undefined`, which the stamp is
not assignable from, so the same function with `<T>` does not type-check.
Every member's stamp records the whole payload `T`.

### Path-Bearing Helpers

Projection-like constructs must preserve path identity, not only the projected
value type.

Canonical helpers:

```ts
type Ref<Root, Path extends readonly string[]> = {
  readonly __ct_ref_root__?: Root;
  readonly __ct_ref_path__?: Path;
};

type PathValue<Root, Path extends readonly string[]> = unknown;
type RefValue<SourceRef> = unknown;
type CanonicalPointer<Path extends readonly string[]> = `/${string}`;
```

### Supported Alias Set

The implementation must keep the supported alias list synchronized across the
public API, transformer diagnostics, and schema-generator formatter support.

Canonical alias set:

- `Cfc`
- `Confidential`
- `Integrity`
- `AddIntegrity`
- `RepresentsCurrentUser`
- `AuthoredByCurrentUser`
- `RequiresIntegrity`
- `MaxConfidentiality`
- `AnyOf`
- `PolicyOf`
- `WriteAuthorizedBy`
- `WritePolicyAnyOf`
- `TrustedActionWriteWithIntegrity`
- `TrustedActionWrite`
- `TrustedActionUiContract`
- `ExactCopy`
- `ProjectionPath`
- `ProjectionOf`
- `Projection`

Friendly aliases may expand to those forms, but the formatter contract is keyed
to this canonical set.

The former `OpaqueInput`, `LengthPreservedFrom`, `FilteredFrom`, `SubsetOf`,
and `PermutationOf` aliases were removed: they lowered to `ifc.opaque` /
`ifc.collection`, which the runner rejects fail-closed as unsupported
trust-sensitive claims, so the authoring surface advertised capabilities that
could only ever fail at commit. Reintroduce them together with the runner
enforcement for the spec's §8.5 collection and §8.13 opaque-input transitions.
A raw `Cfc<T, { opaque: ... }>` / `Cfc<T, { collection: ... }>` payload still
lowers verbatim through the base-carrier rule below (and still fails closed at
commit) — the carrier copies any payload; only the canonical promises are
gone.

## Lowering Rules

### `Cfc<T, Meta>`

- Lower the base schema exactly as if `T` had been authored directly.
- Evaluate `Meta` as a type-level object/tuple/literal payload.
- Merge the evaluated metadata into `schema.ifc`.
- If the base schema already contains `ifc`, the metadata combines with it key
  by key rather than replacing the schema object. `confidentiality` lists join,
  the base schema's atoms first and each atom once. Any other key both declare
  must be declared alike, or lowering fails.
- Where the base schema is a `$ref` to a definition carrying `ifc`, the `ifc`
  written beside the `$ref` also carries the labels of every definition its
  reference chain reaches, because resolving the reference replaces the
  definition's `ifc` with it. They combine by the same rule with the
  definitions as the inner declarations: the farthest definition's
  `confidentiality` atoms first and the reference's own last. The mapping
  spec's §11 (`docs/specs/schema-generator/ts_to_json_schema_mapping.md`) has
  the details.

### Simple Wrapper Aliases

These aliases lower to direct `ifc` keys:

- `Confidential<T, X>` -> `ifc.confidentiality = X`
- `Integrity<T, X>` -> `ifc.integrity = X`
- `AddIntegrity<T, X>` -> `ifc.addIntegrity = X`
- `RequiresIntegrity<T, X>` -> `ifc.requiredIntegrity = X`
- `MaxConfidentiality<T, X>` -> `ifc.maxConfidentiality = X`
- `ExactCopy<T, P>` -> `ifc.exactCopyOf = P`

`X` must read as a list of atoms, a tuple such as `readonly ["secret"]`. One
that reads as no list, as an array type or a union of tuples does, is an error
(`cfc-label:not-a-list`), since the runtime reads labels only from a list.

### `AnyOf<X>`

`AnyOf<readonly [A, B, ...]>` is valid only inside a confidentiality tuple and
lowers to one `{ anyOf: [A, B, ...] }` clause. Without the wrapper,
`Confidential<T, readonly [A, B]>` emits two conjunctive clauses. The wrapper is
therefore an explicit weakening and should be used only when any one listed
alternative is sufficient. Runtime authored-OR validation remains authoritative
for forbidden alternative families.

### `PolicyOf<typeof rules>`

`PolicyOf` is a compiler-bound reference to a static exported
`exchangeRules([...])` declaration. The argument must be a direct `typeof`
query. The CFC policy validation pass rejects plain objects, computed
expressions, non-exported bindings, the wrong artifact kind, and unresolved
imports.

Schema generation first emits an internal binding marker. The schema transformer
then replaces it with an exact module-policy atom containing the defining
module identity, defining export symbol, compiler-emitted policy digest, and
`{ __ctOwningSpace: true }`. Imported and pinned `cf:` bindings retain the
dependency's defining identity; they never acquire the importer's identity.

### Projection Helpers

- `ProjectionPath<T, From, Path>` lowers to
  `ifc.projection = { from: From, path: Path }`.
- `ProjectionOf<Root, PathTuple>` lowers to
  `ifc.projection = { from: "/", path: encode(PathTuple) }`.
- `Projection<Ref<Root, PathTuple>>` lowers identically to `ProjectionOf`.

Path tuple encoding rules:

- each segment must be a string literal at compile time
- `~` escapes to `~0`
- `/` escapes to `~1`
- `[]` encodes to `/`
- otherwise encode as `/${segments.join("/")}`

### `WriteAuthorizedBy<T, typeof binding>`

`WriteAuthorizedBy` is special because the emitted schema must refer to a local
implementation binding, not a plain JSON value.

Normative behavior:

1. The second type argument must be a direct `typeof ...` query.
2. The queried root binding must be declared in an authored module: the
   source file itself, or a module it imports, through any re-export. A
   declaration file cannot declare a writer.
3. Supported binding declarations are intentionally narrow:
   - a variable initialized from `handler(...)`
   - a variable initialized from `module(...)`
   - a variable initialized from `requireEventIntegrity(...)`
   - any of the three called on a Common Fabric module's namespace
     (`cf.handler(...)` after `import * as cf`, or a namespace an authored
     module re-exports); a member of any other object, including a named
     export of a Common Fabric module, is not a builder
   - a function declaration
4. The transformer must report `cfc-write-authorized-by` if any of the above
   conditions fail.
5. The schema-generator must preserve the declaring source and binding path in
   `__ctWriterIdentityOf`. The transformer maps the declaring compile name to
   the caller's authored file spelling. When `moduleIdentities` contains that
   defining source, the marker must also carry its content-addressed
   `moduleIdentity`, so engine-authored claims are stamped when minted.
6. If `moduleIdentities` is supplied but omits the defining source, compilation
   must fail instead of silently minting an unstamped claim.
7. The defining module gives the binding its runtime binding identity,
   whichever module wrote the claim: a claim in an importing module is
   verified against the writer's own module, never the importer's. The
   direct-root `toSchema<WriteAuthorizedBy<…>>()` path and nested claims
   resolve the binding to its declaration the same way.
8. A policy written through a user alias has its binding read where the alias
   writes it, with the alias's parameters replaced by the reference's
   arguments: through a chain of plain aliases, or through the one branch of a
   conditional alias that is not `never`. A binding that cannot be read that
   way, such as one passed through a parameter the conditional checks, or one
   in a conditional with more than one such branch, must fail compilation with
   `cfc-write-authorized-by:unread` rather than yield a schema with no write
   restriction. A reload of stored source fails the same way: the error guards
   a write restriction, not an authoring shape, and a pattern does not run
   without the restriction its author wrote. Plain generic interfaces, classes
   and structural aliases preserve whole policy arguments and writer parameters
   through member declarations, inherited members, forwarded aliases, parameter
   defaults, arrays, tuples, literal index signatures, nullable alias bodies and
   recursive definitions. Library views follow named policy aliases to their
   authored writer queries; ordinary value queries keep checker semantics.
   Generic binding terms are defined in the schema-generator mapping spec §4.1.
   A generic member operator that leaves a writer
   carrier without readable binding syntax must report that unsupported form
   where the schema defines a document (rule 9), rather than silently discard
   its restriction. A schema
   generated from a type alone, such as a computed's capture, has no reference
   to read a binding from: it carries no write claim, and outside a schema that
   defines a document (rule 9) nothing reports that.
9. A schema that defines a document — the one a pattern's argument document,
   its result document where the author wrote the result type (as a type
   argument or as the callback's return annotation), or a created cell stores
   its policy envelope from, whether the compiler writes it or the author does
   with `toSchema`, in place or through a constant — must carry every writer
   policy its type declares, or
   compilation must fail with
   `cfc-write-authorized-by:unread`. Without the claim the document stores no
   write restriction, and any writer writes the field. So a writer the schema
   reaches where no syntax names it fails there: through a type parameter
   bound to an argument with no syntax, a generic member's operator syntax
   (rule 8), a number index signature beside a string one, a carrier read
   from a type alone, or a cell value whose type is inferred.
   Stored source fails the same way. Every other schema views a document
   whose stored envelope already binds its writers, so a writer such a view
   reads from a type alone is left out of it and not reported. A result
   inferred from the pattern's callback is such a view: its fields link to the
   documents they come from, which store their own envelopes. So is the
   result of a pattern lowered from an array method's callback, whose
   argument, the element and the captures, views the documents they come
   from; its type arguments are the lowering's, so only the callback's return
   annotation makes its result authored. Anything else it
   returns under a writer policy — a literal, an object or array literal, a
   spread, a constant, a plain call's result: any value that is not a reactive
   reference — is the exception: the result document holds that data itself,
   so its schema defines the document there. A cell or a stream within it is
   still a link, and a writer policy inside the type it links to is the
   linked document's. A view reads a
   writer policy whole or not at all: where its writer cannot be read, the
   principal claims that need a writer, an `ownerPrincipal` and integrity
   naming the current principal, are left out with it, since either alone
   refuses every write against it, its own writer's included.

One valid marker shape is:

```ts
// Shown for illustration only.
{
  __ctWriterIdentityOf: {
    file: "/authored/path.tsx",
    path: ["binding"],
    moduleIdentity: "cf:module/content-identity"
  }
}
```

`moduleIdentity` is absent for compatibility callers that do not supply source
identities and for aged stored claims. The marker is an implementation detail,
but the implementation still needs an equivalent cross-stage identity channel.

### `WritePolicyAnyOf<T, [P, …]>`

`WritePolicyAnyOf` admits a write through any one of several complete writer
policies, for a record that more than one handler writes. Each member `P` is a
`WriteAuthorizedBy`, `TrustedActionWrite`, or `TrustedActionWriteWithIntegrity`
over `unknown`, written directly or through a user alias.

Normative behavior:

1. It lowers to `ifc.writePolicyAnyOf`, a list holding, for each member in
   order, the `writeAuthorizedBy` and any `uiContract` that member lowers to on
   its own. Each member's binding follows every rule above for
   `WriteAuthorizedBy`, and `WriteAuthorizedByValidationTransformer` reports a
   member's binding exactly as it reports a lone one's.
2. The tuple must be written in place, nonempty; parentheses around it, a
   `readonly`, and member labels are allowed. A tuple named through an alias,
   an empty one, an optional or rest member, a member that is not a writer
   policy, and a member whose writer does not lower each fail compilation.
3. The runtime admits a write when one member admits it whole: its writer
   wrote, and a trusted event matching its contract, if it names one, was
   recorded for the write. Writer and gesture are of the same member, so one
   member's gesture never admits another's writer.
4. The runtime refuses a position declaring `writePolicyAnyOf` beside its own
   `writeAuthorizedBy` or `uiContract`, whether one schema declares both or a
   later schema declares one where the stored schema declares the other. It
   holds the stored list as a set: a later schema may list the stored members
   in any order, each matched by its contract and its writer's binding, and
   the stored envelope keeps them as stored, in stored order. It refuses a
   later schema that drops or changes a stored member. It refuses one that
   adds a member, except in a release of the piece the envelope belongs to
   (the setup of a piece, a swap of its pattern, or a repair of its start),
   where it appends a member whose writer is of a module the release installs,
   when one stored member has the same keys and the same contract (or names
   none where the appended one names none), and a writer claim that differs
   from the appended one's only in the symbol it binds, of that module or of
   one the space attests the installed module succeeds. That carve-out
   lands ahead of its ruling, specs#96, as the
   [conformance statement](../../../specs/cfc-conformance-statement.md) §10 records. The
   pattern contract check an update runs before its commit compares a declared
   list as a set too, so it passes a reordered list, but it holds the update
   to the contract it replaces: an update reaches the commit with an added
   member only as a `system:` release, which that check does not gate, or
   under `dangerouslyAllowIncompatibleSchema`. A
   refusal is terminal where the stored schema it compared against is one the
   transaction holds: the commit is refused as `CfcCommitRefusalError` and is
   not retried. Each member's claim is stamped with its module identity where
   the list is lowered, by rule 5 for `WriteAuthorizedBy`; a stored member with
   no stamp admits no writer, as a stored lone claim with none does, and admits
   no appended member either.
5. An `AuthoredByCurrentUser` label beside it needs nothing more of the list:
   every member names a writer, which is what a claim about the current
   principal requires, and a member naming a contract keeps its gesture.

## Pipeline Contract

The CFC authoring path is not owned by one transformer. The relevant stage
ordering is:

1. `CfcPolicyAuthoringTransformer`
2. `CfcPolicyOfValidationTransformer`
3. `WriteAuthorizedByValidationTransformer`
4. `SchemaInjectionTransformer`
5. `SchemaGeneratorTransformer`

More precisely:

- `CfcPolicyAuthoringTransformer` validates static rule declarations, lowers
  them to inert values, and emits per-source manifests through cross-stage
  state rather than JavaScript exports.
- `CfcPolicyOfValidationTransformer` validates the narrow direct-`typeof`
  contract before schema generation.
- `SchemaInjectionTransformer` seeds `[UI]` member schema hints and constructs
  `toSchema<...>()` calls that preserve type/identity information.
- `SchemaGeneratorTransformer` evaluates CFC type metadata, resolves
  `PolicyOf` against the compiler manifest, rehydrates validated writer
  identity markers, and emits the final schema AST.

Reordering these stages changes behavior and is not allowed without updating
this spec.

## Alias Expansion And Type Evaluation

The formatter must be able to resolve simple type-alias indirection before it
decides whether a type is CFC-aware.

Required capabilities:

- resolve nested type aliases recursively
- substitute type parameters through alias expansion
- evaluate literal, tuple, array, and type-literal payloads
- preserve the base type when stripping the `Cfc` carrier intersection
- preserve wrapper erasure rules for `Reactive<T>` so a `Cfc<Reactive<T>, ...>`
  carrier lowers to the schema shape of `T` rather than inventing a separate
  runtime value shape

If alias expansion cannot resolve back to a supported form, lowering must fall
back to ordinary schema generation rather than inventing partial metadata.
Non-canonical aliases resolve only through explicit type arguments — defaulted
type parameters are not recovered outside the canonical set.

## Diagnostics

Required diagnostic type:

- `cfc-write-authorized-by`
- `cfc-policy-authoring`
- `cfc-policy-of`
- `cfc-label:not-a-list`

Required failure modes:

- second type argument is not `typeof ...`
- target is declared in a declaration file, or not resolvable to a declaration
- target is not a supported handler/module-style binding
- policy declarations contain dynamic content, unsupported fields, unbound
  variables, missing guards, invalid exports, or rule reuse
- `PolicyOf` does not directly query an exported `exchangeRules` binding
- a label list, a simple wrapper alias's `X`, a `Cfc` payload's label key, or a
  UI contract's `requiredEventIntegrity`, that reads as no list

## Current Limits

- `WriteAuthorizedBy` only supports bindings the checker resolves to a
  declaration in an authored module; dynamic lookup is rejected.
- `WritePolicyAnyOf` takes its members as a tuple written in place, and has no
  form beside an `ownerPrincipal`, which still requires a lone
  `writeAuthorizedBy`.
- Exchange-rule declarations use a closed static expression grammar and must be
  module-level exports.
- `PolicyOf` supports local, direct imported, and pinned `cf:` bindings; general
  dynamic/re-export discovery is intentionally rejected.
- `ConceptOf` and concept-default policy authoring are not implemented.
- Projection paths must be statically known string tuples.
- Metadata payload evaluation is limited to literal-like type syntax; arbitrary
  conditional or computed type programs are out of scope.
- The supported alias set is closed by name. New sugar needs explicit formatter
  support.

## Acceptance Coverage

The contract is not fully implemented until these tests pass or equivalent
coverage exists:

- `base/ts-transformers/test/cfc-authoring.test.ts`
- `base/schema-generator/test/schema/cfc-authoring.test.ts`
- `base/schema-generator/test/schema/write-policy-any-of.test.ts`
- `runtime/runner/test/cfc-write-policy-any-of.test.ts`
