# Row pattern sources

The four [playable sources](playable) compile into the Rust server's embedded
plans. The [survey](survey) preserves the application's authoring and parity
questions when a complete rewrite needs capabilities the compiler lacks. Neither
directory is a source tree for the legacy `cfcheck` and compatibility checks.
The original entry points remain under `patterns/`.

Run `deno task check-row-patterns` for the executable modules. Workspace type
checks also cover the survey. The
[compiler checks](../base/pattern-compiler/README.md) include native and
WebAssembly evaluation for the compiler fixtures. The server uses the same four
workload IDs and pins the old canonical plan digest for each one, so existing
local store partitions and receipts remain usable.

## Compatibility with the local host

| Prototype construct                                       | Purpose in the playable sources                                                     | Intended authoring contract                                                                                |
| --------------------------------------------------------- | ----------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------- |
| `LocalRelation`, `hasKey`, `field`, `putKey`, `deleteKey` | Typed access to the installed fixture's indexed rows and key scopes                 | Declared rows and immutable references, typed collection operations, and checked writes through `Writable` |
| `rowKey`, `compareRowKeys`, `compositeKey`, `requestId`   | Preserve the local application routes and replay identity across source compilation | Runtime-minted row and allocation identity with opaque references                                          |
| `seedRows`                                                | Declare the local fixture's initial state and stable identifiers                    | Typed defaults and host-provisioned inputs                                                                 |
| `Integer`, `compareText`, `countBy`                       | Match the prototype's safe integers, string ordering, and grouping                  | Specified standard-library expressions with verified numerical and comparison semantics                    |
| `require`                                                 | Refuse an invalid event without applying staged writes                              | Verified guard with conservative observed influences                                                       |

The sources already use the declared `pattern` and `handler` functions,
`Statement`, space and user scopes, ordinary array expressions, and TypeScript
types. The [parity map](PARITY.md) states what remains for the originals,
including authority and designations inside the rendered pages.
