# Compiled-row byte ABI

The Rust library and WebAssembly exports use the same v1 frames. A frame starts
with the five bytes `CRAB\x01`. The called entry point determines the rest of
the request. Every response adds a one-byte status after the header. Status `0`
precedes the response payload. Status `1` precedes two length-prefixed UTF-8
strings, an error code and its detail. Frames have no padding and may contain up
to 16 MiB plus 64 bytes.

Fixed-width integers are little-endian. A length or count occupies four bytes
unless stated otherwise. A text value is a count of UTF-16 code units followed
by those units as 16-bit integers. The browser-compatible
[text codec](host-text.mjs) preserves each unit, including a leading U+FEFF or
an unpaired surrogate. Identifiers and digests use integers or raw bytes.

## Install and evaluate

`install` takes a 32-byte claimed executable digest followed by the canonical
`ir::plan::encode_executable` bytes. The reply contains a nonzero `u32` plan
handle and the checked digest. A host can reuse the handle for any function in
the plan's table. Reinstalling the same executable digest returns the same
handle. Installation checks the pure scalar profile, constructs the scalar
function table, and verifies it before publishing a handle. An instance holds up
to 256 plans and 32 MiB of canonical scalar programs.

Install refusal details are JSON objects with a `rule` string and a `location`
object. Every location names a `section`. Its `kind` is `section` for a whole
section, `field` with a field name for a single field, `entry` with a zero-based
`index` for a table entry, or `byte` with an `offset` for the decoder cursor
within the executable payload. An unsupported language version reports the
`language version` rule at `header.language_version`. An unsupported profile
hash reports the `execution profile` rule at `header.execution_profile`.

The M1 scalar profile supports pure functions with `Unit`, `Bool`, `Int`,
`Number`, and `String` types. The instruction subset covers constants, boolean
negation, integer and number arithmetic and comparison, calls, value-producing
conditionals and loops, and returns or faults. Functions declare their callees
and use dynamic result labels. The `commonfabric-m1-scalar-profile-1` profile
identifier selects these constraints. It accepts executable sections for these
functions, their types, and their constants.

`evaluate_batch` takes the plan handle and the zero-based function index as
`u32` values, then a `u64` fuel budget per lane, a count and table of
confidentiality labels, and a lane count. Each lane contains one scalar and one
byte of label index per argument, in signature order. Label index `0` denotes
public. Indices `1` through `16` select entries in the request's label table. A
label is a length-prefixed JSON encoding of the kernel's confidentiality
conjunction, with the exact bytes produced by its compact Serde encoding. Labels
come from the trusted host. The verified scalar executor in `exec` runs each
lane.

The success payload starts with the lane count. Each lane contains a status byte
followed by either a scalar (status `0`) or a fault code (status `1`). The fault
codes in order from zero are fuel exhausted, call depth, integer overflow,
string limit, division by zero, and failed assertion. Failed assertion also
includes its reason as text. After the value or fault come its confidentiality
label, the fuel used as a `u64`, and the fuel label. A batch allows up to 4,096
lanes and at most 33,554,432 fuel units summed over all lanes. The combined
label table and each encoded label are limited to 65,536 bytes. Label references
are limited to 4 MiB of referenced JSON bytes across the batch.

## Flow checks and operations

`check_flows` takes a canonical `ir::plan::encode_flow_check` payload. It
contains the portable plan's policies section followed by a list of source and
destination `LabelExpr` pairs. The static subset supports unguarded `User`,
`Service`, and `DisplayableToUser` atoms with a literal principal. The adapter
passes literal `Expires` and `TTL` atoms to the kernel, which defers
time-dependent checks. Integrity, authorship, represented principals, authorized
writers, guards, evidence, and other contextual declarations defer the decision
to runtime.

The reply is a count and one verdict byte per pair. The verdicts from zero are
allowed, refused, and not static. The payload allows up to 1 MiB, 256 policies,
256 pairs, and 256 nodes per source or destination expression, including joins.
Expression depth is limited to 16, with the root at depth zero. The decoder
enforces these limits before reading the entries of each collection. Each
lowered static policy has a 64 KiB budget, charging one byte per clause, one per
atom, and the UTF-8 length of a principal or eight bytes for a time value.
Policy references share a 4 MiB budget using the same cost per reference.

`run_operation` takes a one-byte family, a length-prefixed UTF-8 operation name
of up to 64 bytes, a fuel budget as `u64`, and a count and list of values.
Families from zero through nine are string, numeric, regexp and normalization,
search and vector, boolean, JSON, array, map, set, and record. The string family
exposes `compare`, `concat`, and `length`. Comparison returns an exact integer
in the range −1 to 1. The numeric family exposes `add`, `subtract`, `multiply`,
`divide`, `remainder`, `exp`, `log`, `log2`, `log10`, and `power`. The remaining
families use the operation names from `oplib`. The `input` of a regexp match is
`Unit`, because the caller has the text. The reply includes the fuel used as
`u64`, then one result value. A call allows 64 arguments and at most 33,554,432
fuel units. Decoding charges a shared 8 MiB storage budget before allocating
text or collection entries. Each value slot costs 64 bytes, and each record
entry costs another 64 bytes for its key and key index. Strings cost two bytes
per code unit, charged twice for record keys.

| Tag | Value   | Payload                                                           |
| --- | ------- | ----------------------------------------------------------------- |
| 0   | Unit    | Empty                                                             |
| 1   | Boolean | Byte `0` or `1`                                                   |
| 2   | Integer | Signed `i64`                                                      |
| 3   | Number  | IEEE binary64 bits, NaN encoded as `0x7ff8000000000000`           |
| 4   | String  | Text of up to 1,048,576 code units                                |
| 5   | Null    | Empty                                                             |
| 6   | Array   | Count and encoded values                                          |
| 7   | Record  | Count and ordered entries, each with a text key and encoded value |

Tags `0` through `4` are the scalar subset. Arrays and records accept up to
4,096 entries and nesting depth 32. Record field order is preserved and keys are
unique.

## Host transports

For WebAssembly, reserve an input slot with `alloc(length)` and copy the request
into the returned address. The entry point takes the exact address and length.
It consumes the input and returns the reply address in the high 32 bits of an
`i64` and the length in the low 32 bits. Read the reply from the current memory
buffer and release it with `dealloc(address, length)` before the next call. A
zero return denotes an invalid transport call. `reset()` clears both slots and
invalidates all installed handles. Handle values increase for the lifetime of
the instance, and installation refuses once the handle space is exhausted.

The native `compiled-row-abi` host reads calls from standard input. Each call
has an opcode, a four-byte frame length, and the ABI frame. Opcodes `0` to `3`
select install, batch, flow check, and operation respectively. Opcode `4` resets
the instance with an empty request and reply. Each reply on standard output is
length-prefixed. The CLI and Wasm replay host count calls at their entry
boundaries.

From the repository root, run the replay and UTF-16 mutant check with
`bash runtime/core/tests/two_builds/run.sh`.

## Material exchange

The native `tooling` feature exposes `material` for authenticated servers. The
TypeScript mirror lives in `client/src/protocol/material.ts`. Both use the
tagged CRAB envelope and skip unknown tags.

Kind 31 requests one published plan, lock or bundle. Tags 1 through 6 carry a
nonzero request ID (u32), generation (u64), source space digest, lineage,
SHA-256 digest of the requested bytes and viewer proof. Each digest and the
lineage occupy 32 bytes. Public reads use an empty proof.

Kind 32 echoes the request ID and generation in tags 1 and 2. Tag 3 is a single
byte. A zero denotes a refusal with an empty tag 4. A one denotes success with
the material in tag 4, which can itself be empty. Use
`MaterialRequest::decode_response` or `decodeMaterialResponse` to check
correlation and the digest before using the bytes.

## Peer reads

The native `tooling` feature exposes `peer`, the messages of `cf-peer/1`. One
server reads exports from another with them, for one viewer in one space on each
stream. No message writes.

Each message is one tagged CRAB envelope. Its tags ascend and occur once, so a
message has one encoding. A reader refuses a message with an unknown tag below
128. It keeps a field with a higher tag and writes it back unchanged. Integers
are little-endian. A digest, a space, an instance and a row each take 32 bytes.
A _cut_ is an epoch, a generation and a position, each a u64.

| Kind | Message    | Tags                                                                                                                                                                   |
| ---- | ---------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| 96   | `Open`     | 1 space, 2 expected epoch, 3 visited spaces, then 4 forwarded session or 5 signed read proof                                                                           |
| 97   | `Watch`    | 1 watch ID, 2 instance, 3 export names, 4 last cut (optional), 5 argument digest and bytes (optional), 128 open levels (optional, a byte)                              |
| 98   | `Renew`    | 1 sequence number                                                                                                                                                      |
| 99   | `Unwatch`  | 1 watch ID                                                                                                                                                             |
| 100  | `Plan`     | 1 plan digest                                                                                                                                                          |
| 112  | `Image`    | 1 watch ID, 2 cut, 3 plan digest, 4 role (1, reader), 5 audience label, 6 existence label, 7 fields, 8 pending exports, 9 deeper sources, 10 levels below the instance |
| 113  | `PlanData` | 1 plan digest, 2 canonical executable                                                                                                                                  |
| 114  | `Renewed`  | 1 sequence number, 2 cut                                                                                                                                               |
| 115  | `Refused`  | 1 watch ID (absent when the whole stream is refused)                                                                                                                   |
| 116  | `Ended`    | 1 reason, 2 current epoch (optional, for reason 5)                                                                                                                     |

A request takes at most 128 KiB and an image at most 256 KiB. `Open` carries at
most 16 visited spaces, and refuses a path that repeats a space or contains the
one it opens. The decoder checks plan and argument bytes against their digests.

`Watch` says how many instances the reader has open above the watched one, each
inside or behind the other. The source opens at most what is left of the limit
of
[XSPACE-59](../../../docs/specs/compiled-row-runtime/12-across-spaces-and-servers.md),
and an image says how many it opened below the instance. A source that does not
know tag 128 counts one for each visited space. The reader uses such an image as
well, because it does not evaluate it.

The server in this repository refuses a signed read proof and a watch with
arguments. Both have an encoding only.

An image writes a field as the [browser wire contract](browser-wire.md) does. A
byte is 1 if the value is inside an optional field and 0 if it is not, and the
value follows. The byte is 2 for a value that failed, and the reason follows.
Then come the labels, of which a failed value has exactly one, and the
references.

A pending export has a reason: 0 while a deeper source has not supplied its
value, 1 when it is unavailable, and 2 when it needs a watch of its own, because
the instance inherits it from another plan than the image's or through inputs
with another label. The reasons in `Ended` are 0 moving, 1 parking, 2 closing, 3
evidence expired or revoked, 4 over budget, and 5 another epoch.

## Browser exports

The [browser wire contract](browser-wire.md) describes session deliveries,
gestures, frame ticks, and render batches.
