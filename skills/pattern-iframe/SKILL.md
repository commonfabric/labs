---
name: pattern-iframe
description: Build a Common Fabric pattern whose primary UI is a self-contained `cf-iframe` guest. Use when an agent should turn an input-data shape and a small state/output contract into a working iframe-first pattern without learning the broader pattern framework, including plain DOM, React, D3, Phaser 2D games, Babylon.js 3D scenes, PerSpace/PerUser/PerSession data, path-scoped Cell access, stable array-item handles, mergeable pushes, bridged SQLite, ephemeral presence such as live cursors, images, fonts, or sounds the pattern ships as assets, or pattern verbs the guest sends events to through streams, such as a user-triggered `agent()` or LLM request.
---

# Iframe-first patterns

Choose one self-contained authoring contract before writing code. Route by the
primary rendering owner, in this order:

- For a 3D game, world, simulation, or WebGL scene, read
  `docs/common/ai/iframe-pattern-babylon-guide.md` in full.
- For a primarily 2D HTML5 game, read
  `docs/common/ai/iframe-pattern-phaser-guide.md` in full.
- For a data visualization whose DOM or SVG is owned by D3, read
  `docs/common/ai/iframe-pattern-d3-guide.md` in full.
- For a React component tree, hooks, an explicitly requested React guest, or a
  stateful React-only editor, diagram, grid, or canvas library, read
  `docs/common/ai/iframe-pattern-react-guide.md` in full. It owns the boundary
  between durable Fabric data, React drafts, and library-managed interaction
  state.
- Otherwise read `docs/common/ai/iframe-pattern-guide.md` in full for a plain
  DOM guest.

For an explicit hybrid, choose the guide for the framework that owns the DOM or
canvas lifecycle. Load a second guide only when the request genuinely combines
two owners, such as React mounting and unmounting a D3-managed subtree. Do not
load the general pattern-development guides unless the requested behavior
extends beyond one `cf-iframe` and the cells, databases, presence rooms, and
verbs it is handed.

What the guides cannot leave to judgment:

- Put the files under `patterns/<category>/iframe-<name>/`, with the category
  chosen from those `patterns/README.md` lists. The `iframe-` prefix is
  load-bearing: pattern discovery uses it to recognize `guest.ts` and
  `guest.tsx` as browser sources rather than pattern entries, and the root
  `deno.jsonc` excludes `guest.js` from fmt, lint, and the type check by it.
- `docs/common/ai/pattern-defaults.md` applies to an iframe pattern as to any
  other, and is short: read it even when the general guides stay unloaded. It
  owns what the pattern exposes beyond its page (verbs, `[FS]`, `[SUGGESTIONS]`,
  `[ACTIVITY]`, scope, identity) and the naming of a pattern that stands alone.
  An iframe part that only another pattern composes, such as a canvas fed by
  streams, gets a name that says what it is (`canvas.tsx`).
- The entry is hand-written from the guide's templates. It reads `guest.html`
  and `guest.js` with `dataFile()` and hands `cf-iframe` its cells as one
  `$context={{ ... }}` record. The `$` is what makes them live; a field that is
  a database, a presence room, or a verb is named in `resourceKinds`, since the
  host cannot tell those from a cell on its own.
- `guest.js` is `deno bundle` output and is kept in the tree: `main.tsx` reads
  it as it is, so rebundle after every guest change. A React `guest.tsx` names
  React's JSX factory in pragmas, because the repository's JSX configuration is
  the pattern runtime's.
- When the pattern exposes an action as a verb, prefer having the guest send
  that verb an event over making the same change through its own cell writes.
  The general guide's "Optional streams" section covers this, including LLM
  built-ins.
- For interim `agent()` messages, opt in with `progress: true` in the wrapper
  and expose the returned `progress` in `$context` as a `readonly` resource. The
  guest subscribes to it alongside the request's other state. The example is in
  `docs/common/ai/iframe-pattern-guide.md`; reporting and confidentiality
  semantics are in `docs/common/capabilities/agent.md`.
- A pattern whose result is a document, a list, a schedule or a board returns
  `[FS]` from `main.tsx`, that result as text: a `computed` over the state that
  gives a `text/markdown` projection, its `content` the names, dates, items and
  choices the page shows now and its `frontmatter.title` the pattern's name. A
  host that finds patterns by what they hold reads `[FS]` and never the guest's
  DOM, so such a pattern without one is known by its `[NAME]` alone.
  `patterns/examples/iframe-verb-list/` returns one;
  `docs/common/concepts/pattern.md` lists the key and
  `docs/specs/fuse-filesystem/8-fs-projections.md` its shapes.
- One joint initial `pull()` barrier owns readiness for every resource an action
  uses. Keep action controls disabled until it resolves; an individual
  synchronous `sink()` callback must never declare the guest ready.
- An image, a font, or a sound the pattern ships is a file in its directory,
  handed to `cf-iframe` as `assets={dataFile.urls("./assets")}`. `guest.html`
  refers to one as `cf-asset:<name>`, and the guest's script reads one with
  `fabric.asset(name)`. A `data:` URL is the one image source every embedding's
  policy admits; a CDN URL, a `blob:` URL, and `fetch()` of a `data:` URL are
  refused. "Images and other assets" in `docs/common/ai/iframe-pattern-guide.md`
  has the rest.

`patterns/examples/iframe-verb-list/` is the smallest complete example, with a
verb; `patterns/showcase/iframe-signal-atlas/` adds a per-user SQLite database
and per-session output, `patterns/examples/iframe-cursor-canvas/` a presence
room, and `patterns/examples/iframe-donut-menu/` pictures shipped as assets.
`patterns/showcase/iframe-ring-loops/` is the exception, not a template: its
`main.tsx` composes a `frame.tsx` that `scripts/write-iframe-wrapper.ts`
generates, along with its `guest.js`. Do not copy its shape into a new pattern.

Run the pattern or add a focused test when behavior, rather than only its data
contract, changed. `deno task cf check` proves the pattern compiles, not that
the guest loads or that a bridge write completes.
