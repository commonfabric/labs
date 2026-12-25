# Compiled-row operation library

The native and WebAssembly builds execute the same Rust operations over binary64
numbers, bounded signed bigints, extended UTF-8 text, and local data. Runtime
entry points take a fuel budget. Fixed-width scalar work charges its operands.
Variable-width operations reserve fuel for the data they scan, copy, compare, or
expand. Local values are limited to 32 MiB of logical storage, 4,096 elements
per container, and a nesting depth of 32.

## Conformance vectors

Run the generator from the repository root with the repository's Deno toolchain.

```sh
deno run --allow-write=runtime/core/oplib/vectors runtime/core/oplib/generate-vectors.ts
deno run --allow-read=runtime/core/oplib/vectors runtime/core/oplib/generate-vectors.ts --check
```

Each file holds an ordered list of cases with an operation, inputs, and an
expected output. Numbers carry big-endian binary64 bits under `f64`, including
signed zero, infinities, and canonical NaN. Bigints carry decimal text under
`bigint`. Ill-formed strings carry their UTF-16 code units under `utf16`. Bytes
carry hexadecimal digits under `bytes`. `{"kind":"undefined"}` represents an
absent value. A `record` pair list preserves own-property creation order when a
case observes that order. `fault` records the JavaScript error class. Mutation
fixtures include the returned value and the resulting container where
applicable.

From `runtime/core`, run the same fixture assertions in both builds.

```sh
cargo test -p commonfabric-core-oplib
cargo test -p commonfabric-core-oplib --target wasm32-unknown-unknown --lib
```

The default feature set replays these suites directly in the Rust library tests.

| Family                     | Operations and cases exercised                                                                                                           |
| -------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------- |
| String                     | UTF-16 access, search, padding, splitting, literal substitution, casing, normalization, code-point iteration and order                   |
| Number, Math, bigint       | Conversion, predicates, arithmetic, comparison, binary64 formatting including explicit radices, checked bigint shifts and exponentiation |
| Boolean, array, collection | Typed truthiness and selection, dense reads and edits, callback traversal and stable sorting, detached ordered row edits                 |
| Record, Map, Set, JSON     | Own-field order, typed patches, insertion order, SameValueZero for scalar keys, parsing into a declared boundary type and serialization  |
| Bytes                      | Conversion to and from base64 and hexadecimal text and UTF-8, with malformed input from a fixed seed                                     |
| RegExp                     | Validation, matching, capture records, search, splitting, and string substitution                                                        |
| Time zone                  | Names in any case and links, offsets around changes of the clocks, local times that occur twice or not at all                            |
| HTML                       | Conversion to Markdown: inline marks, blocks, lists, tables, preformatted text, links, hidden content and escaped text                   |
| Mail                       | Headers, addresses, dates, character sets, transfer encodings, nested parts, file names and malformed messages                           |
| Search                     | Shared tokenizer and UTF-16 offsets, text scores and spans, vector conversion, cosine and Euclidean distance                             |

JavaScript has no function that converts HTML or reads a mail message, so
`html.json` and `mail.json` are written by hand and `generate-vectors.ts` leaves
them alone. Each character of an input in `mail.json` is one byte. The features
`html` and `mail` hold the two functions, and the browser build leaves them out.

String comparison and the binary index key both use the canonical storage bytes.
The vector generator uses the repository's code-point comparator. A test also
checks the key ordering against an independent code-point comparison and detects
a UTF-16-order mutant across astral, private-use, and lone-surrogate boundaries.
Casing and normalization use pinned Unicode 18.0.0 tables, whatever the Rust
toolchain. `generate-casing.py` writes the case mappings and final sigma
contexts to `casing.json` from the character database, and the build encodes
them. Search shares Unicode 18.0.0 tables with the TypeScript reference. It
canonically orders combining marks, strips them after Latin, Greek, and Cyrillic
letters, and retains their original UTF-16 spans. Each letter of an unspaced
script has its own token with its attached marks. Search vectors compare BM25
score bits, including when the final prefix repeats an earlier exact term. Math
approximation and vector square roots use the pinned software implementation. To
move to a later Unicode version, follow
[Changing Unicode or time zone data](../../../docs/common/concepts/updating-patterns-and-the-runtime.md#changing-unicode-or-time-zone-data).

## Operation boundaries

- `validate_regexp(source, flags)` lets a plan verifier parse a UTF-16 regexp
  constant without executing it. It shares the parser with execution. The subset
  includes `gims` with either `u` or `v`, classes, standard character escapes,
  numbered and ASCII-named captures, alternation, anchors, word boundaries, and
  greedy or lazy repetition of consuming terms. Property escapes are `ASCII`,
  `ASCII_Hex_Digit`, `Any`, and `White_Space`, with their supported aliases.
  With `v`, nested classes, intersection, difference, quoted strings, and the
  seven Unicode properties of strings share the same prioritized machine.
  `generate-emoji.py` builds `emoji.bin` from Unicode 18.0 sequence data under
  the [Unicode license](../../../base/pattern-language/UNICODE-LICENSE.txt).
  Backreferences, lookaround, nullable repetitions, non-ASCII case-insensitive
  literals and ranges, and negated property escapes under `iu` matching are
  syntax faults. The parser caps the source at 256 code units, nesting and
  captures at 16 each, and the compiled body at 1,024 instructions.
- `collections::run_array_with_callback` supplies the callback's arguments and
  the operation's fuel budget to the caller's evaluator.
  `collections::parse_json` likewise takes the caller's validator for the
  declared output type. `collections::read_json` parses without one and reports
  how far it read when it fails. `ExecutablePlan::parse_json` uses it to read a
  declared type.
- Persistent collection admission, embedding requests, and language lowering
  belong to the surrounding runtime. Local Map and Set keys use scalar identity.
  Literal and regexp replacement each take a template or a pure callback.
  Grapheme segmentation requires further specification.
- `time_zone` finds a time zone in any case and gives its name as the database
  writes it, its offset at an instant, and the instant of a local time.
  `generate-time-zones.py` builds `time-zones.bin` from release 2026f of the
  IANA database, which is in the public domain. It covers every name and the
  whole recorded history, and needs `zic` on the path. The compiler's `dates.ts`
  holds the arithmetic of dates.
