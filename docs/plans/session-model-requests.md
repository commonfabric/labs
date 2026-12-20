# Model requests for one tab

Two bakers share a menu. In one tab a baker asks for a glaze to suit a
guest's diet. In another tab the same baker tries a different diet. Each
request uses the menu and preference at submission. Only the tab that
submitted it should show the preference, progress, answer or failure.
Neither the second tab nor the other baker should see them. After a timeout
the baker can try again without reentering anything.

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
a request. A retry requires another gesture.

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

Check access to all inputs before preview. Check the gesture and the flow of
the whole request to the configured sink before sending. Include the facts
that the control appeared at this position, a particular destination was
selected and a submission took place. Preserve labels and recheck authority
and display access for every outcome, including failure. No gesture
substitutes for a kernel check.

A missing or unauthorized sink, exhausted budget or unsupported check prevents
dispatch. A timeout or provider error ends the submission. Show only a local
failure the viewer may see, without provider details. Leave the inputs intact.
Never fall back to shared generation, replay a submission or retry on reconnect.

### Choosing a provider

Tab isolation limits what other tabs and people can observe through the
application. It does not by itself require on-device inference or rule out
retention by an authorized provider. For the first implementation, use no
retention. Keep content and submission metadata out of durable queues, logs,
history and shared caches. Any broader retention needs its own disclosure
and authorization review.

Start with an in-memory test provider, then qualify a real provider before
exposing syntax. An on-device provider without networking, tools, training
or retained context limits the parties to trust. It still needs clearance
and resource limits. A hosted provider could qualify with an authenticated
route bound to this session and generation, an authorized payer and a
provider agreement covering retention, caches and logging. Check authority
again at the trusted dispatch boundary. Keep credentials off the client.

A shared budget can reveal activity when one tab's request causes another
tab's denial. Preallocate independent quotas or require explicit authorization
for that aggregate disclosure. Reject a provider that cannot meet those terms,
including in billing records. This plan addresses observable application and
accounting behavior. It offers no guarantee of constant timing on shared
hardware.

## Work before shipping

1. Specify the explicit choice and display restriction alongside
   [LANG-65 and LANG-66](../specs/compiled-row-runtime/02-pattern-language.md),
   the client lifetime alongside CLIENT-55, and the separate effects contract
   alongside EFFECT-19 through EFFECT-30 and EFFECT-52 through EFFECT-53.
   Map each authorization and label check to the
   [CFC specification](../development/cfc-spec-correspondence.md). Seek a
   ruling first for any decision the specification does not cover.
2. Exercise a stub through the browser core. Open two tabs as the baker and
   a third as another person. Submit distinct prompts, then identical ones.
   Reverse replies and check pending, success and failure displays. Edit
   during a request, retry after timeout, revoke access, disconnect and
   remount. Check that each submission takes one snapshot, no stale result
   appears and no other tab sees a change.
3. Reject a plan that feeds output or its presence into a write, a rule, a
   guest or another sink. Deny a request whose condition alone exceeds the
   sink's clearance. Check that denial and exhaustion of one tab's budget
   make zero calls and leave the other tab's quota intact. Inspect the wire,
   logs and restored store for unintended disclosures.
4. Verify a configured provider's isolation, cancellation and accounting.
   Ship a supported provider, compiler and verifying client together. Keep
   the current diagnostic for ordinary generation from session state.
