# @commonfabric/shell

## Commands

- `deno task build`: Builds the frontend to `dist/`.
- `deno task serve`: Builds and serves the front at `localhost:5173`.
- `deno task dev`: Watches source directory and rebuilds/reloads host at
  `localhost:5173`. Access via `localhost:8000` when running with toolshed.
- `deno task production`: Builds the frontend to `dist/` with production
  settings.

## Routes

The shell served by `cf serve` opens Home at `/`. A product link has one
percent-encoded canonical address component at the root, or under `/.embed/`
when embedded. A link may select a panel with the `panel` query parameter. An
invitation opens `/join` with `address`, `invite`, an optional `instance` and a
secret fragment. Startup clears the URL to `/join` before sign-in.

### Cell shell routes

The separate Toolshed frontend supports these browser URL forms:

- `/<space-name-or-did>`: opens the space root pattern. A space with no root
  gets one when its owner opens it; anyone else the space admits is told that
  nothing is in the space yet, and anyone it refuses sees the refusal as an
  error loading the space. A name or DID no space answers to is reported as
  such, with an offer to create a new space, which gets its own DID.
- `/<space-name-or-did>/<piece-id-or-slug>`: opens a specific piece. Where the
  slug names a collection rather than a piece, this opens the piece that holds
  the collection.
- `/<space-name-or-did>/<collection-slug>/<member>`: opens the member the
  collection calls `<member>`. One segment reaches one member, so a member's own
  fields never answer to the collection's namespace. A member the collection
  does not hold is reported by name, alongside the collection's. The header
  offers the member's portable reference, `//<space>/<collection>/<member>`,
  which carries its own space and so depends on no binding of the reader's. The
  space is written as the page names it unless `cf` or the shell would read that
  name back as another space: a name holding a character the
  [cell reference grammar][space-vocabulary] reserves, or one a page URL
  rewrites, such as a name holding a space character, is written as the space's
  DID. The member is written as the address carries it, and a member whose name
  the two readers read differently — one carrying a JSON Pointer escape, or one
  a URL path rewrites — is offered no reference at all, there being no one
  address for it; a collection holds its member names to a grammar that admits
  no such name. Where the slug names a piece rather than a collection there are
  no members to name, so the segment is reported by name, alongside the slug,
  and nothing opens. An address carrying segments past the member opens nothing
  either: no segment after a member is resolved, so a nested address such as
  `/<space>/top/42/comments/7` is reported by the segments past the member.
- `//<space-name-or-did>/...`: any of the other forms, `.embed` included (as
  `/.embed//<space-name-or-did>/...`), written the way the cell reference
  grammar writes a fully qualified reference. This is the spelling the portable
  reference above is written in, so what one page copies is what another opens;
  `cf` reads it too, and a pattern's `cellFromUrl` does not — it reads through
  `parseFabricUrl`, which wants an entity id where a collection's name sits. The
  second slash is no part of the space, so a page opened this way settles on the
  URL the shell would have written for that address.
- `/@<space-name-or-did>/...`: any of the other forms, `.embed` included,
  written with a leading `@` that marks which segment is the space. The shell
  opens it as it opens the `//` form above, though `cf` reads this spelling only
  ahead of a DID. The mark is no part of the space, so a page opened this way
  settles on the URL the shell would have written for that address, and a
  segment that is nothing but the mark names no space and opens the home view.
- `/.embed/<space-name-or-did>/<piece-id-or-slug>`: opens the same piece in
  embed mode.
- `/join?host&space&invite#code=<code>`: an invitation link. The shell takes it
  out of the address at once, shows the home view, and offers the invitation to
  its signed-in user, redeeming it only when they press Join;
  [the private inbox](../../docs/features/private-inbox.md#joining-with-an-invitation-link-in-the-shell)
  says what joining does.

[space-vocabulary]: ../../docs/history/specs/cell-reference-grammar.md#d8-the-space-segments-vocabulary

[Common Fabric URLs](../../docs/history/specs/fabric-urls.md) and the
[space name registry](../../docs/plans/space-name-registry.md) describe a
possible future ASP, namespace, registered-name, DID, and displayed-URL
contract. No deployment is planned. The forms above remain the authoritative
shell behavior.

Embed mode is intended for rendering the shell inside another web view, such as
an iframe. It removes shell-owned chrome around the pattern, including the
header, debugger, outer content padding, sidebar, and fab surfaces.

Shell navigation preserves embed mode. For example, a pattern calling
`navigateTo(...)` from a `/.embed/...` URL navigates to another `/.embed/...`
URL rather than leaving the embedded surface.

## History

"Toggle history" in the header menu opens a panel listing the steps of the
viewed space's history, and lists it again while it is open whenever the runtime
learns of a newer step, which it does for its own changes and for changes to
documents it watches. Choosing a step shows the whole shell on a fork of the
space as that step left it; the panel then offers "Back to now", which discards
the fork, and "Restore this version", which sets the space's documents back to
that step and leaves its access list and SQLite databases as they are. Changes
made while viewing the step are not kept. A step during which a piece's pattern
changed lists that change, and "Restore this pattern version" puts the piece
back on that version of its pattern while keeping the space's data as it is now.
[`space-history.md`](../../docs/features/space-history.md) describes the model
and what a fork and a restore cover.

## People

"People" in the header menu opens a panel listing the people of the viewed
space, when it is a social space: a FabriChat room's or a Loom's. To an owner of
the space it also offers adding a person by their profile's space DID, removing
a member, and making an invitation link, open or for one profile.
[The private inbox](../../docs/features/private-inbox.md#the-shells-people-panel)
describes what each act does.

## Embedding the deployed runtime

The shell build also emits `scripts/shell-library.js` (the browser-facing
identity, runtime-client and lib-shell API) and `scripts/shell-components.js`
(the embedded component palette). Importing the library does not start the shell
application. Both entries and `worker-runtime.js` are built in the same split
pass, so shared classes have one module identity. The iframe sandbox's
`outer-frame-script.js` is emitted alongside them.

Toolshed advertises the asset namespace as `browserAssetBase` in `/api/meta`.
Compiled deployments use their baked `/builds/<commit>/` namespace; source runs
use `/`, regardless of a health-report Git SHA override. `build-manifest.json`
contains SHA-256 digests of entries and shared JavaScript chunks. An embedding
host can retain the complete graph, verify it, and serve it from its own origin.
Keep the graph fixed while its worker lives, including when attaching new panes.
Loom uses this contract to track its home/default Toolshed deployment.
