# Row client

## Standalone development build

Run from the repository root with the Rust WebAssembly target and Chrome
installed. The build compiles the source module, builds the native server and
release WebAssembly core, bundles the browser entry, and prints the command that
serves the output. Keep the database, descriptor and lock outside the public
subdirectory.

```sh
deno run -A runtime/row-client/scripts/build-browser.ts base/pattern-language/survey/lunch-poll/main.tsx "$(mktemp -d)" --compiler=rust --bootstrap runtime/row-client/demo/lunch-poll.json --cache-assets
deno run -A runtime/row-client/scripts/build-browser.ts base/pattern-language/survey/topics/ui.tsx "$(mktemp -d)" --compiler=rust --bootstrap runtime/row-client/demo/topics.json --cache-assets
deno test -A runtime/row-client/integration/rust-compiled.browser.test.ts
deno run -A runtime/row-client/scripts/two-browser.ts --compiler=rust
deno run -A runtime/row-client/scripts/fabrichat-browser.ts --verify
deno run -A runtime/row-client/scripts/home-browser.ts --verify
```

Use `--compiler=rust` in `build-browser.ts` or `two-browser.ts` for a native
build without a TypeScript compiler dependency. Cargo needs the locked crates in
its offline cache. The native `commonfabric-compiler --compile` CLI collects
imports inside the entry directory. The builder installs each executable against
its manifest hash and verified imports in dependency order. The root files are
`instance.plan`, `instance.debug` and `instance.lock`. Linked plans and debug
attachments live under `plans/`, named by executable hash. The shell uses the
root's explicit `[UI]` view from the lock, recorded in `manifest.json` alongside
the import edges and per-plan bindings. The default `--compiler=ts` uses the
TypeScript compiler.

The Rust browser suite checks both the static build graph and the modules
executed by the builder for TypeScript compiler dependencies. It checks the
viewport and WebSocket compression for each viewer, and requires reloads to
transfer less than 60 KB of HTML and zero bytes of browser assets. For a vote
change and a reset, the receiving tab must update its tally within 50 ms of the
WebSocket message, with one combined delivery and tick from the worker.

For verified session text editors, the Rust build checks whether all queries
only copy the draft into display fields and event arguments. The browser core
overlays those copies locally. Sending the draft back as a view refresh would
cause the server to validate the changed editor against the session default.
Computed controls and durable actions still go to the server. Overriding
`inputs` disables this optimization. The static page served by
`commonfabric-row-server` embeds the verified plan hash and editor fields. Both
boot paths bind those fields to the subscribed instance.

The native server descriptor lists the root and its code imports in `plans`.
They share one lineage. The TypeScript build lists separately installed
libraries in `libraries`. Pass `--bootstrap FILE` to supply a JSON object like
[`demo/lunch-poll.json`](demo/lunch-poll.json). Use `{"rows":[]}` for plan
defaults.

- Each entry in `rows` names a relation relative to the pattern, such as
  `/PerUser` or `people.profile/row`. Use column names in `fields` and `attest`
  and relation names in row references. The build resolves them through
  `instance.lock`. A numeric `relation` selects numeric IDs throughout the row.
  Supply one entry per relation. The server fills defaults and checks field
  values against the plan.
- Use `each_principal: true` for a row per development signer, or `subject` for
  a specific signer's DID. In `fields`, `{"context":"principal"}` binds a
  principal and `{"context":"subject"}` binds its text. `{"row":540002363}`
  references a row by relation ID. The optional `attest` array lists supplied
  field IDs that represent the subject.
- The build derives `inputs` from the compiler lock across the root and its
  libraries. An explicit `inputs` array replaces those bindings. Each binding is
  an `[inputId, relationId, fieldId]` triple.

The development shell selects a signer with `?viewer=0` or `?viewer=1`.
Development signers last for one server process. Each navigation gets a fresh,
private document with the filled view and its first delivery. The worker
verifies the first paint before adopting it.

By default the document includes the entire browser build in one response. Add
`--cache-assets` to serve the page module, worker and WebAssembly core at
immutable URLs based on their contents. Chrome can then reuse all three on
reload. The remaining transfer depends on the size of the filled view.
`build-browser.ts` passes the flag to the printed `serve.ts` command. Run that
command to start the server. You can also add or remove the flag on the command
without rebuilding.

The FabriChat and Home launchers compile the source module and start a loopback
server. The fixture loader resolves signer indices and loads ordered rows and
tagged values against the compiled schema. With `--verify`, Chrome checks two
viewers, including message windows, quotes and thread children in FabriChat, and
owner tabs, the overview child and visitor redaction in Home. Add `--extended`
to also exercise the private conversation editor or favorite removal. These
checks fail if the server refuses the corresponding projection or write.

### Verifying an out-of-window quote

Run the focused Chrome check in either asset mode.

```sh
deno run -A runtime/row-client/scripts/fabrichat-browser.ts --verify --quote-first
deno run -A runtime/row-client/scripts/fabrichat-browser.ts --verify --quote-first --cache-assets
```

This check clicks **Show quote** before **Show earlier messages** and verifies
that the quote renders and closes cleanly while both viewers still show only 30
articles, backed by bounded, clearance-checked transitive application support
projection in `runtime/core/exec/src/client/views.rs`.

## Mixed List and Mixed Board

These launchers select the named consumer from a survey module that also exports
providers. Both currently stop at compilation, before fixture loading or Chrome
startup. Mixed List reports `LANG-27` for the `StoredTitle` and
`PolicyCertified` atoms. Mixed Board reports `PLAN-61` for the reference target
of `Writable<Status>`.

```sh
deno run -A runtime/row-client/scripts/mixed-list-browser.ts --cache-assets
deno run -A runtime/row-client/scripts/mixed-board-browser.ts --cache-assets
```

Verification is the default. The list checks sorted paging, expansion, selection
and per-reader seen state. The board checks search, expansion, cross-column
moves and renaming with a second viewer. The fixtures describe the visible
fields. Writes also require the providers' writable fields and verbs to be
bound. Neither survey exposes a create button.

Use `--serve` to request a loopback server on port 8094 for the list or 8095 for
the board. Override the port with `--port N` and repeat `--dev-origin URL` for
each proxy origin. Both modes accept `--cache-assets`. On reload the
verification counts the document, page resources and worker resources for each
viewer and checks that both modules and the Wasm transfer zero bytes with
caching enabled.

## One development space on one origin

The directory at `/` links to `/<space>/<slug>?viewer=N`. Changing the viewer
updates all the links. Each compiled directory keeps its own database and
private loopback backend. The viewer number selects a development signer in each
backend. Signer keys are independent and last for that process. The shell
exposes one port, checks that every directory has the same browser build, and
shares the three immutable URLs with `--cache-assets`. Each live socket uses a
one-use cookie scoped to `/<space>/<slug>/live/<session>`.

Run from the repository root. Set `snapshot` to a public board export containing
at least 4,222 consecutively numbered topics. Use `--compiler=rust` for this
board size. The default TypeScript build can exceed the native projection limit
when opening the first view. To start with an empty board, replace the import
command with
`deno run -A "$r/scripts/build-browser.ts" base/pattern-language/survey/topics/ui.tsx "$d/topics" --compiler=rust --bootstrap "$r/demo/topics.json"`.

```sh
r=runtime/row-client
d=$(mktemp -d)
snapshot="$HOME/cf-snapshots/topics-board-snapshot.json"
deno run -A "$r/scripts/build-browser.ts" base/pattern-language/survey/lunch-poll/main.tsx "$d/lunch" --compiler=rust --bootstrap "$r/demo/lunch-poll.json"
deno run -A "$r/scripts/import-topics-snapshot.ts" --compiler=rust --snapshot "$snapshot" --limit 4222 --out "$d/topics"
deno run -A "$r/scripts/fabrichat-browser.ts" --out "$d/chat"
deno run -A "$r/scripts/home-browser.ts" --out "$d/home"
deno run -A "$r/scripts/space-demo.ts" --space demo --port 8096 --cache-assets \
  --dev-origin https://bernis-macbook-pro.saga-castor.ts.net:8096 \
  --fixture chat --fixture home \
  lunch="$d/lunch" topics="$d/topics" chat="$d/chat" home="$d/home"
```

Open `http://127.0.0.1:8096/` or configure one trusted tailnet route in another
terminal with `tailscale serve --bg --https=8096 http://127.0.0.1:8096`. Use
your machine's exact HTTPS origin in the command above. Anyone with access can
choose either signer. Remove the route with `tailscale serve --https=8096 off`.

The launcher accepts any number of `slug=directory` arguments. Use `--fixture`
for each build prepared by a fixture launcher's `--out` option. These use fresh
databases on each launch so that private rows belong to the current signers.
Other builds use their own `server.json` databases.

For display names or a saved configuration, put a manifest like this in
`$d/space.json` and run
`deno run -A runtime/row-client/demo/serve.ts --cache-assets "$d/space.json"`.
Paths resolve relative to the manifest. Space and instance slugs start with an
ASCII letter or digit and may also contain hyphens and underscores. The outer
manifest owns `listen` and optional `dev_origins`. The shell accepts the same
`--dev-origin` flags as for one instance.

```json
{
  "listen": "127.0.0.1:8096",
  "space": "demo",
  "instances": [
    { "slug": "lunch", "name": "Lunch Poll", "directory": "lunch" },
    { "slug": "topics", "name": "Topics", "directory": "topics" },
    {
      "slug": "chat",
      "name": "FabriChat",
      "directory": "chat",
      "fixture": true
    },
    { "slug": "home", "name": "Home", "directory": "home", "fixture": true }
  ]
}
```

Run `deno test -A runtime/row-client/integration/instances.browser.test.ts` to
check direct native editing and two simultaneous routes in one Chrome profile.

## Live FabriChat and Home demos

Run each launcher from the repository root in its own terminal. The examples use
`bernis-macbook-pro.saga-castor.ts.net`. Substitute your machine's full tailnet
name when running elsewhere.

```sh
deno run -A runtime/row-client/scripts/fabrichat-browser.ts --serve --port 8092 --cache-assets \
  --dev-origin https://bernis-macbook-pro.saga-castor.ts.net:8092
deno run -A runtime/row-client/scripts/home-browser.ts --serve --port 8093 --cache-assets \
  --dev-origin https://bernis-macbook-pro.saga-castor.ts.net:8093
```

Open `http://127.0.0.1:8092/` for the Garden club conversation or
`http://127.0.0.1:8093/` for the Home owner's overview, spaces and favorites.
Append `?viewer=1` for a second participant or the Home visitor. Each launcher
keeps its seeded database and signers alive until you stop it with Ctrl+C.
Restarting creates a fresh fixture. Both launchers also accept `--cache-assets`
with `--verify`.

Restrict the proxy to trusted tailnet users. Anyone who can reach a demo can
select either development signer. To enable HTTPS, run these commands in another
terminal and open the HTTPS URLs given to `--dev-origin`.

```sh
tailscale serve --bg --https=8092 http://127.0.0.1:8092
tailscale serve --bg --https=8093 http://127.0.0.1:8093
```

The background proxies outlive the launchers. Remove these routes with
`tailscale serve --https=8092 off` and `tailscale serve --https=8093 off`.

The shell binds only to `127.0.0.1`. Each `--dev-origin ORIGIN` adds to the
optional `dev_origins` array in `server.json`. Supply an exact HTTP or HTTPS
origin with a host and optional port. Credentials, wildcards, paths (including a
trailing slash), queries and fragments fail startup. A proxy can preserve the
configured authority in `Host` or rewrite it to the loopback listener. The
browser opens the relative live path using `ws` over HTTP or `wss` over HTTPS.
Each socket requires the matching origin and the navigation's one-use cookie.
The browser requests the `cf-row-v1` subprotocol. When the client offers
`permessage-deflate`, the shell negotiates independent compression contexts for
each message in both directions. It compresses outgoing binary messages of 128
bytes or more. Clients without the extension use uncompressed frames.

## Compiler fixture

The compiler test compares the current executable's handler and query traces
with the reference. To replay the 97,704-byte compiler fixture under its
matching verifier, run `bash runtime/core/tests/compiler/historical.sh` in a
checkout containing compiler revision `1d950d26e3`. The replay builds in a
temporary directory. Production admission always uses the workspace verifier.

## Browser host and wire contract

`RowClientHost` connects an authenticated row transport, a browser core, and the
renderer. The TypeScript CRAB v1 envelope in
[`src/protocol/codec.ts`](src/protocol/codec.ts) defines the browser-host wire
contract. The [browser adapter](../core/abi/browser-codec.ts) translates between
the host and the four Wasm exports. The host integration test builds release
Wasm and replays messages from the Rust server encoder.

The worker bridge offers `deliverAndTick` for an isolated live frame. When the
host is idle, it gives queued messages one event loop turn to join the batch. If
the frame is still alone, the worker returns both replies in one message and the
host applies the changes immediately. The entry counter still records one
`deliver` and one `tick`. A burst shares an animation frame tick. Messages
arriving after a tick has started collect for the next frame. Initial views,
subscription replies, and recovery use the animation frame scheduler.

After a sequence gap, the host delivers a space's frame deltas and outcomes
together once all its recovering subscriptions install replacement baselines.
Each baseline covers earlier deltas for its view. Frames for spaces with
installed baselines continue to reach the core during recovery. The host checks
transport sequence numbers before splitting frames, and deferred fragments
retain their original frame numbers in the queue. The host numbers each delivery
to the core separately and checks the applied number in its reply. Paint and
event replay resume after all recovering subscriptions are resolved and deferred
frames are drained. If the connection drops during the drain, replacement
baselines and replay supersede the remaining deltas and committed outcomes
together. A plan reload pauses event sends and retries for the affected space
until its replacement baselines arrive. Unmounting a subscription cancels its
sends and retries. Disconnecting expires unanswered sends. Replies retained
during recovery can settle after recovery, and a `plan-changed` outcome can
still reload mounted views in the same space.

Queued deliveries and deferred frames share a limit of 256 messages and a
default byte budget of two maximum-size CRAB frames. Set
`maxQueuedDeliveryBytes` to change the byte budget. Overflow closes the session
and reports the error through `onError`. When using `openWorkerCore()`, pass its
`close` callback as `releaseCore`. The host terminates an owned worker
immediately if a core call is outstanding. When the core is idle, it gives the
session unsubscribe up to `shutdownTimeoutMs` (100 ms by default) before
terminating the worker. For a caller-owned core with a call still running, the
host closes the transport and disposes the renderer immediately, then calls
session unsubscribe when that call settles.

## Renderer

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

A slot mount names its parent instance and slot number. The worker resolves
application sites and member handles against the installed plans, including
plans arriving with a later frame. A member without the requested exported view
receives a `Minimum` command carrying the reader's text field. The renderer
inserts a text node at the anchor. List moves preserve the mounted subtree.
Removal retires its listeners and event targets.

A direct gesture names the handler in its instance's plan. Session-only edits
run locally. The browser can refresh a remote view that depends on changed
session fields without invoking a handler on the server. Shared and per-user
edits go to the server even when the handler has no public verb. For mixed
writes the browser keeps predicted session edits pending until the server
commits them or a refusal restores the previous values.

## Applying changes

`apply(changes)` processes a batch in order and returns diagnostics with the
command index. Invalid templates include the template key and a diagnostic
message. Sink violations include the template key and the hole ID when
available. A rejected sink write leaves the rest of the batch running. The shell
can receive core refusals through `onRefused`. If DOM placement fails during
`ListInsert`, the renderer removes any placed nodes, disposes the staged item
and its descendants, and reports the failure before continuing the batch.

`ListMove` moves existing node ranges with the DOM's state-preserving move
operation, `moveBefore()`, where available. It restores live selection ranges in
place and uses directional selection APIs if the anchor or focus still needs to
be restored. Lifecycle-sensitive `cf-*` components must implement
`connectedMoveCallback()` to preserve component state during `moveBefore()`. On
hosts with `insertBefore()` alone, the renderer rotates intervening siblings
around a focused or composing item that needs to move. Other items can move past
an edited item while it stays connected. An ordinary insertion can run
disconnect and reconnect callbacks on the nodes it relocates. `Rekey` changes
the list's key lookup.
[Custom element move behavior](https://html.spec.whatwg.org/multipage/custom-elements.html#custom-element-conformance)

`onEvent` receives the instance reference, binding index, event type, and
declared handle values. When the binding declares scalar payload fields,
`onEvent` also receives `payload`. By default the renderer reads those fields
from the event's own detail data and falls back to scalar event or element
fields when the detail field is absent.

For file controls, pass `fileSession(base, token, space, instance)` as the
renderer's `files` option. The base URL and hex token come from the
authenticated deployment and its welcome. A `cf-file` picker uploads the
selection in order. One `cf-files` gesture carries the admitted entries and
their receipts. The control shows progress and each refusal locally. A fully
refused selection produces no gesture.

A `BlobSource` hole targets `src` on `img`, `audio`, `video`, or a `cf-file`
download button. The host asks for the current field by instance, view, list row
and column. The session token travels in the authorization header. The renderer
revokes the element's object URL when the value changes or the element is
removed.

For a `cf-submit` from `cf-input` (Enter) or `cf-textarea` (Ctrl/Cmd+Enter), the
standard component bindings read `detail.value` from the live editor. This
includes an empty string when the user clears the editor. A submit handler works
without a `value` binding or an `oncf-input` handler, even when the component
buffers changes.

During IME composition the renderer suppresses editing and submit events,
including `cf-submit`, `keydown`, `keypress`, `cf-keydown`, and `cf-keypress`.
It keeps the latest core value write for each composing control's destination
and applies it on `compositionend`. The optional `onDeferredIssue` callback
receives sink violations from these deferred writes.

`ComponentBindingRegistry` can bind component properties and supply handles and
scalar payload fields. Its optional `readPayload` receives the detail field name
(`value` for the compiled `detail` argument) and returns `undefined` to delegate
to the default reader. A property writer receives `undefined` for a reset.
Bindings can manage component-owned DOM while leaving template-owned children in
place. Bindings with subscriptions or other resources can return
`{ write, dispose }`. The renderer calls `dispose` when it removes the instance
or rolls back a failed mount. A handle reader returns `{ handled: true, value }`
to supply a value, including `undefined`, or `{ handled: false }` to use the
default DOM reader.

Text writes use `textContent`. URL writes accept HTTP, HTTPS, mailto, and
explicit relative paths or fragments, including the empty string. Style writes
accept checked CSS declarations and individual properties from the same safe
subset. That subset includes font stacks, grid and flex layout, bounded stacking
order, arithmetic with `calc()`, and references to declared inline custom
properties. The Rust JSX compiler accepts literal style attributes. For a
state-dependent style, use a conditional view with a literal on each branch. The
renderer also accepts a verified `Style` hole.

Static SVG templates accept only geometry and literal presentation attributes.
Links opening a new tab force `rel="noopener noreferrer"`. The `cf-markdown`
display renders headings, emphasis, code, lists, quotes and HTTP(S) links
through DOM constructors. Raw HTML remains text. The display wrappers
`cf-theme`, `cf-screen`, `cf-card`, `cf-badge`, `cf-avatar`, `cf-profile-badge`,
`cf-text` and `cf-heading` provide default styling and slots, and `cf-separator`
draws a styled divider. `cf-chip` sends `cf-click` and `cf-remove` without data,
and `cf-list-item` sends its `label` property with `cf-click` and its `expanded`
state with `cf-expand`. The renderer's vocabulary is independent of the elements
accepted by each compiler.

A trusted sink checks the policy on a `TrustedValue` before writing its string
to a text or checked attribute destination. Only the core ABI or boundary
decoder may mint a `TrustedValue`, after verifying kernel clearance. Host and
user code must pass those markers through unchanged and leave arbitrary values
unwrapped.

Template compilation rejects document-wide configuration, script, stylesheet,
plugin, and raw frame tags, including `base`, `meta`, `script`, `style`, `link`,
`embed`, `object`, and `iframe`. Guest frames use a `cf-iframe` component. Forms
use event bindings for submission. The renderer cancels native submission and
rejects template-defined `action` and `formaction` destinations as well as the
`form` attribute on every element.

## Tests

Run these commands from the repository root.

```sh
deno task --cwd runtime/row-client test
deno test -A runtime/row-client/integration/serve.test.ts
deno test -A runtime/row-client/integration/files.browser.test.ts
deno check runtime/row-client/src/mod.ts runtime/row-client/test/*.test.ts
```
