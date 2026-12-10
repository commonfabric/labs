# Portable pure-function reference

The function IR supports immutable Boolean, integer, binary64, string, and unit
values, typed block parameters, implicit single assignment, and a structured
conditional with a typed yield. Blocks can also return early from the whole
function or fault with a string reason. The verifier checks both arms before
execution. A constant or incoming argument with noncanonical NaN bits is
refused.

Build the typed function as data in `commonfabric_core_ir::function`. Call
`commonfabric_core_verify::verify` and pass its borrowed verified handle to
`commonfabric_core_reference::interpret`. The reference uses the shared
operation library for numeric arithmetic and comparison and for UTF-16 string
length. Each block entry, instruction, and exit costs one fuel unit, in addition
to the library's input charges. The caller provides a label kernel. The
interpreter accumulates the branch label across both early returns and yields
and records result or fault and fuel with their labels. The synthetic label
kernel in tests is confined to test code.

This slice checks typed operands, branch arguments and yields,
defined-before-use slots, returns, and bounded size and nesting. The limits are
32 nested blocks, 1,024 slots per block, 65,536 slots plus exits across a
function, 32,768 UTF-16 units per string, and 1,048,576 total string units each
for constants and input arguments. The verifier works on an in-memory function.
A canonical plan codec, hash validation, closed calls, loops, optional and union
guards, locals, relations, staged effects, policy verification, and production
kernel correspondence remain separate work.

Run both builds from `runtime/core`.

```sh
cargo test --locked -p commonfabric-core-verify -p commonfabric-core-reference
cargo test --locked -p commonfabric-core-verify -p commonfabric-core-reference --target wasm32-unknown-unknown --lib
```
