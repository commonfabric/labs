# Compiled row runtime workspace

To try Lunch Poll, FabriChat, Home, and Topics locally, follow the
[interactive server guide](server/README.md).

Run the Rust lane commands from this directory. Rustup reads the exact compiler
version, target, and components from `rust-toolchain.toml`.

```sh
python3 check-test-catalog.py
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo clippy --locked --package commonfabric-core-engine --package commonfabric-core-wasm --target wasm32-unknown-unknown --all-targets -- -D warnings
cargo build --workspace --locked
cargo test --workspace --locked
cargo test --locked --package commonfabric-core-engine --target wasm32-unknown-unknown --lib --test evaluation
cargo build --locked --package commonfabric-core-wasm --target wasm32-unknown-unknown --profile wasm-release
bash optimize-wasm.sh
cargo build --locked --package commonfabric-core-wasm --target wasm32-unknown-unknown --profile wasm-release --no-default-features --target-dir target/search
cargo build --locked --package commonfabric-core-wasm --target wasm32-unknown-unknown --profile wasm-release --no-default-features --target-dir target/text --features text,callback
node check-wasm-abi.mjs target/debug/commonfabric-core-engine target/wasm32-unknown-unknown/wasm-release/commonfabric_core_wasm.optimized.wasm target/debug/commonfabric-core-abi target/search/wasm32-unknown-unknown/wasm-release/commonfabric_core_wasm.wasm target/text/wasm32-unknown-unknown/wasm-release/commonfabric_core_wasm.wasm
bash check-wasm-size.sh target/wasm32-unknown-unknown/wasm-release/commonfabric_core_wasm.optimized.wasm target/search/wasm32-unknown-unknown/wasm-release/commonfabric_core_wasm.wasm target/text/wasm32-unknown-unknown/wasm-release/commonfabric_core_wasm.wasm
```

The WebAssembly test command runs the Cargo test executable in Node's
WebAssembly host. Its launcher invokes Rust's test entry point with zero
arguments. A WebAssembly trap fails the command, and this launcher runs the full
Rust test executable on every invocation. Run the native test command for test
filters and libtest options such as `--nocapture`. The browser target's Rust
standard library has no process argument source and the Node launcher invokes
the exported entry point directly.

The native host uses Cargo’s standard `--release` profile. The browser’s
`wasm-release` profile uses size optimization, link-time optimization, and
symbol stripping across the browser build. After linking, `optimize-wasm.sh`
uses Binaryen's duplicate and similar function passes on the eager module. It
installs Binaryen through the adjacent npm lockfile with lifecycle scripts
disabled. The script leaves Cargo's output usable for development and writes an
optimized sibling and its build identity. `server/run-local.sh` builds both
profiles and prepares the optimized artifact before starting the native host.
Release packaging requires the optimized artifact and its matching build
identity. It measures the actual gzip asset against the same ceiling.

The workspace keeps Rust's target panic strategies. A native release can unwind
to the server boundary required by CORE-76. A browser trap ends its WebAssembly
instance under CORE-77.

## Browser size ceiling

The size gate currently uses a provisional scaffold guard of **250,000
gzip-compressed bytes**. The latency table provides no basis for choosing a byte
ceiling. The
[cold-open budget](../../docs/specs/compiled-row-runtime/01-targets-and-measurement.md#what-the-end-to-end-budgets-leave)
allows 250 ms at the median and spends 50 ms on the one round trip. The
remaining 200 ms is shared by waking the space, computing and delivering the
first screen, compiling the browser module, and rendering. The table assigns no
fixed portion of that interval to transfer.

Measure on the intended Home and room with an empty core cache. Record effective
throughput, when transfer overlaps server or client work, and the compressed
bytes for the shell assets, session data, templates, and rows delivered on the
same path. The remaining transfer budget and bytes determine a possible core
allowance for each workload. Use the tighter case when proposing a ceiling.

**CORE-17 approval is open.** The specification requires an owner-approved
ceiling before implementing core behavior. This experimental implementation
proceeds ahead of that approval. The 250,000-byte check is a provisional
regression guard for this local build. Use the first-screen measurements above
to establish an approved budget. The guard measures the size-optimized module
with `gzip -n -9`. Measure the delivered bytes when evaluating the first-screen
budget.

## Evaluator

The native host can prepare a verified snapshot for repeated reads by admitted
actors of one role. The engine evaluates proven actor-independent top-level
fields once when every declared table allows all admitted readers. Each caller
evaluates the remaining fields against their own identity. The prepared read
owns its plan and snapshot. The
[host's read policy](server/README.md#sharing-a-read-at-one-revision) describes
which spaces can reuse it.

The engine accepts a trusted plan, one workload snapshot, and the actor that the
host has authenticated and authorized for that workload. The host supplies the
per-actor dispatch ID `id` and persists successful authoritative patches in a
single transaction. The evaluator emits at most one patch per row, only when its
final value differs from its initial value. It keeps the full snapshot and
patches on the authority side. The reply's `snapshot` includes only rows
readable by the actor. Deliver it only to that actor. Each declared table has an
entry, even when the actor sees no rows. Views and snapshots are separate reply
fields.

`commonfabric-core-engine` accepts one JSON request per input line. The browser
WebAssembly module evaluates the same request using the same Rust library.
Requests support `initialize`, `read`, and `event`. `initialize` returns the
plan's initial snapshot as patches and requires an owner and empty state. Use
host storage to track whether initialization has run. `event` takes an event
name and a dictionary of arguments. Evaluating an event returns patches only if
all its mutations and its resulting view succeed.

The hand-authored plan declares typed row tables, initial rows, event mutation
lists, and a view expression. The evaluator compiles these expressions and
mutations into typed operations. Verification checks every event branch,
declared table and field reference, supported operator, and operator shape. The
server installs a verified plan once and reuses it across requests. Value types
are checked when applying mutations. The evaluator uses deterministic key
ordering to break query sort ties. It supports direct lookup, equality filters,
projection, sorting, limits, mapping, grouped counts, and integer aggregates.
Table policies use trusted owner/writer roles, actor-keyed rows, or issuer-bound
rows. The engine stamps the issuer for an issuer-bound put. A private issuer row
uses a composite key whose first part is the actor ID. Host authentication,
workload membership, and dispatch deduplication belong to the authority. This
subset exercises row policy and relational execution. Full CFC verification,
authorization across linked spaces, compiler lowering, and incremental indexing
are outside this evaluator.

The browser interface exports `memory`, `alloc(len)`, `evaluate(ptr, len)`, and
`dealloc(ptr, len)`. Supply UTF-8 JSON through an input buffer from `alloc`.
`evaluate` consumes the input and returns the reply address in the upper 32 bits
and byte length in the lower 32 bits. Read and release the reply before the next
evaluation. A zero result reports a buffer protocol error. The browser can pass
a plan by itself to `install(ptr, len)` and then use
`evaluate_prepared(ptr, len)` for requests that omit the plan. A failed
installation clears the instance’s prepared plan.

## Viewer paging for indexed windows

Topics uses an indexed window for its public board. After scope admission, the
host reads the board in activity order and uses the same query for the next-page
check. A board read decodes only the requested prefix and checks one extra row.
The actor's page size is a local preference keyed by workload, scope, window,
and actor. It persists across reopen without changing the workload revision,
event receipts, or executable plan. The Topics startup transaction carries
existing preferences forward from the old Topics table.

The shared pager requires a host-provided, authorized ordered query. Topics
still supplies its archive-aware activity index and board projection. Cumulative
pages read a larger prefix each time. Cursor paging and source-authored index
declarations are separate work.

## Tabs in an authored screen

A template can pair an anchor's static `data-shell-tab` with a section's
`data-shell-panel`. Use the same lowercase name on each. The first rendered
section is the default. A section omitted by the template has no active tab. The
browser writes the selection to the current screen's `tab` parameter and
restores it on reload. Switching tabs or moving through tab history keeps the
current subscription. Tab anchors omit `href`, `target`, and verb bindings. They
can only change the tab parameter on the current workload and workspace address.
Normal links retain their own destinations. The server continues to authorize
every projected row and room request.

## Labels for references outside a public window

An authored `publicReferenceLookup` names a bounded public row window, a public
projected link collection, its source and destination key fields, and the
supplemental output and label fields. Both projections must use direct row
reads. The source key must appear in the actor's current window. Already visible
destinations are omitted. The lookup uses one scoped primary-key seek per
distinct off-window target and returns only the requested scalar fields from the
window's field set. It never reads from a private relation or changes the set of
links published by the view.

Topics uses this lookup for explicit reference labels. Archived metadata and the
activity ordering still come from the archive-aware board reader. Older Topics
artifacts use a reviewed declaration at load time. The same generic lookup
handles the result. This slice still scans the projected link collection and
does not introduce a general indexed join or text search.

## Authoring a public text index

`publicTextIndex("relation", "referenceField")` opts a field-locked public
issuer relation into native text columns and an index on the scoped reference
field. The host verifies the declaration against the installed executable and
field lock. The layout stores the original UTF-8 bytes in BLOB columns. It keeps
the issuer policy and scope checks of the plan. A relation with protected reads
or nontext fields cannot use this binding.

The native registry selects reads and writes by workload and relation. A
recorded layout must agree with a replacement artifact or the host requires a
checked migration. Existing typed FabriChat data keeps its field-lock table
identity, schema, and keys. Older JSON rows remain readable and move to the
typed table when updated. A separate workload must use its own locked relation
identity. This declaration covers indexed text keys. Lunch Poll's legacy ballot
tables still use their recorded column aliases and fixed mixed text/integer
formats.

## Authoring mixed issuer storage

`mixedIssuerStorage("relation", { field: "column" })` binds every field of a
field-locked public issuer relation to a fixed SQLite column. The verified field
types determine BLOB text and INTEGER storage. The binding keeps the engine's
issuer authorization and the host's scope checks. The shared row registry
chooses the physical table for writes, reads and replay. A row key can occupy
one backing table. Updating a compatible legacy JSON row moves it into typed
columns in the same transaction.

Lunch Poll declares the existing physical aliases for `periodVotes`. The host
registers the old ballot tables in historic databases without changing their
columns or rows, and keeps the transactional fallback for older shapes. A
replacement declaration that changes a registered layout requires a checked
migration.

## Restoring an installed relation's typed layout

Stop the compiled server and back up the database before converting a populated
JSON relation from an older installation. Pass the current digest returned by
installation or store inspection.

```sh
commonfabric-row-server --convert-typed-relation DATABASE WORKLOAD RELATION EXPECTED_DIGEST
```

The command supports a field-locked primitive relation with public reads and
writer access in a local unlabeled installed workload with one public instance.
It uses the store's normal writer fence, verified row schema, typed writer and
read index. It copies the original keys and values in one SQLite transaction and
leaves the plan digest, revisions and event receipts in place. It reports the
committed row count. Repeating a successful conversion reports
`converted: false` and zero rows. Restart the server normally after conversion.

The [disposable rehearsal](server/tests/typed_conversion.py) tests rollback,
reopen, writer and reader behavior, exact retries, an untouched sibling and
backup restore. The operation holds the writer for the scan and commit.

## Declared flow checks

The stateless CORE-99 entry point is `commonfabric_core_abi::check_flows`. The
native `commonfabric-core-abi` binary accepts one frame from standard input,
optionally followed by a newline. The Wasm `check_flows(address, len)` export
uses the same `alloc`, packed reply address and length, and `dealloc` contract
as `evaluate`. Its result has no plan handles and changes no installed state.

Version 1 uses compact UTF-8 JSON, including the object member order shown
below. Unknown fields, alternate escapes, whitespace within the frame, and
out-of-order members are rejected. Array order is preserved. Each side of a pair
is the join of its terms, and an empty side is the public label. `declared`
indexes the policies array. The other term kinds are `param` with `index`,
`field` with `relation` then `field`, `existence` with `relation`, `context`
with `value`, and `dynamic` with no extra member.

```sh
printf '%s\n' '{"version":1,"policies":[{"kind":"confidentiality_only","confidentiality":[[{"user":"did:example:alice"}]]}],"pairs":[{"source":[{"kind":"declared","policy":0}],"destination":[]}]}' |
  target/debug/commonfabric-core-abi
```

This request returns `{"ok":true,"verdicts":["refused"]}`. Other verdicts are
`allowed` and `not_static`. Policy kind `runtime`, dynamic inputs and
confidentiality atoms that depend on time yield `not_static`. The
confidentiality-only profile recognizes `user`, `displayable_to_user`,
`expires`, and `ttl`. Each result is a diagnostic for the supplied declarations.
Write-side integrity, binding, authority, and trusted verification of
derivations remain outside this entry point.

The decoder caps input at 64 KiB before parsing. It also limits policy and pair
counts to 128 each, clauses, alternatives, and terms to 16 per owner, and
subject strings to 256 bytes. The work estimate counts expanded clauses and
atoms on each side and caps the sum of pair products at 200,000. The allocation
export still has the workspace's general request buffer limit. The decoder
returns a stable error code for unsupported versions, malformed or noncanonical
frames, request limits, and unknown policy indexes.

## Local value operations

The native ABI binary accepts `--operation` for a local operation frame. The
default Wasm build exports `run_operation(address, len)` through the same
byte-buffer contract as `check_flows`.

```sh
printf '%s\n' '{"version":1,"family":"array","operation":"length","inputs":[{"kind":"array","value":[{"kind":"null"}]}],"fuel":1000}' |
  target/debug/commonfabric-core-abi --operation
```

This returns the binary64 encoding for length 1 and the charged fuel. Version 1
requires compact canonical JSON and bounds requests at 128 KiB, replies at 4
MiB, and the supplied fuel at 32 Mi units. Strings carry UTF-16 code units,
binary64 values carry 16 lowercase hexadecimal digits, and records carry ordered
key/value entries. The entry point runs local values without an installed row
plan or database. The ABI replay checks outputs, decoder faults, and fuel across
both builds using the checked-in JavaScript vectors.

The release also supplies a lazy `search.wasm` using the same `run_operation`
byte contract for the `search` family. It implements tokenization, text ranking
over caller-supplied rows, numeric vectors, and exact nearest distance. The
native CLI accepts these operations alongside the existing families. The Topics
worker requests this module on an explicit search and can preview zero matches
for a token-empty query. The application opens the authenticated search
subscription independently and uses the server's authoritative result. Topics
startup and Lunch prediction do not request the search module.

The worker also accepts canonical text operation frames and loads `text.wasm`
lazily. NFC, NFD, NFKC and NFKD use pinned Unicode 17 data and preserve lone
UTF-16 surrogates. The text module also provides the bounded regexp subset. A
Topics query does not load this module.

The same lazy module accepts verified scalar callbacks for dense local arrays.
Callback operation frames carry the tagged array, lowercase-hex canonical CRSF
module and tagged integer entry index. Reductions may also carry an initial
accumulator. Every callback uses the pure interpreter and shares one call
budget. Callbacks accept scalar elements, with an optional numeric index for
maps, filters, finds and reductions, and run entirely on the detached input.

To compile a detached numeric array function, run
`deno run --frozen --allow-read --allow-env base/pattern-compiler/src/cli.ts --array-kernel path/to/function.ts`
from the repository root. Invoke operation `structured` in the `callback` family
with the numeric array and compiler output as a UTF-16 value. The compiler
lowers a local numeric accumulator updated by `for … of` or `forEach`, and
`flatMap` with numeric array literals and conditional branches. The runtime
checks every scalar edge with the function verifier before execution, and all
iterations share one fuel budget. These kernels run on detached arrays.
Installed row plans also admit the direct Number addition reducer over a
declared Integer field in row-key order. The source is
`rows.toSorted(compareRowKeys).map(row => row.value).reduce((total, value) => total + value, 0)`.
It folds only rows already admitted by the relation read policy. The shared
numeric interpreter spends one fuel budget over at most 4,096 visible rows. The
ordinary store still constructs the query image and orders matching rows. The
installed row-local flatMap subset is described below. General loops over
detached arrays run through the structured kernel.

The packaged local build measures 239,214 gzip bytes for the default module,
105,848 for search and 175,183 for text with callbacks and structured kernels,
totaling 520,245 bytes. The default module has a 250,000-byte provisional guard.
These measurements exclude JavaScript and headers.

## Kept row-local flatMap

The compiled local host materializes supported row-local flatMap projections
when the author marks the result `Kept`. Changes to a source row replace that
row's emissions with the same stable subkeys in the event transaction. The host
reads the bounded output from SQLite and filters issuer-owned rows before
returning them. Each rendered notice exposes a stable occurrence key and the
source row ID accepted by its edit and remove verbs. A stopped upgrade can
rebuild the kept output from all source rows in the cutover transaction. A local
source that uses this projection is
[`notice-items.ts`](../../row-patterns/samples/notice-items.ts).

The portable differential builds the same evaluator with the Wasm feature
`kept-flat-map` in a separate target directory. This artifact is for evaluating
these plans off-host. Installed kept views use the authoritative SQLite read and
transfer no additional Wasm to the browser. The default, search, and text
release modules keep their normal feature sets.
