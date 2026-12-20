---
status: historical
created: 2026-02-20
archived: 2026-12-19
reason: "Superseded by the compiled row runtime and its authoring tools."
---

# VDOM Debug Helpers

The `commonfabric.vdom` object provides browser console helpers for inspecting
the VDOM tree structure, applicator state, and DOM node mappings. These are
useful when debugging rendering issues — wrong/missing content, stale updates,
or broken reactivity.

## Quick Start

Open the browser console on any page with a rendered pattern:

```javascript
// Shown inside a pattern body.
commonfabric.vdom.renders()         // list active renderings
await commonfabric.vdom.dump()      // pretty-print the VDOM tree
commonfabric.vdom.stats()           // node/listener counts
await commonfabric.vdom.tree()      // raw tree object for inspection
```

## Methods

### `renders()`

Lists all active renderings in a `console.table` with:

- **index** — position in the registry
- **container** — the DOM element being rendered into
- **cellId** — the cell ID backing this render

### `tree(el?)` (async)

Reads the VDOM cell using the **debug schema** and returns the raw tree object.
Children are expanded inline (not wrapped in CellHandles), so you can browse the
full tree structure in one shot. Props remain as CellHandles since prop values
can be large.

The optional `el` argument can be:

- omitted — uses the first/only active render
- a number — index into the active renders list
- an HTMLElement — the specific container element

### `dump(el?)` (async)

Pretty-prints the VDOM tree to the console. Output looks like:

```
<div className=<cell>>
  <h1>
    "Hello World"
  </h1>
  <span style=<cell>>
    "count: 42"
  </span>
</div>
```

- CellHandle props are shown as `<cell>`
- String children are quoted
- Self-closing tags for childless elements

### `stats()`

Shows a `console.table` of node and listener counts per active renderer.

- **nodeCount** — number of DOM nodes tracked by the applicator
- **listenerCount** — number of nodes with event listeners
- **totalListeners** — total event listener count across all nodes
- **rootNodeId** — the applicator's root node ID

### `nodeForId(id, el?)`

Looks up a DOM node by its internal applicator node ID, which the applicator
tracks for every node it creates.

```javascript
// Shown inside a pattern body.
const node = commonfabric.vdom.nodeForId(1)
// Returns the DOM element, or undefined
```

### `registry` (getter)

Raw access to the `Map<HTMLElement, ActiveRender>` for advanced inspection.

```javascript
// Shown inside a pattern body.
commonfabric.vdom.registry
// Map(1) { div#app => { parent, cell, renderer } }
```

## The Debug Schema

The key difference between the normal rendering schema and the debug schema is
how children are handled:

| | Normal (`rendererVDOMSchema`) | Debug (`debugVDOMSchema`) |
|---|---|---|
| **Children** | Each child wrapped in `asCell` (separate reactive subscription) | No `asCell` — children expand inline |
| **Props** | `asCell` on each prop value | `asCell` on each prop value (unchanged) |

The normal schema uses `asCell` on children for performance — each child becomes
an independent reactive subscription, so only changed subtrees re-render. The
debug schema removes this so you can read the entire tree structure in one
`.get()` call, which is what you want when inspecting structure from the console.

Props keep `asCell` because prop values can be arbitrarily large (style objects,
data attributes) and aren't needed for structural debugging.

## Common Debugging Scenarios

### Stale render / content not updating

```javascript
// Shown inside a pattern body.
// Check if the render is active
commonfabric.vdom.renders()

// Dump the tree to see current VDOM state
await commonfabric.vdom.dump()

// Compare with what's in the DOM
commonfabric.vdom.nodeForId(1)  // look up specific nodes
```

### Missing children

```javascript
// Shown inside a pattern body.
// Get the raw tree and inspect children arrays
const tree = await commonfabric.vdom.tree()
console.log(tree.children)  // are children present in the VDOM?
```

### Wrong props

```javascript
// Shown inside a pattern body.
// Get the tree and inspect a node's props
const tree = await commonfabric.vdom.tree()
// Props are CellHandles — call .get() on individual ones
tree.props.className.get()
```

### Multiple renders on the page

```javascript
// Shown inside a pattern body.
// List all renders
commonfabric.vdom.renders()

// Target a specific one by index
await commonfabric.vdom.dump(0)  // first render
await commonfabric.vdom.dump(1)  // second render

// Or by container element
await commonfabric.vdom.dump(document.querySelector('#my-container'))
```

## See Also

- [Console Commands](console-commands.md) — full `commonfabric.*` reference
- [Logger Internals](../../../features/logger-internals.md) — creating loggers, timing API
