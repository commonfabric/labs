# Portable pure-function reference

The function IR supports immutable Boolean, integer, binary64, string, and unit
values, typed block parameters, single assignment, structured conditionals,
typed loop back edges and breaks, and indexed calls within a verified module.
Blocks can return early from the current function or fault with a string reason.
The verifier checks both conditional arms and all call signatures before
execution. A constant or incoming argument with noncanonical NaN bits is
refused.

Build the typed function as data in `commonfabric_core_ir::function`. Call
`commonfabric_core_verify::verify` for a standalone function, or select an entry
from `verify_program` for a closed module. Pass the borrowed verified handle to
`commonfabric_core_reference::interpret`. The reference uses the shared
operation library for numeric arithmetic and comparison and for UTF-16 string
length. Each block entry, instruction, exit, call, and loop iteration costs one
fuel unit, in addition to the library's input charges. The caller provides a
label kernel. The interpreter accumulates the branch label across both early
returns and yields and records result or fault and fuel with their labels. The
synthetic label kernel in tests is confined to test code.

This slice checks typed operands, branch arguments and yields,
defined-before-use slots, returns, and bounded size and nesting. The limits are
32 nested blocks, 1,024 slots per block, 65,536 slots plus exits across a
function, 32,768 UTF-16 units per string, and 1,048,576 total string units each
for constants and input arguments. The verifier works on an in-memory function.
The compiled-row evaluator runs JSON-plan integer addition and Boolean negation
through these verified scalar functions in both builds. The adapter keeps JSON
input and output validation at the row boundary. Its operands carry empty
confidentiality labels because the playable engine enforces its own row-level
permissions and does not yet supply per-value CFC labels to the interpreter.

The scalar-function section has canonical bytes independent of JSON plans.
`function::codec` puts the versioned header and function table first. Lists and
indexes use minimal unsigned LEB128. Integer constants use ZigZag encoding,
binary64 constants use eight big-endian bytes with one canonical NaN, and string
constants use the extended UTF-8 storage format. The decoder refuses overlong
encodings, invalid UTF-8, truncated sections, and trailing bytes. It preserves
unpaired surrogates distinctly from the replacement character.

`InstalledProgram::install` decodes and verifies the section once and computes
its SHA-256 digest. The JSON row-plan adapter uses these immutable installed
modules for its scalar primitives. Canonical relational-plan sections, plan hash
validation, optional and union guards, locals, staged effects, and policy
verification for the portable reference remain open.

Run both builds from `runtime/core`.

```sh
cargo test --locked -p commonfabric-core-verify -p commonfabric-core-reference
cargo test --locked -p commonfabric-core-verify -p commonfabric-core-reference --target wasm32-unknown-unknown --lib
```
