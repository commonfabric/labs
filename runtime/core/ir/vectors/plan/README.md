# Version 1 plan bytes

`v1.json` holds complete plans in the wire format that the
[plan IR](../../README.md#wire-schema) describes. Each case has these members.

| Member       | Content                                                             |
| ------------ | ------------------------------------------------------------------- |
| `name`       | The name of the plan in the test                                    |
| `executable` | The executable frame, in hexadecimal lines of 32 bytes              |
| `planHash`   | SHA-256 of the executable frame                                     |
| `debug`      | The bytes that follow the executable frame, including the debug tag |
| `debugHash`  | The final 32 bytes of `debug`, which bind it to the executable      |

The `generated` plan has an entry in every section. The `extended` plan adds the
parts of the format that few plans use:

- the input extension for wishes and scopes
- every optional part of the interface
- presence and collaborative text fields
- the `Present` and `FirstRows` query operators
- blob types, blob sources and operations 102 through 110
- a component property with the names of its fields and cases
- a guest row as an event argument
- every form of a JSON shape

The test in [`golden.rs`](../../src/plan/tests/golden.rs) constructs both plans
in Rust. It compares their encoding and hashes with this file, then decodes the
committed bytes and compares the result with the plans. A changed tag, field
order or integer width therefore fails the test even when the encoder and the
decoder change together.

## Changing the format

A failing comparison means that plans compiled earlier have different bytes or
no longer decode. After an intended format change, or after adding a part of the
format to a test plan, write the file again from `runtime/core`:

```sh
PLAN_VECTORS_UPDATE=1 cargo test --locked -p commonfabric-core-ir --lib golden
cargo test --locked -p commonfabric-core-ir --lib golden
```

The first command writes the file and the second compares against it. Review the
difference before committing it. Only the bytes of the changed part, the two
hashes and the lengths that contain that part should differ.
