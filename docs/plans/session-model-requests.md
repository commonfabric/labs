# Model requests for one tab

Two bakers share a menu. In one tab a baker asks for a glaze to suit a
guest's diet. In another tab the same baker tries a different diet. Each
request uses the menu and preference at submission. Only the tab that
submitted it should show the preference, progress, answer or failure.
Neither the second tab nor the other baker should see them. A baker can stop
pending work or submit again after a failure without reentering anything.

This plan proposes a separate kind of request. The compiler rejects a
`generateText` or `generateObject` request that depends on `PerSession` state.
There is no switch to enable the proposed behavior.

## Where the boundary falls

[DATA-24 and DATA-67](../specs/compiled-row-runtime/05-data-model.md) separate
where state lives from who may read it. `PerUser` persists across a person's
tabs. An event that copies a draft into a persistent field also changes
what the server learns.

[CLIENT-53 through CLIENT-56](../specs/compiled-row-runtime/09-client-and-rendering.md)
cover session inputs to a mixed write, final view computation in the browser
and the prohibition on a rule reading session rows. A display check gives
no permission to send a prompt. An explicit submit alone provides no
private return path. A [derived request](../specs/compiled-row-runtime/10-effects-and-agents.md)
uses a rule. EFFECT-24 and EFFECT-52 give it a logged response that survives
a restart. Hiding that response in another tab's template still leaves the
underlying data accessible there if the viewer can read the row.

## Proposed first case

Start with text in a browser view rendered by the shell, outside any guest
frame. The author explicitly chooses a request for one tab. A trusted control
previews the exact outgoing content, configured destination and retention
terms. A viewer gesture confirms that snapshot.
If the content, destination or authority changes before confirmation, refresh
the preview and ask again. Mounting, editing and rendering alone never issue
a request. A new request needs a fresh confirmation.

The browser core owns pending, text and failure displays in that view. It
renders model text as untrusted plain text. The pattern cannot branch on
any of these outcomes, use them in handlers or other requests, pass them to
a guest, or save them. The pattern gets no callback or observable status
field. Check the restriction in the compiler and independently in plan
verification. Reject unsupported plans before mounting. Keep ordinary
generation and the prohibition on rules reading session rows intact.

### Lifetime

Keep a slot in memory for each mounted view occurrence and call site, bound
to the authenticated session, viewer, space, instance, plan revision and
current authority. Repeated elements have separate occurrences. Even
identical prompts from two tabs issue independently.

Editing the menu or preference after submission leaves the submitted snapshot
intact. A new submission clears the old display, invalidates that generation
and cancels outstanding work. So do loss of the consumer or access,
authority changes, disconnect, unmount, reload and session end. Discard a
late completion unless the original slot, authority and generation are still
current. Submitting A, then B, then A cannot revive the first A. Cancellation
cannot recall bytes already sent.

### Destination and failures

Check access to all inputs and permission to display the preview before
showing any text. Check the gesture and the flow of
the whole request to the configured sink before sending. Include the facts
that the control appeared at this position, a particular destination was
selected and a submission took place. Join confidentiality and recompute
integrity for derived values. Recheck authority and display access for every
outcome, including failure. No gesture
substitutes for a kernel check.

A missing or unauthorized sink, exhausted budget or unsupported check prevents
dispatch. A provider failure ends the submission. Show only a local
failure the viewer may see, without provider details. Leave the inputs intact.
A reconnect never repeats the work. There is no fallback to shared generation.

### Which operations the proposal uses

The proposed [control](../specs/compiled-row-runtime/02-pattern-language.md#proposed-model-control-for-one-tab),
[slot lifetime](../specs/compiled-row-runtime/09-client-and-rendering.md#proposed-lifetime-of-a-model-control-in-one-tab)
and [local computation](../specs/compiled-row-runtime/10-effects-and-agents.md#proposed-local-computation-for-one-tab)
describe an experiment within the browser's trusted boundary. They add no
CFC decision, release or exception. Reject a binding that needs a decision
the kernel cannot supply. The [conformance statement](../specs/compiled-row-runtime/conformance-statement.md)
lists gaps in trusted rendering. Until the control has the required evidence
and isolation, it stays unavailable to patterns.

| Check | Existing CFC contract at the runtime pin |
| --- | --- |
| Collect the observations used to select and enumerate the menu | §8.5.6.2 in `08-05-collection-transitions.md` and §8.17.6 in `08-17-row-set-reads.md` |
| Combine those inputs with the draft without transferring claims about the exact input bytes to new text | §§8.6.1 and 8.6.2 in `08-06-combination-rules.md` |
| Bind a single confirmation to the exact preview and current authority | §3.8.1 in `03-core-concepts.md` and §18.4.4 in `18-runtime-implementation-profiles.md` |
| Check the request boundary separately from every display, retaining confidentiality and treating output as untrusted | §§8.10.3, 8.10.5 and 8.10.6 in `08-10-validation-at-boundaries.md` |

A shared budget can reveal activity when one tab's request causes another
tab's denial. Give each tab a separate allowance before submission. Keep
prompts, outputs and submission metadata out of logs, persistent state and
shared caches. The control offers no guarantee of constant timing on shared
hardware.

Hosted inference is outside this design. In §8.10.7 of
`08-10-validation-at-boundaries.md`, “Out-of-fabric egress is irrevocable.”
A send involves a durable outbox and a permanent disclosure record. A
no-retention agreement with a provider does not give the client permission
to omit either. A proposal for a different release decision goes through
the [CFC correspondence procedure](../development/cfc-spec-correspondence.md).

## Browser core experiment

The [test control](../../runtime/core/exec/src/client/local_model.rs) runs
only in Rust unit tests. Each browser core has a separate in-memory provider
with its own allowance. The provider holds the exact prompt until the test
delivers a result, the request ends or the core drops it. A receipt is a
weak reference. It cannot keep the prompt alive or address a new request
after a remount.

The [tests](../../runtime/core/exec/src/client/local_model/tests.rs) use
verified plans, confirmed rows and the browser core's real subscription,
frame and paint paths. They cover explicit list item mounts over a direct
scan. Three cores hold pending work, two for one viewer and one for
another. The tests deliver responses out of order and check what each core
can display, its confirmed rows and its pending writes.

The tests supply the menu and draft, labels for the observations, a
synthetic confirmation and a local destination ceiling. They exercise the
kernel checks for public and direct user confidentiality. They cannot
establish the provenance of these inputs or prove that a viewer saw the
preview. No pattern, browser host or connector can invoke the test control.
The display is a value inspected by the test. Checking what appears on
screen and what crosses the wire requires a trusted renderer and a provider
with verified isolation.

From `runtime/core/`, run the focused tests natively or the full library
suite in WebAssembly.

```sh
cargo test --locked -p commonfabric-core-exec --lib local_model
cargo test --locked -p commonfabric-core-exec --lib --target wasm32-unknown-unknown
```

## Work before shipping

Browser verification requires a trusted control that captures the actual
preview and gesture. Build that control and an isolated test provider
before running the following end-to-end checks.

1. Open two browser tabs as the baker and a third as another person.
   Submit distinct prompts, then identical ones. Deliver responses in reverse
   order and observe pending, success and failure in the originating tab.
   At each completion check both other tabs and the unchanged durable store.
2. Pause the provider after it accepts a request. Edit the menu, stop the
   request and confirm a second one. Confirm the first text again. Deliver
   the oldest response last. Check the captured inputs, one dispatch per
   confirmation and the newest display. Repeat with a duplicate completion,
   provider failure, revoked access, disconnect and remount. Drive these
   cases with events and check the draft after each failure.
3. Reject a plan that feeds output or its presence into a write, a rule, a
   guest or another sink. Deny a request whose condition alone exceeds the
   sink's clearance. Check that denial and exhaustion of one tab's budget
   make zero calls and leave the other tab's quota intact. Inspect the wire,
   logs and restored store for unintended disclosures.
4. Verify the model's isolation, resource accounting, cancellation and
   trusted display before exposing syntax. Keep the diagnostic for ordinary
   generation from session state.
