# Row client renderer

`@commonfabric/row-client/render` applies decoded core change lists to HTML
under a browser root. Pass a browser `Document` and root container to
`new Renderer(document, root, options)`. Tests can supply the same structural
DOM interface. The renderer owns the nodes it mounts under the root. Call
`dispose()` to release the mounts, listeners, and blueprint cache.

## Templates and addresses

Register each decoded `TemplateDef` with
`registerTemplate({ planHash, templateId }, definition, constants)`. The
constant table is keyed by plan constant ID. The first mount compiles the
blueprint and subsequent mounts clone it. Template node variants and IDs follow
[`template.rs`](../core/ir/src/plan/template.rs). Query, row, lookup, and
prediction metadata stay opaque to the renderer.

- Hole IDs come from the template. A hole may have more than one declared
  destination. Each write touches only those destinations.
- Regions, lists, application and member-view slots, and event bindings each
  have a zero-based index space. The compiler walks the template in preorder,
  visiting fragment children in their declared order. Applications and member
  views share the slot index space. On an element, bindings follow the canonical
  event map's iteration order.
- `Mount` assigns a core instance ID. Mount a list item with a `list-item`
  parent referring to its list, then place it with `ListInsert`. Items can
  receive hole updates and submounts while staged. Use stable primitive keys for
  decoded identities. A range includes the item's top-level siblings and any
  nested mounts between them.
- `SetRegion` selects an arm by its map key and uses the default for an
  unmatched or absent key. It mounts an arm in the same plan. Address this
  automatic instance as `{ instance: parent, region: index }`; that address
  refers to the current arm. Explicit mounts into a region or slot use their
  assigned instance ID.

## Applying changes

`apply(changes)` processes a batch in order and returns diagnostics with the
command index and, for a sink violation, the template key and hole ID when
available. Rejected sink values are omitted or cleared. The shell can receive
core refusals through `onRefused`.

`ListMove` moves existing node ranges with the DOM's state-preserving move
operation where available. On hosts with ordinary insertion, a move of the
focused or composing item rotates the intervening siblings around it. `Rekey`
only changes the list's key lookup.
[DOM move behavior](https://developer.mozilla.org/en-US/docs/Web/API/Element/moveBefore)

`onEvent` receives the instance reference, binding index, event type, and
declared handle values. The renderer suppresses composition-related input events
and value writes during active editing. `ComponentBindingRegistry` can bind
registered component properties and supply handle values. Its property writer
receives `undefined` for a reset. Bindings can manage component-owned DOM while
leaving template-owned children in place.

Text writes use `textContent`. URL writes accept HTTP, HTTPS, mailto, and
explicit relative paths or fragments, including the empty string. Style writes
accept checked CSS declarations and individual properties from the same safe
subset. A trusted sink checks the policy on a host-created `TrustedValue` before
writing its string to a text or checked attribute destination. Document-wide
configuration, script, stylesheet, and plugin tags (`base`, `script`, `style`,
`embed`, and `object`) are refused during template compilation. Core-side
clearance, transport, and event prediction are separate from this DOM boundary.

## Tests

Run these commands from the repository root.

```sh
deno task --cwd runtime/row-client test
deno check runtime/row-client/src/mod.ts runtime/row-client/test/*.test.ts
```
