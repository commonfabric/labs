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
function, 1,048,576 UTF-16 units per string, and 1,048,576 total string units
each for constants and input arguments. The verifier works on an in-memory
function. The compiled-row evaluator runs JSON-plan integer addition and Boolean
negation through these verified scalar functions in both builds. The adapter
keeps JSON input and output validation at the row boundary. Its operands carry
empty confidentiality labels because the playable engine enforces its own
row-level permissions and does not yet supply per-value CFC labels to the
interpreter.

The scalar-function section has canonical bytes independent of JSON plans.
`function::codec` puts the versioned header and function table first. Lists and
indexes use minimal unsigned LEB128. Integer constants use ZigZag encoding,
binary64 constants use eight big-endian bytes with one canonical NaN, and string
constants use the extended UTF-8 storage format. The decoder refuses overlong
encodings, invalid UTF-8, truncated sections, and trailing bytes. It preserves
unpaired surrogates distinctly from the replacement character.

`InstalledProgram::install` decodes and verifies the section once and computes
its SHA-256 digest. The JSON row-plan adapter uses these immutable installed
modules for its scalar primitives.

Run both builds from `runtime/core`.

```sh
cargo test --locked -p commonfabric-core-verify -p commonfabric-core-reference
cargo test --locked -p commonfabric-core-verify -p commonfabric-core-reference --target wasm32-unknown-unknown --lib
```

## Full plan functions and handlers

`plan_exec::interpret` and `plan_exec::interpret_handler` run the structured
function bodies of an authenticated `ir::plan::ExecutablePlan`. Arguments follow
the function's entry-block parameter order. The caller supplies the execution
profile's library operation table, the event's clearance and identity context,
and a snapshot of rows, context values, and resolved policy. The bootstrap
`interpret` entry point above continues to take a verified scalar body.

The reference interpreter uses explicit frames and one branch label for the
whole run, including calls and loop back edges. Compound values carry separate
shape and component labels. Locally allocated collections support mutation
through aliases. Values returned or handed to the store or outbox are snapshots.
`Undefined` represents a missing stored value. `Null` is a distinct transient
value, and a stored write containing it faults.

Row operations use a run-local overlay. The batch records row changes,
creations, removals, collection edits, instance requests, sent events, and
effect requests. Every staged source contributes to the label of the atomic
admission decision. The label of a replaced collaborative text contributes too.
A shared place whose readers name the acting person can hold another person's
row or value. If its stored label names readers, the decision to change or
remove it must fit whoever may know of the row. A replaced value's label
contributes if the decision only fits with it (LABEL-131). Deleting a row writes
its membership and each field. The writer must satisfy all their writer
requirements (LABEL-47, LABEL-103). A list's write ceiling bounds membership
(LABEL-80). When it names the acting person, the membership check uses the
current writer's bound. A value that another person stored can have a different
label, so that label also contributes to admission. A field's own ceiling only
limits the destination. Replacing a field requires admission confidentiality to
fit the field's declared label joined with the relation's existence label. Under
CFC §8.12.4.1, an overwrite is checked against the declared floor only, never
against the previous value's integrity. So a replacement may drop the previous
value's evidence if the field declares no floor. The stored replacement carries
the attempted integrity alongside admission confidentiality. A personal field
adds its declared readers to the stored value and the observation of the run,
independently of the label on the old value. A fault discards the whole batch.
`Run::apply_rows` advances an in-memory snapshot for a subsequent event. The
host owns transaction delivery, including dispatch of staged sent events.

Direct queries recompute from the snapshot and the overlay. The reference
evaluates scans, array bindings, reference lookups, point reads, filters, maps,
joins, groups, windows, unions, and distinct keys. It also evaluates indexed and
recomputed search over authorized rows. Its search windows retain the hit's
measure, input order, and identity in the cursor. It preserves field labels
separately from the labels of membership and order. A mixed-label relation
supplies a stable existence ceiling in the world or its membership policy.
`RowExists` uses the same confidentiality label for presence and absence and
carries no integrity witnesses. Query materialization and `RowGet` apply the
same field integrity requirements. Distinct projects the fields of its key. A
window compares the explicit keys, the upstream order, and the row identifier in
that order. Each row returned by a window query exposes that position through
`Datum::query_cursor()`. A host can save the cursor in `World::cursors` under an
opaque token labeled with the row's label. Passing that token as the next
window's anchor seeks after the saved position even if the row was deleted. A
`SnapshotReader` supplies host-owned reads such as bound queries, indexed
searches, outputs, and collections. It receives the staged batch and supplies
the labels of its results and work. Local query graphs that require host
bindings, indexes, or audited skip reads fail closed.

The fixed reference charge is one unit per instruction, exit, block entry, call,
loop iteration, library entry, and commit check. Constants, collection walks,
snapshot materialization, and the operation library charge their work against
the same budget. The observer projection checks the outcome, change entries, and
fuel using kernel clearance. Hidden results and faults produce the same refusal,
and a readable compound shape can expose individual readable leaves.

The paired-worlds suite exercises the IR instruction and exit inventory and
compares handler traces through the observer projection. A test-only control
disables branch propagation and verifies that the same comparison detects a
leak.
