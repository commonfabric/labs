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

## Rust operation subset

Test the library from `runtime/core` with the pinned Rust toolchain.

```sh
cargo test --locked -p commonfabric-core-oplib
cargo test --locked -p commonfabric-core-oplib --target wasm32-unknown-unknown --lib
```

The library stores strings in extended UTF-8, with ASCII paths for length,
indexing, slicing, and searching. Comparison uses the storage bytes, which are
also the binary index key. Operations use UTF-16 offsets and preserve unpaired
surrogates. The implementation covers basic construction, access, search,
concatenation, repetition, code-point iteration, ECMAScript whitespace trimming,
padding, literal splitting and replacement, and default casing using the pinned
Rust Unicode tables. Numeric support includes basic binary64 and bounded-bigint
arithmetic and comparison, binary64 predicates and exact rounding, min/max,
square root, bigint text conversion, shortest decimal formatting and exact
fixed-decimal rounding, and numeric-string conversion through `Number`,
`parseFloat`, and `parseInt`. Explicit radix formatting covers every binary64
value in bases 2, 4, 8, 16, and 32, and safe integers in the remaining
nondecimal bases. Other explicit-radix inputs need a separate approximation
rule. Radix accumulation rounds the exact integer to binary64. ECMAScript allows
approximation choices for some radices, so the checked vectors do not establish
exhaustive equality with every JavaScript host. Deno rounds some large values in
radices 3, 7, 35, and 36 differently. Comparing each standalone Unicode scalar
found 56 case mappings in the pinned Rust build that Deno 2.9.8 did not yet
apply. Exact case mapping parity requires both implementations to use the same
Unicode data version.

Operations take an explicit fuel budget. A fixed-width operation charges its
operand bytes. String operations charge input byte lengths with a minimum of one
per input. Expansion charges work before allocation and uses a 32 MiB upper
bound. Literal search, split, and replacement use a linear prefix table. Search
keeps an ASCII byte fast path and the transforms use decoded code units.
Replacement also charges each substitution and emitted range because prefix and
suffix tokens can multiply the output.

The scalar suite uses all 55 bigint and all 287 number and math vectors, plus
265 string vectors. The portable operation suites cover the remaining fixtures.
Exponential, logarithm, and power use the pinned pure-Rust libm build with
architecture-specific paths disabled. Hypot uses scaling and compensated
accumulation with that same software square root. Additional tests fix
representative approximate results by their binary64 bits. It also checks fuel
exhaustion, signed-zero and NaN ordering, and storage index order. Nondecimal
formatting outside the supported radices and magnitudes still needs an
approximation rule. String replacement is exercised through canonical typed
scalar installation and the reference interpreter with a labeled result and fuel
fault. The existing workload evaluator keeps its original value representation;
these operations add no host access or authority.

## Portable local operations

The native `commonfabric-core-abi --operation` and default Wasm `run_operation`
entry points execute the same bounded local operations. The table lists the 100
collection, Boolean, JSON and ordering fixtures in the portable ABI replay.

| Family                   | New ABI vectors |
| ------------------------ | --------------: |
| Dense arrays             |              26 |
| Local Map                |               6 |
| Local Set                |               5 |
| Own record fields        |               8 |
| Detached ordered rows    |               7 |
| Boolean operations       |              40 |
| JSON subset              |               4 |
| Code-point text ordering |               4 |

Dense arrays use tagged scalar operands, preserve UTF-16 contents, and
distinguish strict equality from SameValueZero. Map and Set accept scalar keys,
retain insertion order, and normalize either sign of zero as a key. Records
enumerate integer index names first and preserve insertion order for other own
fields. Detached ordered rows take the identity field name explicitly, require
distinct string identities, and refuse an edit to the identity field. They do
not allocate identities or authorize stored edits. Boolean selectors accept
already-evaluated values. The JSON subset parses number arrays and serializes
inert portable data, preserving a parsed negative zero and escaping lone
surrogates on output.

The native and lazy Wasm ABIs also replay 22 search cases and four normalization
vectors. Text normalization supports NFC, NFD, NFKC and NFKD using Unicode 17
data and UTF-16 input. The same lazy text ABI replays 38 regexp cases for test,
exec, match, matchAll, search, split, replace, and replaceAll. It accepts
`gimsu`, scalar or code-unit matching, literal classes, captures, alternation,
anchors, word boundaries, and nonempty repetition. It refuses unsupported flags
and escapes, properties, lookaround, backreferences, and repeated nullable or
capturing terms. Input length and pattern length bound a shared decision table,
fuel bounds search and capture replay, and output bounds expansion. The
canonical operation ABI also runs 13 dense array cases through verified scalar
callbacks. The detached array-kernel compiler lowers the three additional
numeric-array fixtures for `for ... of`, `forEach` accumulator updates, and
`flatMap`. All 787 checked-in JavaScript vector results are covered under the
recorded counting convention. The installable private-totals pattern lowers an
ordered issuer-scoped numeric field projection and sum. General structured
callbacks in installed plans, reference identity for complex keys, and JSON
reads beyond the subset remain open.
