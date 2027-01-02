# Native pattern compiler

The compiler uses `commonfabric_core_ir::bundle` for the PLAN-92 manifest,
source hash, and CFSB version 2 encoding. The source identity covers the entry,
source files, and optional canonical lock. A hash of the transport frame is a
different value. The compiler subprocess uses separate request and response
frames.

## Compiling local files

From `runtime/core`, run the compiler on a trusted local entry.

```sh
cargo run --offline --bin commonfabric-compiler -- \
  --compile compiler/tests/fixtures/tasting.tsx \
  --out-dir /tmp/tasting
```

The entry's directory is the default source root. Pass `--root DIR` to include
shared modules. The entry and each import must resolve inside that directory.
The compiler follows static relative imports and re-exports within that
directory, including extensionless paths and directory indexes. It writes
`root.plan`, `root.debug`, `root.lock` and a plan and debug frame for each link.
`manifest.json` lists the files, plan hashes, flow counts and links in
installation order, and names the compiler's version as `compilerVersion`. When
the checker reports a flow notice it also includes the bundle's `flowNotices`
count. The command prints notices to standard error and the manifest path to
standard output. A notice with the rule LANG-126 marks a lookup in a handler
that reads every row, and is not part of the count. Append a plan's debug frame
to its executable to decode it with `decode_plan`.

A change after which the compiler can give another plan for the same source or
refuse it, or the verifier can refuse an installed plan, adds a file to
[`plan-changes/`](plan-changes/README.md). The number of these files, plus the
changes listed in `src/version.rs`, is the compiler's version, which each plan's
source record names.

Before parsing, the compiler checks each source module for excessive nesting,
long operator chains and a total of more than 2,048 syntax markers such as
opening delimiters and operators. Each diagnostic uses D16 and points to the
first excess marker. For a module over the total, move helpers or views into an
imported file. Flattening a single expression can help with nesting, but a flat
list of expressions still counts toward the module total.

In source modules and guest scripts, each operator chain can contain up to 256
operator markers. For example, `+` contributes one marker and `&&` contributes
two. Guest scripts are exempt from the 2,048-marker module total.

Choose one flag for a durable lock. Its path may be the output directory's
`root.lock`.

- `--init-lock FILE` uses 32 fresh random bytes for the lineage and refuses to
  overwrite an existing lock.
- `--lock FILE` reconciles an existing lock and saves changes.
- `--check-lock FILE` rejects declaration changes and leaves the lock untouched.
- `--stored-lock FILE` compiles the source that the lock was made from. It also
  leaves the lock untouched, and it accepts a lock that numbers requests, child
  patterns and other calls by their order. The compiler cannot check that the
  lock belongs to the source. With the lock of another source, a request can
  take the stored state of a different one, so use the two only as they were
  stored together.

For independent saves, pass `LockMode::InitWithLineage([u8; 32])` with a fresh
identity from the caller. Reusing that input reproduces the same plan. Use
`Check` or `Update` with the returned lock to preserve identity. Plain
`LockMode::Init` and the CLI without a lock flag derive a deterministic
compatibility lineage from the pattern names. Two independent saves with the
same names would share that lineage.

With no arguments the binary runs one isolated request using framed standard
input and output. The filesystem mode calls `compile_in_process` directly.

`commonfabric-compiler --check-tests FILE...` compiles each named native test
and its imported patterns. It reports diagnostics for every failing file or the
total number of cases on success. It writes no plans and runs no steps. Use
`bin/cf test patterns/` from the repository root to execute them.
`deno task check-row-patterns` uses both `--compile` and `--check-tests`. The
library's `check_types` alone cannot detect errors in lowering or plan
verification.

`commonfabric-compiler --compare BEFORE_DIR AFTER_DIR` lists the differences
between two output directories of one entry as JSON, each with a kind from the
fixed list in [`compare.rs`](../verify/src/upgrade/compare.rs). `urgent` marks
the kinds that a reviewer looks at first. The later compile has to start from
the lock that the earlier one wrote. `refused` lists the earlier plans that this
build's verifier no longer accepts. `deno task compare-row-plans` runs it over
every pattern of the base commit, and over those of the language survey that
tests install.

## Module exchange declarations

`check_types` returns subject-independent templates in each defining module's
`exchange.policies` map. Each `exchange.references` entry links a `PolicyOf`
source offset to the defining module, export and policy digest. Export each
`exchangeRule` as a constant and include it once in one exported `exchangeRules`
array in the same module. A reference uses `PolicyOf<typeof rules>`. Imports and
re-exports retain the defining symbol. The module identity uses the PLAN-92
manifest of that module and its transitive source imports, without a lock. The
policy digest holds the 32 bytes of the fid1 hash over the domain and manifest
in CFC §4.3.6.

The executable carries the selected policies and their digests. The
[executor](../exec/src/cfc/exchange.rs) binds each policy to the space where the
plan is installed. The [kernel](../kernel/src/decisions/exchange.rs) applies a
rule only to the matching policy alternative. Two forms compile.

- A reader rule adds the authenticated space reader as an alternative for that
  access, as in the
  [reader example](../../../patterns/examples/cfc-exchange-rules/direct-release.tsx).
  Every other clause still applies. A write to a public field still needs a
  label that fits that field.
- A transformation rule matches a verified local export, optionally with nested
  `inputWitness` requirements including the custody seal. It can add the seal as
  a reader or release the matching alternative. A clause is removed only when
  every alternative in it is released. The [verifier](../verify/src/plan.rs)
  recognizes the operation only with an independent host measurement for that
  exact executable and operation. The server supplies it for a plan that is
  known to come from its source, and `cf test` for every plan that it compiles.
  The function of a handler has none. Endorsing a UI control does not endorse a
  transformation.

Other rule forms give a compile error. A signed action cannot serve as a module
exchange guard. A separate `UserRole` clause still applies after exchange. See
[Review a saved copy](../../../docs/common/patterns/compiled.md#review-a-saved-copy).

## Captured lists

A keyed JSX list can read an earlier stage of its own query. For example, a
callback on filtered rows can look up the first match in the full sorted list.
For a strict list of scalar records built from stored rows with `map`, `filter`
and `toSorted`, the compiler can pass the earlier rows to the callback as an
array. The query builds that stage once and preserves its order and labels. The
callback still pays on each row for a lookup that depends on the row. Replaying
a list across a mutation of its source or captures fails the compiler's replay
check.

## Values shared by the rows of a list

A list callback often reads a value that is the same for every row, such as a
total or a lookup table made above the list. When that work contains a loop, a
read of a collection or a search, the compiler moves everything that does not
depend on the row into one function. The query calls it when it reaches the
first row and passes its results to each row, so an empty list calculates
nothing. Work written directly in the callback counts too.

Each value reaches the row as if the row had calculated it. It keeps its label
unless it travels in a record, as described below, and an array of references
can hold more rows than an array value may. Every row joins the labels of
everything the shared function read. A fault in the function fails the list even
when no row uses the value. If a row would also have failed, the shared fault is
the one reported.

A step that can fail, such as a check that throws, takes no authorship from the
values after it, whether or not the rows share it (LABEL-116).

These stay with the row:

- Scalar steps that need no shared value. Repeating them is cheap, and it keeps
  direct uses of an input visible to editors, links and index reads.
- Work written inside a condition, a loop or a nested callback that depends on
  the row.
- A new array that the callback passes to a function that changes it.
- All work, when the pattern's body asks for an embedding or files an issue.
- All work, when more of its results are lists of rows than there are parameters
  left for them, as described below.
- All work of a list that needs more than is left of the compiler's allowance
  for sharing, which is 262,144 instructions looked at in a build. The allowance
  is separate from the work budget, so sharing does not use up that budget.

The compiler reports the last two with a notice at the list.

A function has at most 64 parameters, because the verifier keeps the parameters
that a value comes from as the bits of one number. When the rows use more shared
values, the last parameter before the row is a record that holds the others, and
each row takes them out again. Single values and texts go into the record before
lists, maps and objects do, and values that are calculated late before early
ones. A value in the record can also take the label of what the shared work read
for the others, so it can be more confidential than in a parameter of its own,
and never less. A list of rows never goes into the record, because such a list
can be longer than a list in a record.

Each `filter`, `map` and rendered list shares its own values. A value that two
of them use is calculated once for each.

## Handler state bindings

A handler's state type can list fields that the handler never uses. The compiler
omits these fields from the handler and its helpers, as if the author had left
them out of the type. So an edit to a `PerSession` draft runs in the browser
even when the browser does not hold every other field of the state type, such as
a list of people given as an input. Passing a reference unchanged into a
conditional arm or back to the start of a loop does not count as a use. Reading
the field counts even when the handler discards the result.

A row that the handler captures keeps its binding. A handler has no input for a
member of an instance: it reads the member through the reference when its code
gets there. A call of `isUnavailable` or `isSyncing` about a member of an
instance checks its availability without reading its value. The compiler derives
the handler's effects and binds its verbs after assigning the remaining slots.

## Handler draws and display properties

A handler can call `ctx.random()` for the next number in `[0, 1)`. Each draw
uses a separate ordinal in a stream keyed by the space identity and event
ingress. Replaying the same ingress with the same space key starts the same
stream. The evaluator receives those two inputs independently of the host's
recorded `random_seed` field. Views cannot draw. Use `Number.isFinite(n)` to
check a numeric result, including one computed in a view.

Use `n.toFixed(digits)` to format a number as decimal text. Omitted or undefined
precision selects zero. The library truncates numeric precision toward zero and
raises a range fault outside 0 through 100. It rounds the binary64 value,
choosing the larger magnitude at a tie. At magnitude `1e21` and above it uses
the ordinary number string.

When a JSX `map` expands a fixed tuple into children, each child keeps its own
conditional branches. A button inside a branch displays and submits values from
the same iteration. The lock names the source branch once. Additional copies use
private template IDs within the plan.

A reviewed control declares `data-ui-action`. The nearest surface in the
template declares `data-ui-pattern` and `data-ui-event-integrity` together. The
latter lists the ordered certification names separated by spaces. All three
attributes take nonempty quoted strings. The verifier checks the binding against
the field's contract. Only a verified gesture on a matching control can supply
evidence for that write.

A native `input`, `textarea` or `select` supplies the event's `type` on its own
`onInput` or `onChange`. A literal checkbox or radio input supplies `checked`.
Other literal input types, inputs with no type, textareas and selects supply
`value`. A dynamic input type guarantees only the event's `type`. Native
`onClick`, `onPointerDown`, `onPointerUp` and `onPointerMove` supply `fractionX`
and `fractionY`, the place in the element. An activation with the keyboard has
no place, so a handler takes them in optional fields. Other native events,
including form submissions, supply no fields. `oncf-drop` of a `cf-drop-zone`
supplies the dropped row as `sourceCell`, which only a field for a row takes,
and the place in the zone. A component supplies only the fields of its own
declared gesture. The
[host's event contract](../../client/README.md#event-arguments) also applies to
optional handler fields and named event interfaces. Requesting a rendered
property, an echoed value or an undeclared field is a compile error.

The display controls `cf-text`, `cf-heading`, `cf-separator`, `cf-progress`,
`cf-tones`, `cf-hover-reveal`, `cf-chip` and `cf-list-item` take plain values of
the component's own types, such as a text's `variant` and `tone` from their
named lists and a heading's numeric `level`. A name outside a list and a
component attribute the table does not declare are each a compile error. The
attributes every element takes, such as `className`, `slot`, `role` and
`aria-label`, are accepted too. A handler bound to one of their events reads
only fields the control sends. A control sends only what the person entered
(CLIENT-30), not a property the pattern set, so a chip's `cf-click` and
`cf-remove` and a list item's `cf-click` send nothing, and a list item's
`cf-expand` sends `expanded`. A handler that takes `void` binds to any of them,
and one that needs the label binds it from the view, as in
`oncf-click={() => pick({ label: item.label })}`.

`cf-keybind`, `cf-collapsible`, `cf-resizable-panel-group`, `cf-resizable-panel`
and `cf-resizable-handle` follow the same rules. A keybind matches by `code`:
its `key` attribute is not declared, because JSX keeps `key` for list identity.
It sends the key that matched as `code`, `key`, `alt`, `ctrl`, `meta`, `shift`
and `repeat`, but not its own `name`, and a collapsible sends `open`. A panel
group's `cf-resize` carries an array of sizes, which an event cannot, so no
handler binds it.

The component table accepts `cf-empty-state`, `cf-message-input` and
`cf-image-input`. Each takes its values as properties. A property takes public
data only, unless `viewer_property` in the
[verifier](../verify/src/plan/viewer.rs) lists it as one that stays in the
viewer's page. The compiler refuses a `Confidential` value for any other
property, even where the page shows it only under a condition or for some rows.
A `cf-code-editor` can still be bound to a private `Text` with `$value`, because
that text comes in the editor's own stream, whose readers the server checks. The
compiler leaves a case to the server when it cannot be sure, such as:

- a reference to a row or an instance, whose label is known only at run time;
- a private `value` of a text control, which follows CLIENT-62;
- a private list of an editor's decorations, for which the server sends an empty
  one;
- a part of a record or list that the pattern makes from public and private
  values, and a result of a pattern called with both.

Component registration does not add a browser control implementation or extend
the event payload types the verifier accepts.

`cf-cfc-label` observes a public `$value`. `cf-author` displays who wrote a
bound `$value` from its integrity label. Only the runtime supplies this
information. `cf-cfc-render-boundary` takes a static `maxConfidentiality={[]}`
and allows static markup and public text holes. `cf-custody-answer` accepts
`$terms`, `$policy` and `$output`. These bindings confer no authority to release
a value or publish an answer.

## Files in a compiled view

Bind `<cf-file oncf-files={add}/>` to a handler whose event type is
`{ files: { file: BlobRef; name: string }[] }`. The host sends one event for the
successful uploads in a selection. It supplies the receipts separately from what
the handler reads. Store a reference in a field, copy it, compare it with `===`,
or read its media type (`.type`) and byte length (`.size`).

Use the reference as `src` on `img`, `audio`, `video`, or a download control
such as `<cf-file src={entry.file} name={entry.name}/>`. The host resolves each
source through the field in the viewer’s current projection.

For `cf test`, import `mockFile` from `@commonfabric/pattern-language/test`. The
call `mockFile("text/plain", "glaze")` supplies a reference in the test space
with the digest and byte length of the given UTF-8 text. It exercises the
pattern’s handlers and outputs without contacting an upload endpoint.

## Testing rendered controls

A test in `patterns` can also import and re-export files in
`patterns/system/cfc/trusted-surfaces/`. The test loader checks the resolved
paths and symlink destinations against the test directory and this shared
directory.

In a native pattern test, reference `rendered-controls.d.ts` with a relative
TypeScript triple-slash path directive. Import `control`, `field` and `button`
from `@commonfabric/pattern-language/test`. A named control selects an
accessible role and name. An empty name also matches a tag, including
components.

- `ada.sees(control("cf-badge", "").count, 2)` counts matching nodes.
- `ada.sees(control("cf-badge", "").all.textContent, names)` checks the entire
  sequence in the delivered view's order.
- `ada.sees(button("Done").style.backgroundColor, "blue")` reads the inline
  declaration. A single read requires exactly one visible match. Use
  `.className` for the class attribute and `.textContent` for child text.

Tests read the actor's delivered projection, including active branches and list
windows. They cannot observe styles from a stylesheet or browser layout. For
`cf-message-input`, fill the field and then press it. The compiled `cf-send`
binding receives that session's draft as `message`. A successful send consumes
the draft. An arrow can add a value of the view with
`oncf-send={(e) => submit({ round: state.round, message: e.message })}`.

An interactive `cf-chip` and every `cf-list-item` are buttons named by their
label, or by their default-slot text where they have some. A removable chip adds
a button named `Remove` followed by the chip's name, such as `Remove Alice`. The
trigger of a `cf-collapsible`, the child in its `trigger` slot, is a button too.
A press sends the events the component sends for it, each as its own gesture: a
chip's `cf-click` and `click`, its remove button's `cf-remove`, a list item's
`cf-expand` with the new `expanded` state when it is expandable and then its
`cf-click` and `click`, and a trigger's own events and then the collapsible's
`cf-toggle` with the new `open` state. A literal `expanded` or `open` sets the
initial state, which defaults to false. Unless the view binds that property to a
changing value, the component flips its own state with each press by the same
actor. In a list, that state follows the row when earlier rows leave. Slots work
the same inside fragments and conditional branches. A disabled list item sends
nothing, even as a trigger. A disabled collapsible skips its toggle but still
lets its trigger respond. The first refused event ends the press.

Import `controlTest` from the test module to type a test with reviewed buttons.
It declares a native `test` with two additional step forms.

- `ada.presses(button("Save"))` signs a paired button's projected disclosures.
  `ada.presses(button("Shortcut")).refused("label")` checks that an ordinary
  button bound to the protected handler cannot write.
- `ada.reviews(button("Save"), "Save", "Review", ["Review"])` signs an
  activation with Ada's test identity. The selected button must be enabled, have
  matching static action, surface and integrity declarations and bind the
  reviewed handler on the singleton row. The handler contract must match the
  action, trusted surface and required event integrity.

On `cf-author`, `.textContent` gives the byline for the viewer. It comes from
the integrity label of the bound value. Check the displayed text separately on
the control that shows it.

## Linked patterns

Select an entry with a default export or a single top-level pattern in the entry
module. The compiler reconciles one lock for all reachable declarations. Each
entry in `CompiledPlan.links` contains an executable, hash, debug frame and D18
report. Install the links in order with `InstalledPlan::install_with_imports`,
then check the entry with `verify_plan_with_imports`. A parent names each child
by its verified hash.

A named pattern imported directly, through a re-export, or through a namespace
can appear in JSX or supply a view through a call followed by `[UI]`. Within a
collection map the child follows the row identity. Name separate calls when two
applications of one pattern would otherwise have indistinguishable sites. A
child handler can share a parent singleton field. Its binding retains the
provider's row shape, field ID and policies. A child that needs different
providers for the same writable input requires separate declarations.

For a pure value library, pass scalar inputs or constants in a record. The
compiler projects the library result in the caller and also emits the library
plan. A function in the pattern or in a handler can use a library, and can be
called in several places. A function outside of them cannot. A pattern can also
pass such an instance to one part, which shows the values that its `InstanceRef`
names. The `InstanceRef` declares `[UI]?`, because the library has no view. D18
checks each plan and follows argument influences through nested applications.

## Survey coverage

Run `cargo test --offline --workspace --test survey` from `runtime/core`. The
tests read the survey files from `base/pattern-language/survey`. Topics has two
entry points. Each run collects and checks the selected entry's reachable
modules. The compiler rejects a bundle with surplus modules under PLAN-91.

Lunch Poll (`main.tsx`), Topics (`main.ts`), and Topics UI (`ui.tsx`) require a
single declaration of each field and its policies. Put `WriteAuthorizedBy`
inside `PerSpace` and outside `Default` on the original field. Where the policy
names its own handler, give the handler constant its written type
`(state: State) => Verb<Event>` (LANG-9, LANG-101, LANG-102).

For executable entries the tests compare the canonical bytes, plan hash, lock,
and D18 flow report from both compiler hosts. They decode the executable and its
debug frame, run `verify_plan`, and replay the generated Rust lock in check
mode. The checked-in Lunch Poll, Topics, Home and FabriChat fixture locks have
different declarations. Check mode rejects them with PLAN-11. Migrating those
declarations requires explicit decisions about identity and retirement.

Run `cargo test --workspace --test compiled_execution` from `runtime/core` to
execute the plans in the native evaluator. The compiler does not depend on the
evaluator, so the tests are in the `workloads` crate, which links both. The
tests supply an authenticated in-memory snapshot, apply admitted changes, and
read back projections. Lunch Poll exercises profile integrity, host
authorization, public write ceilings, vote authorship, tallies, and vote
removal. Topics exercises tagged actions, comment counts, and text search.
Topics UI files a batch, selects a topic, posts a reply, and filters the
displayed topics.

The Topics `setSearch` handler changes a private query and a public mode
atomically. The native test checks the search projection after the handler
stores both values. The UI entry changes these inputs in separate handlers.

## Composite fixtures

The four source bundles in `tests/fixtures/composites.rs` exercise composition
independently of the survey files. The lowering tests compare both compiler
hosts and replay the lock. The native tests render through
`commonfabric_core_exec::render::Composition`. Home adds, removes and re-adds a
favorite, with a summary over the collection and an item view per row. FabriChat
links replies to messages, routes a thread editor event and checks the room and
thread drafts against two principals.

Mixed List reads note and task variants, verifies title certification, and sorts
unread items. Updating a shared `Writable<boolean>` removes or restores the
owning row and its renderer. Mixed Board creates cards for existing providers
and projects three ordered columns with counts. A move changes the provider's
`Writable<Status>` and the card's order together.

A `RequiresIntegrity` term with the `PolicyCertified` atom URI and a literal
`policy` uses the compiler extension `POLICY_CERTIFIED`. Its single text
parameter is the policy ID. The native test supplies the corresponding kernel
integrity floor through `World.integrity`. Other hosts must supply that binding
to read the field. The portable IR atom registry has no entry for it.

## Unmodified survey entries blocked during type checking

Both compiler hosts return the same diagnostic for each entry. Rejections
produce no executable, plan hash, updated lock, or flow report.

| Workload    | Source            | Stage  | First blocker                                                         |
| ----------- | ----------------- | ------ | --------------------------------------------------------------------- |
| Mixed List  | `main.tsx:196:36` | Typing | The `satisfies` annotation uses `object` for `[UI]`, outside LANG-100 |
| Mixed Board | `main.tsx:260:23` | Typing | The handler expects detail from an event that sends none              |

## Explaining handler writes

`check_types` and compilation both check declared handler flows. The checker
follows references from each pattern through captured handlers. Each binding
uses the owning pattern's fields and write policies. For a handler with multiple
owners, the diagnostic names the pattern and its location. An unbound
declaration uses its own state for this check, even in a bundle with only one
pattern.

A single-pattern plan reserves IDs and emits bodies for all reachable handler
declarations, including unbound actions. Lowering checks those bodies against
the plan's actual fields and can still reject a policy conflict or a refused
flow. A lowering error in one handler can appear alongside a flow diagnostic in
another. For a supported write the kernel's answer on the paths reaching it
determines the diagnostic (PLAN-80).

- If every reaching path is refused, D18 stops the check or build.
- If some paths are refused and others allowed or live, a D18 notice names one
  refused path. A later observation that causes a refusal at commit also
  produces a notice at the staged write. Successful checks return notices in
  `CompileResponse::Analyzed.diagnostics`. A build adds the notices from
  lowering there: `VIEW-11` for a read that scans or searches a collection,
  `CLIENT-50` for an event that the browser cannot predict and `PLAN-104` for
  what a guest receives. Each compiled plan also carries its own notices in its
  debug frame.
- A live path alone supplies no refusal to report. Lowering still checks the
  emitted policies, including any influences from linked inputs.

For example, suppose a public condition guards a confidential test. If the test
succeeds the handler returns. Otherwise it continues to a write of a constant to
a public field. There are two ways to reach the write. One skips the test and
one observes it. The checker reports a mixed flow. The early return is a third
completion with no write. If the handler always returns after the confidential
test, only the path that skips the test reaches the write.

For a direct field assignment, a joined trace can include reads skipped on an
allowed or live path. The compiler matches the handler, each helper call,
assignment, field and read locations. It retains unresolved and ambiguous
influences and asks the kernel to check the remaining declared policies against
the actual ceiling. For linked inputs the compiler checks the child first, then
includes the parent's contributions for each retained read and checks again. If
those checks succeed, the joined site is decided at run time. The plan keeps the
full trace. This refinement excludes guest writes, indirect destinations,
unresolved ceilings and assignments with multiple visits at the same call path.

The checker first looks for a fixed confidentiality clause in the effective read
floors. When there is none, the source check has no declared restriction to
report and skips building path histories. A check with no diagnostics can also
have a residual. Lowering and live checks still run. Call
`explain_flows(&request)` for the witnesses behind the diagnostics, including
definite refusals. A handler outside the supported subset reports a source range
and the reason analysis stopped. A type error or a hard limit rejects the
request.

- Each write path names the reads of the value, destination and control.
  `observed` also includes earlier reads, even when their result is discarded.
  Follow `choices` through the test table and `origin.calls` through the call
  table. Each source range uses half-open UTF-8 byte offsets in its own file. A
  helper summary can serve several invocations with different actual arguments.
  Allocation IDs in `mutations` are local to one handler report.
- Follow `completions` to see later observations and the other staged writes.
  Each write's `outcome` describes its reaching paths at the assignment. A
  normal completion's `admission` maps staged write indices to the kernel's
  verdicts with the final observations, including on early return. A fault
  abandons the batch and has no admission entries. The emitted verdict stays
  live when the final label can change the result, including when a write can
  depend on the value it replaces. Without a path history the compiler
  conservatively considers the final branch and all staged operands together.
- The kernel compares the fixed parts of declared confidentiality labels.
  `Allowed` and `Refused` describe these pairs on the paths considered. A known
  floor can suffice for a refusal. `Runtime` includes live inputs, selected
  references, variable labels and unresolved policies. `Mixed` requires both
  decisions and no unresolved path. An unreachable direct write has no path.
  None of these results permits a check to be skipped.

The analysis can retain up to 16 alternatives at a join, eight loop iterations
and eight nested helper calls. It tracks mutable locals and aliases, constant
fields, overlapping elements, short circuits, loop exits, explicit throws and
possible integer faults. For straight-line `find` and `some` predicates it
separates an empty collection from a visit to a symbolic element. Other
callbacks, unresolved iteration bounds, recursion and unsupported syntax can
leave a residual for the entire handler. A path is a possible explanation. The
analysis does not solve arbitrary predicates. The `work` field counts additional
work per handler binding. Checking and lowering share the request budget.
Exhausting it rejects the whole request with D16.

## Inspecting emitted observations

Call `observations::analyze(&compiled, limits)` on a `CompiledPlan` to relate
source reads to the original executable and debug frame. This opt-in Rust API
checks each hash, verifies each executable with its imports and checks trace
roles and byte ranges against the debug frame. The report lists the linked plans
in dependency order, then the selected root. Keep the plan index when joining
results. Two declarations can have identical bytes. An application's static
targets are the matching declarations that precede it in installation order.

- Look up a file and byte range in `origins`. Each occurrence names the plan,
  verdict, trace kind, position within that trace and debug span. Use
  `flow_sites` to reach the exact function, block path and instruction. The
  debug frame retains the call chain.
- Inspect `instructions` and `queries` for the direct observations at a site.
  The same payload can reach two different slots. A point read can observe
  absence. A scan observes membership and order. A filter can affect a count
  even when its predicate contributes no returned field. A search returns only
  its hits, so its target, ranking function and index observe membership as well
  as order. A length read in a helper counts the source array passed to that
  helper. This trace follows array identity through copies, branches, calls and
  returns. It stops at mutable locals and operations that create another array.
  Query `flow_indices` include possible consumers from verified function read
  summaries. A read's candidate query roles say whether the match came from a
  callback, an input ID or a lock name. Name matches can be ambiguous when a
  trace omits the input ID.
- Follow `contexts` to query callbacks, handlers, effect requests and responses.
  Each view in `outputs` identifies its final query node. Each application keeps
  its own formal bindings, including template columns and arguments supplied by
  instance creation. A reference whose provider is chosen at run time has no
  static target. Use `inputs` and `policies` to locate declarations for local
  and inherited reads in the bundle.

The tables cover direct operands. They omit the marker lookup for `Issue`, the
sink for `Embedding`, live clearance for `PrincipalOf`, row existence behind
field reads, the absence that selects a numeric aggregate's empty default and
fault exits.

The compiler checks local flows and checks them again after substituting bound
influences. The report preserves those influences and records the verifier's
answer separately in `bounds`. A declaration can be dynamic, fall back to
dynamic or retain its proposed bound. Source annotations are diagnostic
evidence. The verifier checks executable claims, while names and source
correspondence remain unauthenticated. The report grants no authority. The
kernel still checks live labels, grants and integrity. Analysis uses its own
`work_budget` and `max_nesting_depth` limits. The default budget, which is also
the maximum, is 8,388,608 work units. D16 discards the entire report on
exhaustion.

## Measuring verifier demand

The `flow_demand` example reads trusted local compiler artifacts in installation
order. Pass the linked `.plan` files in manifest order, followed by the root.
For the single-plan example under “Compiling local files”, run this command from
`runtime/core`.

```sh
cargo run --offline --example flow_demand -- /tmp/tasting/root.plan
```

Each row gives the parameters the verifier sees used by a multi-argument pure
function. For an all-parameter result join with an empty effect summary, the
example tries joining only the used parameters, then tries the empty join. A
dash means no trial applied. A successful verification can still fall back to a
dynamic label. The example verifies each changed claim on a separate copy with
the original imports. It installs only the original artifacts.
