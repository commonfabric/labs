# Connecting a shared editor to the row core

## Bind the field

The verified plan maps a template and its editor value hole to an input. The
editors of a view's own template are in `interface.text_editors`, by the view.
Those of its conditional parts and list items are in `interface.region_editors`,
by their template. `ExecutablePlan::shared_editor` looks in both. Resolve the
input in the authenticated instance's `World.inputs`. Use the provider's
lineage, relation, permanent row ID and field ID for the durable address. Two
editors of one stored field share this address.

`BrowserCore::locate` gives the space and the instance of a painted template,
the nested patterns around it, its plan, its view and its row. A press on the
template takes its instance and plan from the same place. The client adds the
hole and a number for the mounted element, and sends all of it as the
`Occurrence` of the editor's [address](../protocol/src/collaborative.rs). The
server reads the editor in the plan of that instance, under the instance's own
checks. The page does not have to show the instance.

An address with nested patterns gets the answer `End::Unsupported`. The state of
a nested pattern has rows of its own, and `ExecSpaceCore::editor_stream` does
not look for them. Every editor of a template has the same text, so no server
reads the row.

A client that does not know the feature `editor-occurrence` sends only the
subscription, the view and the hole. The server takes this for an editor of the
view's own template. It refuses the address when a part of the view has an
editor with the same hole, because such a client cannot tell the two apart, and
an edit of one would change the field of the other.

For a member, `Member::resolve_text` checks the reader's contract and the
provider's plan hash, then resolves the provider input in its world. Pass the
world belonging to that member. Request write access only for a `Writable<Text>`
export. The returned address still needs ordinary field read or write admission.

## Commit and restore

1. For a client submission, call `OverlayView::edit_text` with the submitted
   base version and ordered UTF-16 replacements. Supply the authenticated actor
   through the queued event. Submit the overlay to the same commit checker as a
   field write. A stale base requires a fresh snapshot. Do not retry it as an
   edit of the current string.
2. For an admitted handler, process staged writes in order. Call
   `runtime::collaborative::durable::stage` in place of the ordinary upsert for
   `TextWrite::Edit`. For a position, clear or row creation, stage the ordinary
   holding row first. Discard the whole overlay on error. The sequencer commits
   the final row once and records every accepted version.
3. Load ordinary rows from one snapshot. For each text field, call
   `durable::restore` on that snapshot before evaluating views. The position
   index supplies the current offsets, so an edit need not rewrite each holding
   row. Resolve label classes in the snapshot's dictionary with their expiry
   bindings.

`RULING-PENDING(LABEL-95)` Check `World::may_receive_presence` with the current
session-scoped world, clearance and verified editor input on admission and
before each delivery. Check the field before releasing its version or history.
Check each retained edit's label as well. The store returns trusted records to
the host. It has no session clearance. For stored offsets, `offset_label` joins
the writer and field labels.

## Rebase a pending edit in the browser

The [mapping request](../abi/src/browser/collaborative.rs) uses the Wasm
`submit` export. Send the CRAB v1 header, eight `0xff` bytes, the common base
length, the committed changes, the pending changes and a list of positions in
the pending document. Counts, offsets and lengths are little-endian u32. Each
change has a start, exclusive end and length-prefixed UTF-16LE insertion. Each
position has an offset and one byte for association (0 left, 1 right).

On success the reply contains the committed edit mapped over the pending edit,
the pending edit mapped over the committed edit, and the resulting offsets.
Apply the first edit to the displayed document and retain the second for the
next rebase. For a queue, carry the mapped committed edit forward across each
remaining pending edit. The [differential test](../wasm/collaborative.test.mjs)
encodes a request and decodes both returned change sets.

Run from `runtime/core` with a built browser module.

```sh
deno run --allow-read --frozen wasm/collaborative.test.mjs target/row-browser.wasm
```
