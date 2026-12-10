# Operation conformance vectors

Generate or verify the fixtures from the repository root using the repository's
Deno toolchain.

```sh
deno run --allow-write=runtime/core/oplib/vectors runtime/core/oplib/generate-vectors.ts
deno run --allow-read=runtime/core/oplib/vectors runtime/core/oplib/generate-vectors.ts --check
```

Each family file gives an ordered list of cases with an operation, inputs, and
an output. For mutation results that also return a value, the fixture includes
the return value and the resulting container. Collection mutations record the
resulting rows. Collection reads reuse the local-array fixtures. Row IDs in
plain-evaluation examples are fixture names for distinct identities.

The JSON representation stores numbers as big-endian IEEE 754 binary64 hex under
`f64`, including signed zero, infinities, and canonical NaN. Bigints carry
decimal text under `bigint`. Ill-formed strings carry unsigned UTF-16 code units
under `utf16`, so a JSON reader does not need to decode a lone surrogate.
`{"kind":"undefined"}` represents an absent value, and `fault` records the
reference error class. Array order and record field order are preserved.

String ordering uses the repository's code-point comparator. The search file
uses the L2 tokenizer, BM25 and distance references. It includes each script
named by SEARCH-7, length-changing case folding, combining marks, astral
characters, lone surrogates, original UTF-16 offsets, float32 rounding, missing
or mismatched vectors, zero norms, and more than eight components.

The math fixtures use exactly specified special cases for functions whose
approximation is pinned by the operation library. Arbitrary-input vectors for
those functions depend on the selected implementation. Grapheme segmentation,
date arithmetic, effect-backed embedding, typed JSON boundary validation, and
durable collection admission depend on separately specified behavior or a
runtime implementation. The fixtures cover the corresponding plain JavaScript
operations where their results are defined.
