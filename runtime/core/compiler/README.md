# Native pattern compiler

The compiler uses `commonfabric_core_ir::bundle` for the PLAN-92 manifest,
source hash, and CFSB version 2 encoding. The source identity covers the entry,
source files, and optional canonical lock. A hash of the transport frame is a
different value. The compiler subprocess uses separate request and response
frames.

## Compiling local files

From `runtime/core`, run the compiler on a trusted local entry.

```sh
cargo run --offline -p commonfabric-core-compiler --bin commonfabric-compiler -- \
  --compile compiler/tests/fixtures/tasting.tsx \
  --out-dir /tmp/tasting
```

The entry's directory is the default source root. Pass `--root DIR` to include
shared modules. The entry and each import must resolve inside that directory.
The compiler follows static relative imports and re-exports within that
directory, including extensionless paths and directory indexes. It writes
`root.plan`, `root.debug`, `root.lock` and a plan and debug frame for each link.
`manifest.json` lists the files, plan hashes, flow counts and links in
installation order. Append a plan's debug frame to its executable to decode it
with `decode_plan`.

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

The supported declaration forms are a space reader granted the matching user
alternative, and a verified local export with optional nested `inputWitness`
requirements, including the custody seal. The latter rule can release its
alternative or add the seal as a reader. A clause is removed only when every
alternative in it is released. Unsupported forms give a compile error. An
executable with a module policy fails PLAN-50 because the kernel cannot install
the manifest or evaluate the required evidence. Source analysis grants no
access.

## Captured lists

A keyed JSX list can read an earlier stage of its own query. For example, a
callback on filtered rows can look up the first match in the full sorted list.
For a strict list of scalar records built from stored rows with `map`, `filter`
and `toSorted`, the compiler can pass the earlier rows to the callback as an
array. The query builds that stage once and preserves its order and labels. The
callback still pays for its own lookup on each row. Replaying a list across a
mutation of its source or captures fails the compiler's replay check.

## Handler state bindings

An edit to a `PerSession` draft can run locally even when its state type also
lists a private `PerUser` field. The compiler omits unused implicit references
to defaulted or optional value columns from handlers and their helpers. Passing
a reference unchanged into a conditional arm or back to the start of a loop does
not count as a use. Reading the field counts even when the handler discards the
result.

Required inputs, explicit references, parent bindings, wishes, policy inputs and
integrity requirements keep their bindings. The compiler derives the handler's
effects and binds its verbs after assigning the remaining slots.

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
`onPointerMove` supplies `x` and `y`. Other native events, including clicks and
form submissions, supply no fields. A component supplies only the fields of its
own declared gesture. The
[host's event contract](../../client/README.md#event-arguments) also applies to
optional handler fields and named event interfaces. Requesting a rendered
property, an echoed value or an undeclared field is a compile error.

The display controls `cf-text`, `cf-heading`, `cf-separator`, `cf-chip` and
`cf-list-item` take plain values of the component's own types, such as a text's
`variant` and `tone` from their named lists and a heading's numeric `level`. A
name outside a list and a component attribute the table does not declare are
each a compile error. The attributes every element takes, such as `className`,
`slot`, `role` and `aria-label`, are accepted too. A handler bound to one of
their events reads only fields the control sends. A control sends only what the
person entered (CLIENT-30), not a property the pattern set, so a chip's
`cf-click` and `cf-remove` and a list item's `cf-click` send nothing, and a list
item's `cf-expand` sends `expanded`. A handler that takes `void` binds to any of
them, and one that needs the label binds it from the view, as in
`oncf-click={() => pick({ label: item.label })}`.

`cf-keybind`, `cf-collapsible`, `cf-resizable-panel-group`, `cf-resizable-panel`
and `cf-resizable-handle` follow the same rules. A keybind matches by `code`:
its `key` attribute is not declared, because JSX keeps `key` for list identity.
It sends the key that matched as `code`, `key`, `alt`, `ctrl`, `meta`, `shift`
and `repeat`, but not its own `name`, and a collapsible sends `open`. A panel
group's `cf-resize` carries an array of sizes, which an event cannot, so no
handler binds it.

The component table accepts `cf-empty-state`, `cf-link-preview`,
`cf-message-input` and `cf-image-input`. Their property bindings require public
values. A preview URL must also pass the HTTP or HTTPS destination check.
Component registration does not add a browser control implementation or extend
the event payload types the verifier accepts.

The CFC components accept public bindings. `cf-cfc-label` observes `$value`.
`cf-cfc-authorship` takes `$value`, one of `author` or `$author` and an optional
`requiredTextIntegrity` claim. A claim requests a check. Only the runtime
supplies integrity evidence. `cf-cfc-render-boundary` takes a static
`maxConfidentiality={[]}` and allows static markup and public text holes.
`cf-custody-answer` accepts `$terms`, `$policy` and `$output`. These bindings
confer no authority to release a value or publish an answer.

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

- `ada.sees(control("cf-link-preview", "").count, 2)` counts matching nodes.
- `ada.sees(control("cf-link-preview", "").all.url, urls)` checks the entire
  sequence in the delivered view's order.
- `ada.sees(button("Done").style.backgroundColor, "blue")` reads the inline
  declaration. A single read requires exactly one visible match. Use
  `.className` for the class attribute and `.textContent` for child text.

Tests read the actor's delivered projection, including active branches and list
windows. They cannot observe styles from a stylesheet or browser layout. For
`cf-message-input`, fill the field and then press it. The compiled `cf-send`
binding receives that session's draft as `message`. A successful send consumes
the draft. The binding can forward the event with
`oncf-send={(event) => submit(event.detail)}`.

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
  `ada.presses(button("Shortcut")).refused("policy")` checks that an ordinary
  button bound to the protected handler cannot write.
- `ada.reviews(button("Save"), "Save", "Review", ["Review"])` signs an
  activation with Ada's test identity. The selected button must be enabled, have
  matching static action, surface and integrity declarations and bind the
  reviewed handler on the singleton row. The handler contract must match the
  action, trusted surface and required event integrity.

For a principal claim, `.authorshipState` compares the delivered value's
authorship evidence with the author. With `verifyTextIntegrity`, the test runner
also checks the structured claim and descendant text bindings.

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
plan. D18 checks each plan and follows argument influences through nested
applications.

## Survey coverage

Run `cargo test --offline -p commonfabric-core-compiler --test survey` from
`runtime/core`. The tests read the survey files from
`base/pattern-language/survey`. Topics has two entry points. Each run collects
and checks the selected entry's reachable modules. The compiler rejects a bundle
with surplus modules under PLAN-91.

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

Run `compiler/tests/execution/run.sh` from `runtime/core` to execute the plans
in the native evaluator. The tests supply an authenticated in-memory snapshot,
apply admitted changes, and read back projections. Lunch Poll exercises profile
integrity, host authorization, public write ceilings, vote authorship, tallies,
and vote removal. Topics exercises tagged actions, comment counts, and text
search. Topics UI files a batch, selects a topic, posts a reply, and filters the
displayed topics.

The Topics `setSearch` handler changes a private query and a public mode
atomically. The prior query label affects admission of the mode write, so the
native test checks that the executor refuses this batch. It checks the search
projection separately with a saved query and mode. The UI entry changes these
inputs in separate handlers.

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
