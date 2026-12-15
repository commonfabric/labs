---
status: historical
created: 2026-07-08
archived: 2026-12-14
reason: "Superseded by the compiled row runtime at cutover."
superseded-by: docs/specs/compiled-row-runtime/03-compiler-and-plan.md
---

# System-source pattern updates — following a toolshed's own patterns

How a piece that follows a same-toolshed **system source** learns that source
has moved, and what the toolshed owes it so the answer can be trusted. Home and
default-app roots are ordinary pieces with such an origin; so is any other piece
that records one.

Following an origin is one mechanism for every piece and every origin kind, and
[`../piece-source-lifecycle.md`](../piece-source-lifecycle.md) is its design of
record. This document covers only what is particular to a `system:` origin: the
`?identity` route the toolshed serves, the identity check that route makes
possible, and the release gate that decides whether a new system pattern may
ship at all.

This document is also a companion to `README.md`, which covers static `cf:`
imports and publication through naming and placement. Static imports remain
pinned and do not adopt the live update behavior specified for piece origins.

## Status

Implemented. A piece follows its origin when it is started — one mechanism for
every piece, with no path of its own for any kind of piece — and a `system:`
origin resolves to the patterns route of whichever host serves the piece's
space. A user opening a piece on a client that runs it is what starts most of
them; the runtime opens the surfaces it instantiates for itself, which record
the `system:` ref they were made from and are followed the same way; and a
serving runtime follows a piece's origin before its first start of the piece in
a tenure, so a piece a client under server execution opens or sends to is
followed where it runs. Resolving an external `https://`
endpoint at open time is specified by the lifecycle and not built, so a piece
that records one keeps what it runs. The downloaded source and its import
closure must compile to the identity that route advertises before the persisted
pointer can change. What the piece runs is then replaced by what that origin
says, without comparing the two contracts: the check that makes a system-pattern
release safe to adopt is the release gate below, which is exactly why this
exemption is confined to origins this deployment serves.

No kind of piece has a path of its own, and nothing follows an origin on behalf
of a piece nobody started. Tenure activation ensures the root exists without
following its source; the root's first start follows it. A client that
replicates views under server execution runs no piece and follows no origin,
the root included. The serving wish builtin explicitly opens its
runtime-supplied sidecars, so those origins are followed on the serving runtime;
ON clients reference the served sidecars. The executed root milestone map and
the corrections found
during that implementation are archived at
[`docs/history/specs/pattern-imports/system-pattern-updates-implementation-plan.md`](system-pattern-updates-implementation-plan.md).

## Last Updated

2026-10-12

## Motivation

- **System patterns must self-heal and roll forward.** `home.tsx` /
  `default-app.tsx` are the most critical patterns to keep current. A root is
  resolved without starting, follows its source, and is only then
  bootstrapped — the same sequence every piece takes when it is opened. The manual `recreateDefaultPattern`
  (shell Debugger button / CLI) remains a state-losing escape hatch: it mints a
  new piece and relinks it. URL-based recreation stamps the new root's source so
  the replacement remains eligible for future automatic repair.
- **The rest of the system source tree must move too.** A non-root pattern may
  have been compiled from any file served by the toolshed pattern route, and it
  follows that source on the same trigger and through the same path as a root.
  A piece nobody opens is never checked, so nothing pays for a source it is not
  looking at.
- **Two hazard cases to handle explicitly.** (1) We shipped a broken system
  pattern — once a fix ships, recovery must be automatic. (2) A
  schema-incompatible update slips through — the damage must be *bounded*
  (fast rollback), because the schema-valid-but-semantically-wrong case is not
  reliably detectable.
- **One mechanism.** "Resolve a source pointer to a current identity, then
  swap in place" is what every piece origin does, and a `system:` ref is one
  kind of pointer rather than a path of its own. What it still adds is the
  release gate below, which is why a candidate from it needs no comparison
  with what the piece runs.

## Non-goals (this doc / v1)

- **The rest of the lifecycle.** Web URL origins, fabric URLs that name pieces
  or content-addressed patterns, source history, detach, fork, revert, and
  repoint are specified in
  [`../piece-source-lifecycle.md`](../piece-source-lifecycle.md). This document
  covers only what a `system:` origin adds to it.
- **Lineage / fork detection.** No substrate exists today — `parents` was
  deleted with the pattern-id retirement, and `pieceLineageSchema`
  (`runtime/runner/src/schemas.ts`) is dead code, referenced nowhere.
  Deferred; automatic system-source updates continue to track one exact source
  path and do not attempt to infer user fork relationships.
- **CFC provenance of fetched source.** Pattern source can carry private data;
  labeling fetched/replicated source is an open problem (README § Security).
- **Cross-host published refs + persisted space→host discovery.** v1 system
  updates only ever read a space's *own* toolshed.
- **Semver / version ranges.** An update tracks a mutable pointer's *current
  identity*, never a version string.

## Background: what exists today

| Mechanism | Where | Role here |
|---|---|---|
| Pattern pointer `patternIdentity = {identity, symbol}` on the piece result cell | `runner.ts` (`applySetupState` / `getPatternIdentityRef`) | The thing an update rewrites |
| **In-place re-run watcher** — `setupPatternWatcher` sinks the `patternIdentity` meta; on change it cancels the old pattern's nodes and re-instantiates the new pattern **onto the same result cell** | `runner.ts` (enabled unless `doNotUpdateOnPatternChange`) | Applies a pointer move when the piece is already running; a piece that is not running has the new pattern staged over its document by the transition itself |
| `SourceReconciler` | `runtime/runner/src/source-reconciler.ts` | Origin resolution, identity lookup, verified closure compile, and the guarded transition — one path for every piece |
| Space root: `spaceCell.defaultPattern` link → root piece → `patternIdentity` | `runtime/piece/src/ops/pieces-controller.ts` (`linkDefaultPattern`/`getDefaultPattern`) | What a system update rewrites |
| `ensureDefaultPattern` (resolve → follow the origin → start; with `reconcile: false`, resolve → start, following the origin only if the held pattern cannot load) / `recreateDefaultPattern` (manual, **not** state-preserving) | `runtime/piece/src/ops/pieces-controller.ts` | The root's open path and its repair ladder, and the state-losing escape hatch (recreate); both URL-based creation paths stamp `patternSource` |
| System patterns = **raw TSX served by path**, bundled via `deno compile --include`; **no name→identity manifest** | `runtime/runner/src/harness/patterns-route.deno.ts` defines the route; `runtime/toolshed/routes/patterns/patterns-server.ts` and `patterns.routes.ts` name this deployment's directories and wire it into the server | Where the current system source + its identity come from |
| Per-space host resolution: `mappedHostFor(space)` / `registerSpaceHost` (3-tier: seed `spaceHostMap` → learned site-table → default) | `Runtime.mappedHostFor` / `registerSpaceHost` in `runtime/runner/src/runtime.ts`, `storage/v2-remote-session.ts` | Which toolshed a space's source is fetched from |
| Identity computation: `transformInjectHelperModule` + `computeModuleIdentities` | `harness/pretransform.ts`, `sandbox/module-record-compiler.ts` | What toolshed runs to answer `?identity` |
| Entry-doc `annotations` + `annotatePattern` | `pattern-manager.ts`, `cell-cache.ts` | **Rejected as the carrier** — see below |

**Why not the source-doc `annotations` field.** It exists (`annotatePattern`,
non-hashed, excluded from `verifySourceDocs`) and looks like a natural home for
"where updates live" — but it is **space-local**: `writeSourceDocs` preserves
the *destination* cell's annotations, and replication does not copy the
*source's* (`runtime/runner/src/compilation-cache/cell-cache.ts`). An
`updatesAt` written in a publisher's space
would not appear on a consumer's replicated copy. The **piece** is the reliable
carrier: explicit source provenance travels with it. An unstamped piece follows
nothing, and nothing reconstructs an origin for it from the names of the modules
it happens to run — a module's name equals its route only for a program compiled
over HTTP, and an author controls it either way. Provenance is claimed, by
whoever instantiates the piece, at the moment they do.

## The model

Two decisions carry the whole design:

1. **A piece that follows a source records that source in a `patternSource`
   string.** (`patternSource`, *not* `source`: the latter is the doc-level
   producer annotation the server-primary work uses.) Roots stamp it at
   creation, from the configured system source for their space kind. So does
   every other piece the runtime brings into being from a pattern this
   deployment serves: the wish builtin's profile and suggestion surfaces are
   the ones that exist today, and they record the `system:` ref naming the file
   they were made from. A piece that records nothing follows nothing, whatever
   it is and wherever its modules happen to be named: being a root is not
   provenance, and neither is a filename that looks like a route.
2. **Following = resolve `patternSource` → current identity; if it differs from
   the persisted `patternIdentity.identity`, adopt the source it names.** This
   runs when the piece is OPENED, before it starts, so it never runs source
   its own origin has already replaced. A piece that is already running has its
   new pattern re-instantiated in place by the existing `patternIdentity`
   watcher; one that is not running has the new pattern staged over its
   document by the same transaction that records the transition.

`PiecesController.getDefaultPattern` — the resolution every registry listing,
CLI `piece ls`, FUSE mount, and shell list cell goes through — carries the
root's last rescue. A root that already followed its origin and still cannot
start, and that records no origin or the same official system source, is rolled
forward to that source and started once more. Without it an unopenable root
takes every listing down with it (the 2026-07-29 cf-cell-context retirement,
caught by the loom vendor gate).

That rescue is narrow on purpose:

- It is authorized only when a by-identity load resolves `undefined` — the
  artifact unavailable through every supported recovery path. A load that
  **throws** is a failed check, not evidence: the root stays pinned.
- The probe asks "loadable in the **current runtime**" (in-memory artifact
  index, live evaluated modules, then durable storage) — not "survives a cold
  restart". A warm artifact can only cause extra pinning, never extra
  replacement.
- Under `cfcEnforcementMode: "disabled"` the by-identity probe is unsupported
  (it returns `undefined` unconditionally), so the root stays pinned there.
- A root following anything else keeps what its owner chose. Replacing its
  source with the system default would discard that choice rather than repair
  anything.
- The replaced root records the displaced `{ identity, symbol, displacedAt }`
  under `displacedPattern` meta. This is an audit and forensic pointer — the
  displaced program's compiled artifacts remain content-addressed in the
  space — not (yet) an automated restoration mechanism.

Two different failures reach the rescue, and they part company when the
official source turns out to compile to the identity the root is already
pinned to:

- The root could not be **loaded**. Compiling the official source has just
  made that identity's artifact available, so there is nothing to swap and
  staging it over the document is the whole repair.
- The root loaded and could not be **run** — its setup was refused by the CFC
  migration, or it could not read its own stored argument. Staging the same
  entry again refuses identically, so the rescue stops and reports one clear
  error naming which check refused rather than looping.

A root that loads and starts can still be wrong in a quieter way: its document
was last staged by a different pattern version than the one it is pinned to, so
it reads through a stale result projection and fields the pinned version added
come back absent. Opening a root re-stages it when its setup completion marker
disagrees with its pinned identity — but only once following its origin has
CONFIRMED that pinned identity. A root the origin did not confirm may be pinned
to a pattern that is simply wrong for it, and re-staging that one buys nothing
the rescue above cannot do with a real failure in hand.

The 2026-07-21 estuary migration bricked every pre-provenance home root — no
explicit-migration tool can reach a private home whose owner key lives only in a
browser — and a loom vendor update then hit the same wall on a non-home space
root. That is the shape the rescue exists for.

### What a `patternSource` string can be

`patternSource` is a string meta on the piece result cell. For a space root it
is stored on the root piece. It is dispatched by its scheme:

- **`cf:` fabric ref** (published) → resolve via the fabric chase
  (`fabric-ref-resolution.ts`: slug → piece → `patternIdentity`). A
  `cf:pattern:<hash>` ref is **frozen** (resolves to a constant → never
  updates); a bare slug **tracks**. Immutability is just a pinned ref.
- **`system:` ref** (a pattern this deployment's toolshed serves from its
  patterns directory, addressed relative to that route, e.g.
  `system:system/default-app/default-app.tsx` →
  `/api/patterns/system/default-app/default-app.tsx`) → use `?identity` against
  the space's host, then fetch and compile whenever the persisted artifact needs
  an update or repair. The ref is host-relative, so it survives a space moving
  hosts; a ref that would climb out of the patterns route is refused.
- **Anything else** → no fetch. The scheme is a whitelist rather than a
  filter, because a bare path cannot be distinguished from an authored module
  name that merely looks like a route, and resolving such a name against the
  host reaches whatever the site serves for an unrouted path.
- **General source URL origins** use the discriminated active-origin and
  revision schemas defined by the piece source lifecycle spec. They must not
  overload the raw string with origin-kind-specific behavior. A fabric
  `cf://` URL that is unpinned and resolves to a mutable
  `patternIdentity`-bearing entity stores the stable entity rather than a slug
  and follows its current pattern. A fabric URL that resolves to
  `pattern:<hash>` or carries a trailing pin on an entity FID stores exact,
  immutable source and cannot update. The tentative piece-origin policy rejects
  slug-shaped URLs even when pinned. Static imports may still use pinned slugs.

Baseline migration preserves the current pattern independently from update
authority. It creates an active origin only when a durable tracking choice can
be established under the ordinary consent rule. Otherwise it keeps the legacy
locator only as inactive historical provenance and migrates the piece as
detached. Rollout flags are not durable per-piece consent.

Migration rewrites a pre-scheme system locator — the rooted patterns-route
path, and the absolute web URL that path resolves to under the space's own
accepted host — into the `system:` ref naming the same file. A locator on any
other host is left alone: re-pointing it at the local toolshed would be a
change of source, not a change of spelling. A query or fragment on a legacy
locator is dropped, since the patterns route serves a file by path and
revalidation is the `?identity` ETag's job; the rewrite is otherwise exact, and
a locator that cannot be spelled as a ref is left as authored rather than
rewritten into one that would not resolve. Re-spelling an origin is an origin
change like any other, so it appends a revision — and a piece with no history
yet gains a baseline revision for its pre-rewrite state first. That pair is
what a reader of the source panel sees once, per piece, and never again. If no accepted host can be
established, migration does not invent an active origin. Because the ref is
host-relative, a later host remapping needs no rewrite; changing which *file* a
piece tracks still requires an ordinary repoint.

A source-less legacy root does not gain an origin merely because it is a root.
An official candidate path can always be derived for a space, but a derived
path is not a choice anyone made: the root stays detached unless a durable
tracking choice explicitly supplies and authorizes an origin.

**Born-from determinism.** The system chooses a root's initial source when it
creates the space. In the target model, it passes that source through the same
creation transition used for any other piece. That transition writes the first
revision. It writes a normalized active origin only when creation also makes
the ordinary explicit choice to accept future updates from a mutable default.
The current implementation instead seeds a non-home root's `patternSource` from
the home root's `defaultAppUrl`, canonicalized to the ref naming the same file
so a root is born with the provenance it keeps rather than waiting on a
migration to become followable. A configured value that is a rooted path naming
no file under the patterns route is refused outright, because a piece cannot
record an origin nothing can follow. Editing that template later does **not**
change an existing root. Changing that root's source is an ordinary repoint,
edit, revert, or other lifecycle operation. Under the tentative identifier-only
URL policy, a template stores a canonical space DID with a stable entity FID,
or it stores a space-free content identity. Under the dormant
[Common Fabric URLs](../fabric-urls.md) concept, a registry would resolve a
browser name before the template reaches the lifecycle operation. No such
resolver is planned for deployment.

Today `defaultAppUrl` is output state on the home root. That is not a durable
home for creation configuration once the home root can be repointed or
relinked like any other piece. Root lifecycle unification moves the value into
space-creation configuration outside any root piece. It is never origin state
for an existing root.

### Grammar extension: host as a hint

`README.md`'s grammar gains the host authority as a **resolvable hint**, not
new per-ref storage:

```
cf:[[//toolshed.url]/space/][slug]
```

These are fabric-internal source URLs as well as import specifiers. When used
as a piece origin, an unpinned URL that resolves to a piece or another mutable
pattern-bearing entity follows its current `patternIdentity`. A URL that
resolves directly to a content-addressed pattern is immutable. A trailing pin
on an entity-FID URL makes that URL immutable, including when its unpinned ref
names a piece. The piece-origin validator rejects a slug-shaped form even when
it has a pin.

- The `//toolshed.url` host means *"this space lived at this URL at least at
  some point"* — a bootstrap hint for when the runtime does not already know
  where a space is hosted (we have not built host-discovery-without-hints yet;
  this is a first step toward it).
- **On ingest**, a host-bearing resolver input registers the host with
  `runtime.registerSpaceHost(space, host)`, which changes only the live runtime.
  The lifecycle operation separately writes the accepted space DID to host
  route into the home-space site table before it commits a canonical host-less
  target. A template may then keep the form `cf:/<space-did>/<ref>`. The
  revision also retains the supplied `cf://` URL. A lifecycle follow resolves
  and stores the piece named by a stable entity FID. Under the tentative
  identifier-only policy, a human-readable shortlink resolves before this
  operation. A pin on an entity-FID ref normalizes to exact pattern source. The
  host is routing, not identity; it is not copied into every canonical target.
- Host **hints belong to the space**, not to each cross-space link — a
  home-space site table is the current durable store and the seed of later host
  discovery. The runtime processor hydrates its entries on startup. Writing it
  from a host-qualified lifecycle operation remains required work.
- **Optional ref**: `cf://toolshed/space/` with no ref resolves that space's
  current root pattern through the space cell's `defaultPattern` and then its
  `patternIdentity`. Static resolution pins that result. Under the tentative
  identifier-only piece-origin policy, the lifecycle resolver rejects this
  root shorthand. An outer authoring layer may resolve it to the current root
  piece FID before invoking the lifecycle. Later relinking of the space root
  then does not redirect the follower.
- Space is a **DID**. The retained-source grammar rejects names in `cf:` URLs.
  Under the dormant [Common Fabric URLs](../fabric-urls.md) concept,
  human-readable browser aliases would resolve before the stable source
  reference is stored. No such resolver is planned for deployment.

## In-place apply

The apply is: ensure the new closure is loadable in the space
(`compilePattern(program, { space })` writes source + compiled docs), then use
the normal pattern setup path to install the new result schema, result
projection, `{ identity, symbol }`, and `patternSetupIdentity` completion marker
on the existing result cell. The completion marker is not a pattern pointer;
it records which identity had its complete setup staged. It is also what tells
an apply from a same-version replay when the pointer moved first — the
roll-forward materialize commits the new `{ identity, symbol }` and then runs
setup, and an identity moved with no setup at all leaves the same shape. The
pointer then reads as unchanged, while the marker still names the version that
staged the state.

Setup re-points the piece's stored argument at the incoming argument schema and
validates it in the same transaction, so an apply whose durable argument the new
schema cannot read is refused rather than committed. Two cases are deferred
rather than refused: a slot whose stored value is a link that cannot be
dereferenced in that transaction (a nested piece's argument lives in its host's
document, and "not yet synced" is not "invalid"), and a root carrying no
completion marker at all, which gets one unvalidated setup because absence
cannot be distinguished from a pending apply. A link that reaches another space
or scope than the argument document's own is not read either: its slot is judged
as holding a link, and what it reaches is checked by the reactive reads that
follow it. That data is another piece's or another audience's, such as a
person's Home manager a room's argument links, and a read of it would join its
labels to the transaction, which then refuses the setup wherever they do not fit
the piece's own stores. Nor is a link that reaches a document storing a
confidentiality label, wherever it is: a read of what that document holds would
join its labels to everything the setup writes, the result of a nested piece
among it, and hide that result from every display not cleared for them. Only
whether the document stores such a label is read, a fact label metadata does not
hide. The cost is that a value of the wrong type behind such a link is not
refused: the update commits, and the new version's reads of it find it absent. A
link to a document within the argument document's own space and scope that
stores no confidentiality label, stored in a slot the new schema types as a cell
handle (`Writable`, `Cell`, `Stream`) is judged as a handle, as it is in a slot
typed as a handle or `undefined` (or `null`), since a link is neither:
validation reads only the top level of what it reaches, without descending, and
holds it to the type the slot's schema allows. What lies below is checked by the
reactive reads that follow the handle, and leaving it unread keeps its labels
out of the transaction that writes the piece's own stores. A write to a piece's
input validates the input it lands in the same way.

A nested piece is set up again the same way when its code changes, over its
existing argument document, with the argument its parent's expression supplies
written over the slots that document holds. The slots the parent does not
supply are the nested piece's own state, and they are carried over, except
that a stored slot the new argument schema refuses is dropped, with a warning
naming the pattern, the piece, the slot and the mismatch, and its default fills
it where it has one. Where the argument still fails the schema as a whole, as
a union at its root can once the parent's slots pick a branch, every stored
slot the parent does not supply is dropped the same way. A stored slot that no
longer fits therefore does not stop the parent from starting. A slot the parent
supplied once and supplies no longer keeps the value it last held.

Dropping a slot does not destroy what it held. In the same transaction as the
write that fills it, setup copies the slot's stored value into the nested piece's
refused-slot store: a document minted from the piece's result cell, in its space
and at its scope, which `refusedArgumentSlotsCell()` in `@commonfabric/runner`
names from that cell alone, so each scoped instance of a piece keeps its own. A
link in the value that leaves its document, space or scope to the document
holding it is written naming the argument document's, so it points where it did.
The store holds the dropped values by slot, then by the `identity#symbol` of the
pattern whose setup dropped them (`keyless` for a pattern with no artifact
identity), each beside its mismatch. A value already kept under the same slot
and pattern is not kept again, and nothing kept is replaced. The warning names
the store. The runtime names the store as one it owns for the piece, so a value
copied out of a labeled argument keeps its confidentiality there.

A refusal is a repair failure, not a silent one. The pointer has already moved
by the time setup runs, so re-running the same identity refuses identically;
the boot repair therefore classifies this failure and escalates it to the
roll-forward backstop — the same route a refused CFC migration takes — rather
than retrying a version that cannot read its own root. A root an `inSpace()`
call placed at its space's reserved root address is not rolled forward, nor is
one whose own stored label says it represents a principal, as a profile's
does: the failure surfaces and the root stays as it is.

During space open,
`ensureDefaultPattern` performs this transaction before calling `startPiece`,
and the updated root still takes the persisted-result dependency-sync path
before its first start. This lets an obsolete pattern that cannot load be
replaced before bootstrap without reading unsynchronized owned cells as their
schema defaults. If the piece is already running, the
watcher cancels its old reactive nodes and re-instantiates the new pattern onto
the **same result cell**. The watcher reads from storage before it does: the
writer authority the new pattern inherits, and any document the new pattern
reads that the replica lacks. `ensureDefaultPattern` waits for that
re-instantiation, through the runner's `patternPointerFollowed()`, so the root
it returns runs the new pattern whether or not the root was running when it
was opened. A runtime that seals its writes into a serving wave is the
exception. There the watcher re-instantiates once the wave carrying the new
pattern's setup has settled, so that a withdrawn setup leaves the old graph in
place, and a wave settles after the cycle that sealed into it has ended. A call
made within that cycle cannot wait for the settlement, so on such a runtime
`ensureDefaultPattern` returns with the old pattern's graph still running.
On a client runtime the watcher re-instantiates only once the setup it stages
for the new pattern has committed, and a refused setup leaves the old pattern
running under the moved pointer. Until the piece settles on one of the two, an
event for its streams waits, and then runs the handler of the pattern it
settled on.

- **Survives**: the result cell's entity and inbound links. State remains
  reachable when the new pattern reads it through the same stable keys and
  causes.
- **Can become unreachable**: data under keys the new pattern drops or
  renames. This continuity is a semantic contract. CI and golden replay tests
  must exercise representative prior state and verify that the proposed source
  still reads and preserves it. The deployment runtime does not try to infer
  stable-key or stable-cause compatibility.

Opening any other piece that is already running waits the same way, through
the same `patternPointerFollowed()`, for two kinds of pointer move. `openPiece`,
and a `getPieceCell` that reconciles, wait for the move their own reconcile
made, and for any earlier move the piece's watcher has already observed. They
wait after the reconcile, and again after the start where the open starts the
piece, since a start that was in flight before the pointer moved can
instantiate the outgoing pattern.

The watcher observes a move in a scheduler pass. An open whose reconcile moved
the pointer therefore waits for the runtime to go idle first. An open that
moved nothing does not, because that wait lasts until every piece in the
runtime is quiescent. Such an open does not wait for a move committed
elsewhere that the watcher has yet to observe.

The wait is for the opened piece's watcher alone, and lasts as long as that
watcher takes. For a pointer another replica moved to a pattern this runtime
has not compiled, that includes loading the pattern, which starting the same
piece would wait for if it were not running. A re-instantiation that fails is
logged and leaves the piece on the pattern it was running, and the open
resolves all the same. On a runtime that seals its writes into a serving wave
the re-instantiation follows the wave's settlement, which the wait does not
cover.

An automatic update from a `system:` origin runs no structural comparison,
because the release gate below is a better check than the runtime could make
and repeating a weaker version of it would only refuse releases the gate
already cleared. That exemption is what this document buys; a candidate from
any other origin has to prove itself, today by leaving the piece's argument and
result schemas exactly as they are. A manual
source replacement compares either way, reports an incompatibility as a
warning, and can proceed only after explicit acceptance. Neither a structural
check nor the gate proves semantic state continuity on its own. The
root-interface contract remains mandatory in every case. See the
[`Compatibility policy`](../piece-source-lifecycle.md#compatibility-policy).

### The CI gate (`deno task pattern-compat`)

Because the updater applies without that comparison, an incompatible schema
that merges reaches every running piece. CI carries the check instead:
`tasks/pattern-compat.ts` compiles every authored pattern and proves its
argument/result contract against every contract recorded for it under
`patterns/baselines/`, using the same
`assertPatternSchemasBackwardCompatible` that `cf piece setsrc` enforces — so
the two paths cannot drift apart on what "compatible" means.

- A baseline is a small JSON file holding only the two schemas. That is the
  whole input to the check, so no compiled artifact or old source is needed.
- **Every** baseline is checked, never just the newest: a piece rolls forward
  from whatever version it last opened at, and the evolution-policy allowances
  are not guaranteed to compose across steps.
- One refusal is policy, not shape drift: a baseline that describes a
  `FabricSpecialObject` structurally — an object schema whose `required` carries
  the `FabricSpecialObject` brand key, the emission of pre-vocabulary
  compilations — is not accepted against the `FabricPrimitive` type name (`{
  type: "FabricBytes" }` and friends) the same authored field compiles to
  today, even with the source unchanged. Stored values re-stage verbatim
  across an update, so a structural inhabitant of the wrong kind would
  survive it only to fail every prototype-matched read; updating such a piece
  takes redeployment or `dangerouslyAllowIncompatibleSchema`. The full
  argument lives with the check (`schemaSubsetIssue`,
  `runtime/piece/src/schema-compatibility.ts`).
- Baselines are **never pruned**, and `deno task pattern-compat --update` can
  only add one. An author-run command that could remove a baseline could remove
  the one that would have caught the break.
- A pattern with baselines that no longer yields a contract — file deleted, or
  no longer exporting a pattern — is reported: pieces tracking that path are
  pinned to their current pattern forever, and nothing surfaces on the piece.

The gate is structural only. State continuity — data under keys the new pattern
drops or renames — needs the golden replay described above, against captured
prior state rather than a schema.

## System-source patterns — the loop

**Serving side (memoized per file for the process lifetime; patterns are fixed
for a host's lifetime).** The pattern route answers a `?identity` query param.
For a requested file: walk its authored import closure via single-file reads
(works in a compiled binary — no directory enumeration) → hash the **pristine**
authored bytes → return the entry identity. **No type-check, no emit** — the
light computation (`resolveEntryIdentity` in the runner). The worker
independently checks the result by compiling the downloaded closure and
comparing its compiler-produced entry identity.

Where the deployment states when it released what it serves
(`TOOLSHED_RELEASED_AT`), the response carries that time beside the identity, in
a `CF-Released-At` header holding an RFC 3339 date-time, exposed to cross-origin
readers. It is one value for everything the deployment serves, and it is what
orders two identities of one file: a content hash says only that two sources
differ, never which is the later release. It is the time of the deploy rather
than of a commit or a build, so deploying an earlier commit again, to roll a bad
release back, is the latest release the deployment has made.

Every response also carries, in a `CF-Pattern-Key-Moves` header exposed the same
way, how many moves the deployment's table of moved pattern keys records
(`PATTERN_KEY_MOVE_COUNT` in `pattern-key-moves.ts`). The table only grows, so a
runtime that counts fewer than the host lacks a move the host's patterns may
have made. Adopting a release records, for each of its modules, the module of
the running pattern it succeeds, and a module that moved matches only through
the table, so such a runtime would record no predecessor for it, and the module
would lose, for good, the authority its predecessor held to write the piece's
data.

Attached source roots travel as repeated `sourceRoot` query parameters naming
full `/api/patterns/` pathnames, retaining any percent-encoding. The route accepts
up to 32 distinct roots, validates their paths, and caches by the entry and sorted
roots. Closure validation shares one import graph across the entry and every
root, so adding roots does not repeatedly parse the combined file set.

Three implementation facts make the light identity equal what the worker stores
as `patternIdentity`, verified by a parity test against the real
`default-app.tsx`, `home.tsx`, and
`examples/phonetic-speller/main.tsx`:

- **Hash pristine, not injected.** The engine restores each module's original
  pre-injection bytes (`pristineModuleSources`) before hashing, so the light
  path must hash the authored source, not the helper-injected pretransform
  output. Hashing the injected form silently diverges.
- **Name modules by their URL pathname.** A module's identity folds in its
  authored path (`computeModuleHashes`). The worker compiles system patterns
  over HTTP, where `HttpProgramResolver` names every module by its URL pathname
  (`/api/patterns/…`). The route therefore computes `?identity` over
  pathname-prefixed names — **not** patterns-root-relative names — or the two
  identities never match and the check re-updates forever. That computation is
  the runner's `PatternsRoute`, which every host mounts rather than reproduces,
  because a host whose answer differed by a byte would be one no runtime could
  adopt.
- **Assemble the program the worker assembles.** Resolving a pattern for a
  compile attaches every file that a `dataFile()` call in its closure reads,
  and the compiler folds each one into the hash of the module that reads it,
  which the entry's hash covers. The light path
  attaches them by the same step (`attachDeclaredDataFiles`), and reads each
  one as a program stores it, through `decodeDataFile`: a binary image, font,
  or sound as its base64 `data:` URL, and any other file, SVG included,
  strictly as UTF-8,
  keeping a leading byte order mark that decoding it as source would drop.

Both the `?identity` representation and every source-module representation use
strong checksum `ETag`s with `Cache-Control: public, no-cache`. The identity
itself, with the release time where there is one, is the `?identity` validator,
so revalidating after a redeploy of unchanged source gets a `200` carrying its
new time rather than a `304`; a source module's validator is the SHA-256 of its
exact response bytes. Clients therefore retain unchanged bytes but must
conditionally revalidate them before every update attempt.

**Runtime side (when the piece is opened).** Resolve the piece without starting
it, run this loop, re-resolve the cell after any metadata transaction, and only
then start it:

1. `url` = the patterns route the piece's stored `patternSource` ref expands
   to. A piece that records nothing follows nothing, and so does one whose
   source is not a `system:` ref. A rooted path from before the scheme existed
   is first re-stamped as the ref naming the same file. A surface the runtime
   instantiates for itself supplies the ref it was made from, so one that
   records none records it here and is followed from then on like any other
   piece; one that records another origin keeps what it records, because that
   is its owner's choice and not the runtime's. `host` =
   `mappedHostFor(space) ?? apiUrl`; the ref is host-relative, so the request is
   same-origin by construction.
2. `currentId` = a revalidating `GET {host}{url}?identity` for this attempt
   (`fetch` cache mode `no-cache`). A matching `ETag` may reuse the cached body
   after a `304`; the browser may not replay it without validation. An HTTP
   failure, empty response, or exception performs no metadata write; the
   subsequent start retains its normal loud failure.
   When the entry-only identity differs from the running identity, read the
   verified stored program. If it carries attached source roots, request the
   identity again with those roots and retain them during source resolution.
   A matching entry-only identity needs no stored-source read. If an attached
   root cannot be resolved, the piece keeps its running source.
3. If `currentId` equals the running `patternIdentity.identity`, probe that
   exact stored artifact. A successful load is done. A missing or unloadable
   artifact continues to compile from source rather than taking the fast path,
   which is what puts the artifact back. Either way, an answer stating a later
   release time than the running source's moves that time forward: the
   reconciliation record confirms the running source at it.
4. The running source's release time is the later of the one the revision that
   adopted it records and the one the reconciliation record confirms for it.
   If `currentId` differs and the running source has a release time, an answer
   stating an earlier time or none is an earlier release than the piece runs.
   The piece keeps its source, and the attempt records that it follows its
   origin, naming the source it runs rather than the earlier one offered, so
   that hosts offering the two releases in turn leave the record as it is.
   Two answers stating the same time are not ordered, and an answer to a piece
   whose source records no time is not either. A running artifact that will
   not load has nothing to start and continues regardless, so the earlier
   release is a rescue, unless the piece's history records its move from the
   offered source to the running one. A runtime older than the release a piece
   moved to cannot load it either, and in that case is behind it rather than
   holding a dead pattern: the piece keeps its source, as against any earlier
   release, so a stale runtime and a current one sharing the piece do not move
   it between the two. A release time that is not one leaves the piece's
   source as it is, like a failed identity request.
   If `currentId` differs and the answer's move count exceeds this runtime's,
   the piece keeps its source, and the attempt records the release unapplied:
   a runtime whose table knows the moves adopts it. That holds for a rescue
   too: a piece whose running artifact will not load stays unstarted on this
   runtime until one that knows the moves opens it, since adopting would record
   no succession across a move this runtime lacks, and that loss is for good. An answer with no move
   count orders nothing, and one that is not a count leaves the piece's source
   as it is, like a release time that is not one.
5. Revalidate `{host}{url}` and every module in its complete authored import
   closure with the same `no-cache` fetch policy, then compile with the export
   symbol the piece already runs. Apply only when the compiler supplies an
   entry ref whose identity exactly equals `currentId`; never synthesize a ref
   or fall back around `?identity`. A fetch, compile, evaluation,
   missing-entry-ref, or identity-mismatch failure leaves the piece unchanged.
6. Synchronize the piece's stored argument, then write the transition, whose
   revision records the release time the answer stated, if any. The
   captured identity and source must still match on every attempt, and so must
   that argument, so a concurrent edit, detach, repoint, or replacement wins.
   A piece that is not running has the candidate staged over its document in
   the same transaction; a running one has its pointer moved and is
   re-instantiated by the watcher already installed on it. Staging the candidate
   is also what refuses one the piece's stored data cannot satisfy: the setup
   rejects it, the transaction fails, and the piece stays as it was.
7. Start the piece. A piece compiled moments ago from the source it was created
   with is started directly: following that origin again would only fetch what
   it was just built from. A surface the runtime is instantiating for the first
   time reaches this loop with no piece to follow yet, so steps 2 and 5 resolve
   its supplied ref outright, and the run that brings the piece into being
   records that ref with its creation revision.

## End-to-end identity check

The safety condition is about the content used for this attempt, not the git
revision reported by either process. The toolshed advertises an authored-closure
identity through `?identity`; the worker then downloads the entry and every
import, compiles them locally, and accepts only the compiler-produced entry ref
with that exact identity.

This also fails closed across a rolling deployment. If `?identity`, the entry
source, or any import comes from a different revision, the assembled closure
normally hashes to a different entry identity and the pattern pointer is not
written. The same rule covers an identity-algorithm incompatibility between an
older worker and a newer toolshed: disagreement prevents the update. No
`/api/meta` request, git-SHA comparison, pattern response build header, or
worker-to-shell version-skew signal is part of the authorization path. The
release time is not part of it either: it decides whether a candidate is a later
release than the running one, never whether the content is what the host
advertised.

What fails closed within one attempt does not settle anything across attempts.
Instances serving two releases at once — a deployment partway through
restarting them, two deployments reaching the same memory — answer one piece's
successive attempts differently, each consistently, and each answer differs from
what the last attempt adopted. Ordered by identity alone, the piece would move
on every attempt. The release time is what keeps it on the later release:
step 4 refuses the earlier one.

Authored identity deliberately does not fingerprint bare runtime imports or the
runtime's implementation. Local compilation and evaluation are a capability
check: a closure that needs an unavailable API, cannot be transformed, or does
not reproduce `currentId` leaves the root unchanged. They are not proof that two
API-compatible runtime builds assign identical semantics to the same closure;
that residual is bounded by system-pattern golden replay and fast redeploy, as
with other schema-valid but semantically wrong updates.

`COMMIT_SHA` remains build metadata only. A source-run toolshed may use it as
the fallback `gitSha` returned by `/api/meta`, matching the field a compiled
binary populates from baked build metadata; the updater does not consult it.

## Detecting and bounding bad updates

- **CI golden replay** against the short, controlled system list before
  shipping — the primary defense (feasible precisely because the list is short
  and we own the source). Synthetic home-shaped and default-app-shaped replays
  prove that the update mechanism preserves representative stable-key state.
  Broader release coverage still needs fixtures for each supported
  version-to-version transition.
- **Self-heal from a borked ship**: fix source → new identity → a root's next
  space open compiles and swaps it before bootstrap; an ordinary pattern's next
  instantiation starts its current graph and then rolls it forward in place.
- **Rollback = redeploy**: ship the prior source → toolshed serves the prior
  identity → the same swap rolls back. No per-piece rollback state needed.
- **Escape hatch**: manual `recreateDefaultPattern` remains (state-losing; last
  resort).
- **Residual**: schema-valid-but-semantically-wrong is not reliably detectable;
  it is *bounded* by fast rollback + golden replay, not gated on.

## Build sketch (seams)

- **Patterns route**: `?identity` handler + per-process `{ name → identity }`
  cache, and strong checksum `ETag` + mandatory revalidation for identity and
  source responses. All of it lives in the runner
  (`harness/patterns-route.deno.ts`), beside `computeModuleIdentities` and
  `transformInjectHelperModule`, because the identity it answers with is the
  one a worker computes from the same source. A host supplies the directories
  and mounts the route: toolshed at `patterns.routes.ts` /
  `patterns.handlers.ts` / `patterns-server.ts`, and a self-hosted test
  harness beside its own storage server.
- **Runtime worker**: `SourceReconciler` owns per-space host resolution,
  conditionally revalidated `?identity` and source-closure fetches, locally
  compiled source-closure verification, and the guarded transition. The piece
  controller awaits it whenever a piece is opened, before that piece starts.
- **Piece**: `patternSource` meta getter/setter; stamped by URL-based creation
  and recreation from the applicable source (system path, or a `cf:` ref derived
  from `defaultAppUrl`). Custom `RuntimeProgram` recreation remains unstamped;
  its optional repository locator is separate provenance.
- **Home root and creation configuration**: `defaultAppUrl` currently lives on
  the home root. Root lifecycle unification moves it into durable
  space-creation configuration outside any root piece. A per-space host-hint
  store is a later addition.
- **Grammar/resolver**: implement `cf://host/...` (register-on-ingest; today
  it throws "M3 not yet supported"); slug-optional = space root.

## Phasing

1. **Default (non-home) space root, always-update.** Least risky —
   `default-app.tsx` carries little durable state. `patternSource` field +
   in-place swap + toolshed `?identity` + local compiled-identity check.
2. **Home root.** Carries real user data (favorites/journal/spaces). A
   representative golden replay enabled its rollout with the other system
   roots. Broader version-to-version CI coverage remains release discipline,
   not a deployment-time semantic check.
3. **One path for every piece.** Following an origin runs when a piece is
   opened, whatever kind of piece it is and whatever kind of origin it records,
   with source history as specified in
   [`../piece-source-lifecycle.md`](../piece-source-lifecycle.md).
   Migrating a piece's data onto a candidate whose contract differs from the
   accepted one, saying on the piece's own source panel when it has stopped
   following its origin, and offering to take a refused candidate anyway, are
   the pieces of that path still missing.
4. **Creation configuration.** Move the home root's `defaultAppUrl` into
   creation configuration outside any root piece, and validate the
   root-interface contract whenever `defaultPattern` is created or relinked.
5. **Cross-host origins.** Validate and register the supplied space-to-host hint
   through the ordinary per-space storage manager before opening the origin
   space. After registration accepts it, persist it before committing a
   hostless canonical origin, and hydrate it before later resolution. Do not
   create a secondary session. A seeded route can only be confirmed. Once a
   late hint is accepted, a different hint is a conflict even before the space
   opens. After the space opens, only the hint already in effect can be
   confirmed. Any other route attempt fails the transition. Add ordinary
   authorization checks. Cross-host routing uses the same provenance checks as
   a source flow between spaces on one toolshed. Reliable recovery from an
   unavailable host or a moved space remains open design work.

## Resolved questions

1. **System-pattern identity query.** Keep the implemented `GET …?identity`
   application protocol. It returns the identity of the complete authored
   pattern closure, so neither a raw source-file `ETag` nor a `HEAD` request can
   replace it. Strong `ETag`s and conditional revalidation apply independently
   to each HTTP representation and complement the closure identity.
2. **Space-root lifecycle and migration.** A space root is an ordinary piece.
   The system chooses its initial source when creating the space. The configured
   default affects only future roots. Migration does not infer tracking consent
   from the root role. Update, detach, follow, fork, revert, and repoint use the
   ordinary piece rules. Assigning the root role separately requires
   root-interface compatibility.
3. **Home-data stable addressing.** `home-golden-replay.test.ts` pins
   representative favorites, journal, and spaces state across an in-place
   update. That evidence allowed the home root to follow its origin like every
   other piece. Future supported source transitions need CI fixtures using
   representative prior state.
4. **Compatibility checks and deployment boundary.** Publishing or uploading
   pattern source does not compare it with an existing piece. A manual
   replacement compares argument, result, and retained-input schemas, warns on
   a known incompatibility, and requires explicit acceptance to continue. An
   automatic origin update blocks the same known structural incompatibility
   because no user is present to accept it. The root-interface contract remains
   mandatory. Stable keys, stable causes, intended migration, and behavior are
   verified by CI audits and golden replays. The runtime does not try to infer
   those semantic contracts during deployment.
