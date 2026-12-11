# Compiled row authoring types

Import declarations from `@commonfabric/pattern-language`. The TypeScript
compiler checks the shapes in the source. The language checker and runtime
handle symbol resolution, reference provenance, default and scope semantics, and
policy enforcement. The package uses the policy definitions in
`@commonfabric/api/cfc-authoring`.

The compiled-row specification uses `undefined` for an empty field (LANG-17) and
leaves `null` open. The declarations preserve nullable types while the L.3
checker owns which resolved field types and field-reference wrappers are
admitted. The TypeScript creation input can omit a defaulted field whose type
has a non-null member.

To preserve the type of a pattern's outputs for composition, use
`pattern<Input, Output>(body)` or let TypeScript infer both parameters from an
annotated body. The `pattern<Input>(body)` spelling can type-check a standalone
body. TypeScript uses the default output type when the caller supplies only the
first type argument.

TSX sources use the package's declaration-only JSX entry with `@jsxImportSource`
and `@jsxImportSourceTypes` pragmas. It recognizes the existing intrinsic
components and accepts a typed pattern in a JSX tag. A future plain-evaluation
harness supplies the runtime bindings for patterns, handlers, field references,
JSX, and embedding requests.

## Search reference

`searchText` and `nearest` consume the rows supplied by the caller. `toVector`
constructs the finite, single-precision numeric vectors accepted by `nearest`.
The plain-evaluation harness supplies rows readable by its viewer. Search
operates on that input, and the verifier and storage paths decide its labels and
refusals.

The tokenizer uses Unicode 17.0.0 data from the
[versioned character database](https://www.unicode.org/Public/17.0.0/ucd/). The
generated JSON contains category bounds, script bounds, canonical
decompositions, and full case-fold mappings. The Unicode license accompanies the
tables. Run `python3 scripts/generate-unicode.py` from this package to rebuild
them. Token ranges include an adjacent combining mark in its preceding token so
a highlight covers the original accented character. A repeated final query term
still gets prefix matching when prefix mode is on.

The BM25 logarithm uses the software algorithm from
[fdlibm e_log.c](https://netlib.org/fdlibm/e_log.c). The shared language-lane
vectors hold the resulting scores and distances for the operation library.
