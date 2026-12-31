# Compiled-row plan IR

The
[compiler and plan specification](../../../docs/specs/compiled-row-runtime/03-compiler-and-plan.md)
defines what a plan represents. The `ir` codec enforces the canonical version 1
wire format for PLAN-55. Whole-plan verification of cross-section references,
instruction types, declared effects, and policy is the responsibility of
[`runtime/core/verify`](../verify) under
[M1.5](../../../docs/history/plans/compiled-row-runtime/m1-core-foundations.md#m15-the-plan-verifier).
The scalar `function` module provides the bootstrap function format used by the
reference interpreter and verifier.

## Frames

The executable frame starts with the five bytes `43 52 50 4c 01` (ASCII `CRPL`
and byte 1), followed by `ExecutablePlan`. The header's first field,
`format_version`, is the unsigned integer 1. The rest of the header is the
language version, the 32 execution-profile bytes, and the 32 lineage bytes.

The sections after the header appear in this order.

| Section           | Encoding                     |
| ----------------- | ---------------------------- |
| Types             | List indexed by `TypeId`     |
| Relations         | Map keyed by `RelationId`    |
| Inputs            | Map keyed by `InputId`       |
| Queries           | Map keyed by `QueryId`       |
| Views             | Map keyed by `ViewId`        |
| Constants         | List indexed by `ConstantId` |
| Functions         | List indexed by `FunctionId` |
| Handlers          | Map keyed by `HandlerId`     |
| Rules             | Map keyed by `RuleId`        |
| Effect nodes      | Map keyed by `EffectId`      |
| Templates         | Map keyed by `TemplateId`    |
| Sub-plan uses     | Map keyed by `SubPlanUseId`  |
| Policies          | Map keyed by `PolicyId`      |
| Label derivations | Map keyed by `LabelTarget`   |
| Interface         | One `InterfaceDef` record    |

`encode_executable` ends after the interface. The plan hash is SHA-256 of that
frame, starting at `CRPL`. The complete `encode_plan` frame appends one tag
byte. Tag 0 ends the frame. Tag 1 appends the `DebugInfo` record followed by 32
bytes of SHA-256 over the concatenation of:

1. `43 52 44 42 01` (ASCII `CRDB` and byte 1)
2. The 32 plan-hash bytes
3. The encoded `DebugInfo` record

The debug digest associates the attachment with its executable. Source files,
spans, names, diagnostics, and compiler versions can change the attachment
independently of the executable. A decoder consumes the entire supplied frame.

## Wire schema

The schema declarations provide the complete field order and tag assignments.
They are shared by the Rust representation and the encoder and decoder. The
[plan vectors](vectors/plan/README.md) hold the bytes of two plans that use
every section and every optional part of the interface. A test compares them
with both directions of the codec.

- [Plan sections and shared types](src/plan/mod.rs)
- [Functions, instructions, and summaries](src/plan/function.rs)
- [Queries, views, and rules](src/plan/query.rs)
- [Policies and labels](src/plan/policy.rs)
- [Templates and event bindings](src/plan/template.rs)

A `record!` declaration is its fields in written order with no delimiters. A
`tagged!` declaration is its literal discriminant as one byte followed by the
selected fields in written order. A unit variant has no fields. IDs use their
underlying type from `identifiers!`. A `Box` changes only Rust storage. These
rules apply recursively.

| Rust type           | Bytes                                                                                                                                                                                   |
| ------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `bool`, `Option<T>` | One byte, 0 or 1. For an option, 1 precedes its `T`.                                                                                                                                    |
| `u32`, `u64`        | Minimal unsigned LEB128. Low seven bits first, high bit set on all but the last byte. The final group of a multibyte integer is nonzero. The decoded value must fit its declared width. |
| `i64`               | Unsigned LEB128 of ZigZag. Zero is 0, minus one is 1, one is 2, minus two is 3, and so on.                                                                                              |
| `[u8; N]`, `SiteId` | Exactly `N` bytes or exactly 32 bytes for a site, in array order.                                                                                                                       |
| `Bytes`             | Byte length as unsigned LEB128, then the bytes.                                                                                                                                         |
| `Text`              | Byte length as unsigned LEB128, then canonical extended UTF-8.                                                                                                                          |
| `String`            | Byte length as unsigned LEB128, then valid UTF-8. Used for diagnostic text.                                                                                                             |
| `Number`            | Eight big-endian IEEE 754 binary64 bytes. The only NaN is `7ff8000000000000`. Positive and negative zeros each have their own encoding.                                                 |
| `Component`         | Four big-endian IEEE 754 binary32 bytes. Only finite components are accepted.                                                                                                           |
| `Vec<T>`            | Element count as unsigned LEB128, followed by each element in sequence.                                                                                                                 |
| `BTreeSet<T>`       | Element count, followed by elements in strictly increasing encoded byte order.                                                                                                          |
| `BTreeMap<K, V>`    | Entry count, followed by each key and then its value, in strictly increasing encoded key byte order.                                                                                    |

Set and map comparisons use unsigned lexicographic ordering over the complete
encoded key, including tags and length prefixes. A repeated key or an inversion
is an error. The encoder orders set and map entries by their bytes. This can
differ from the iteration order of a Rust tree. Sequences preserve their
specified order, including operator dependency order, function indices, call
arguments, window keys, and template children. A record literal preserves field
enumeration order. Both encoding and decoding reject repeated field IDs.

Extended UTF-8 encodes a UTF-16 surrogate pair as the standard four-byte UTF-8
sequence for its scalar. An unpaired surrogate is encoded in the three-byte form
of its code-point value. The decoder rejects separately encoded adjacent high
and low surrogates, overlong encodings, malformed continuation bytes,
truncation, and code points above U+10FFFF. The codec performs no Unicode
normalization. The operation library's `Text` derives the ASCII flag from the
bytes. For T-PLAN-23, a one-code-unit U+D800 string encodes as `03 ed a0 80` and
U+FFFD as `03 ef bf bd`.

The format bounds a frame to 16 MiB, an individual list, set, or map to 65,536
entries, and the combined counts in a frame to 262,144 entries. The maximum
nesting is 64 active records or tagged values. Container lengths count elements
or entries once. Blob lengths count bytes. The codec applies the same bounds to
encoding and decoding, checks lengths before reading them, and rejects excess.

## Representation conventions

A field identifier is the stable name of a stored slot. A field supplies its
type, default, storage class, and separate floor and ceiling policy references.
A separately addressable nested field has its own field identifier and the path
within its parent field. The store assigns the physical position of each slot
per layout as specified by PLAN-15 and STORE-78.

A function signature, each block parameter, and each value-producing instruction
name a static type. Block-local value slots start with parameters and then count
value-producing instructions in order. A block can yield one value. A set of
results can travel as a record. A branch depth counts outward from the innermost
active block or loop. Loop continuation targets the loop's parameters. Leaving a
construct targets its result. The execution profile assigns fuel to the encoded
operations and control points. Library instructions carry the profile's
operation ID. `Copy` represents the snapshot of a locally mutable value at an
escape boundary.

Executable metadata uses typed IDs and explicit properties for semantic roles.
Labels use atom registry IDs and named declaration roles. Exported names and
former names participate in interface matching as in DATA-34. Source names used
in diagnostics go in the debug attachment.

An availability type wraps a value type. The only empty stored value is
`undefined`. An optional type represents it as `Literal::None` (tag 15).
`Literal::Some` (tag 16) carries a present value. A field default names a typed
constant. A field with no default uses the absent `FieldDef::default` entry.

An absent field is SQL `NULL` in a column and a cleared presence bit in a packed
column. Two absent fields compare equal and share the `IdentityKey::Absent`
identity key. Absence sorts after all present values in both directions. The
leading index-key mark orders presence before absence independently of the
direction used to order present values.

`TypeDef::Null` gives `null` a type of its own. `T | null` is a union whose case
0 is `null` and whose case 1 is `T`, in a function and in a stored field.
`Operation::Null` (tag 94) produces it, and `Operation::OptionalNone` (tag 17)
produces `undefined`. The store keeps `null` as a value that is present, so it
differs from an absent field. Type tag 24 and literal tag 18 are reserved.

Query guards identify which consumer may inspect an unavailable input and its
reason. An interface relation stores fields that the compiler selects for shared
reads, with the declared availability types for those fields. The view and store
rules govern when each member's row is retained and which unavailable reasons
are durable.

Template event bindings carry a target and typed arguments. A `Handler` target
names a local handler. `VerbRef` and `FieldRef` resolve a binding in the
template's context, such as an input, a row column, or a computed reference.
Plan verification requires the binding to yield a verb or writable field
reference respectively, with arguments that match the target. A verb target
sends the event to the resolved verb. A writable field target directs the write
to the resolved field. These are the reference destinations in LANG-56 and
DATA-79.

Each handler encodes its `bound` boolean immediately after `exported_verb`. The
verifier derives the mark from template event targets and verb references. A
handler can have either mark, both, or neither. Only exported handlers appear in
the public verb interface.

For each exported verb, look up its `handler` in `InterfaceDef::sender_handlers`
(PLAN-51, SHARE-22). Membership admits the `sender` role. A handler in
`owner_handlers` (tag `0xf8`, SHARE-23) requires an owner. The sets are
disjoint. Other handlers admit readers. Each write then needs the role for its
scope, so a shared write by such a handler requires a writer. The interface
encodes a nonempty set of handler IDs after tag `0xfd`, following any `0xfe`
work-site tables. An empty set takes no bytes. The verifier checks that each
handler exists, and a bound consumer depends on the role requirement of each
verb it uses.

`opened_handlers` (tag `0xf6`) identifies handlers whose result requests
navigation. The verifier requires an inside link result. Membership leaves the
handler's role requirement unchanged. The encoder omits an empty set.

`collection_defaults` (tag `0xf5`, LANG-14) maps each seeded relation to its
input ID and a nonempty ordered list of row literals. Each record uses strictly
increasing field IDs. The encoder omits an empty map and the decoder rejects an
explicit empty map. The verifier checks the input’s row reference type, the
stored relation and its columns, and each literal against the relation’s row
type. The input retains its empty list of references as the value default. Only
instance creation assigns identities to the starting rows.

`commands` (tag `0xf0`, LABEL-129) names the text fields in which a press leaves
its evidence. Each key is a control: its handler, the name of its action, the
name of its surface, and the ordered names of the evidence that it requires. The
encoder omits an empty map and the decoder rejects an explicit empty map. The
verifier checks that the handler is reviewed and that each field is a text. The
engine checks at each write who may write the field.

Each inside link, outside link, or title hole owns a separate column in its
view. Link release replaces the destination before delivery, so another hole or
event capture cannot share that column. A template may have one title hole,
which the host reads independently of the template root.

## Row identities

The [identity codec and test vectors](vectors/identity/README.md) describe the
`cfrow1:` format and its two HMAC-SHA-256 minting entry points. `mint_in_event`
is for what a handler creates while it runs, and `mint` is for every identity
that the runtime computes again later from the same cause. The plan hash
identifies executable plan content. A minted row identity identifies a cause
within one space.

Joins, groups, distincts, and maps with a sub-key carry a compiler-assigned
permanent `SiteId` on the operator and in any corresponding query or list
identity trace. Those copies identify the same site. When minting a
`Cause::Derived` under DATA-17, the core uses that site and the input identities
or evaluated key. Node and function indices locate operands in the current plan.
A trace that forwards an input identity keeps the input's identity.
