# Connecting a shared editor to the row core

## Bind the field

The verified plan maps a view and its editor value hole to an input in
`interface.text_editors`. Resolve that input in the authenticated instance's
`World.inputs`. Use the provider's lineage, relation, permanent row ID and field
ID for the durable address. Two editors of one stored field share this address.

An editor in a conditional part of a page is in `interface.region_editors`, by
its template. A client's address names no template, so the server serves none of
these editors: they stay empty and read-only. When such an editor has the view
and the hole of an editor in `interface.text_editors`, the server also refuses
the other one, because an edit of one would change the field of the other.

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
