# Row client

## First-screen budget

[The browser check](src/boot/budget.ts) adds the gzip sizes of the client
script, worker and WebAssembly module. Their combined target is 470,000 gzip
bytes (250,000 for WebAssembly and 220,000 for JavaScript). The two scripts
together must fit in 220,000 gzip bytes and 750,000 decoded bytes. Passing
`--strict-wasm` to `integration/screen.ts` makes a miss on the WebAssembly
target or the combined total fatal. Otherwise both warn. The JavaScript limits
apply to every run.

The WASM startup check fails above 150 ms locally. On shared GitHub Actions
runners (`GITHUB_ACTIONS=true`) it allows five times that limit, 750 ms, to
catch large regressions under load. Use local runs for performance measurements.

The first page that Chrome opens on a machine can start several times slower
than the next ones. The check therefore opens the page once before the launch
that it measures, in a separate browser process with its own profile, and prints
the times of that first launch after the words `first launch`. Only the second
launch has to meet the limits.

The cold profile measures three intervals from the first response byte.
`startMs` ends when the dedicated worker first calls the WASM bridge
(T-CLIENT-15). This is the startup gate. `deliveryMs` includes that call and the
trip back to the page. `fromFirstByteMs` continues through the first interactive
tick. Report samples above CLIENT-61's proposed 150 ms p95 and collect a
distribution before evaluating that target. The sample reports decoded totals
and network transfer separately.

## Standalone development build

Run from the repository root with the Rust WebAssembly target and Chrome
installed. The build compiles the source module, builds the native server and
release WebAssembly core, bundles the browser entry, and prints the command that
serves the output. Keep the database, descriptor and lock outside the public
subdirectory.

```sh
deno run -A runtime/client/scripts/build-browser.ts base/pattern-language/survey/lunch-poll/main.tsx "$(mktemp -d)" --bootstrap runtime/client/demo/lunch-poll.json --cache-assets
deno run -A runtime/client/scripts/build-browser.ts patterns/apps/topics/ui.tsx "$(mktemp -d)" --bootstrap runtime/client/demo/topics.json --cache-assets
deno test -A runtime/client/integration/rust-compiled.browser.test.ts
deno run -A runtime/client/scripts/two-browser.ts
deno run -A runtime/client/scripts/check-flows.ts
```

The browser scripts compile every entry with Rust. Cargo needs the locked crates
in its offline cache. The native `commonfabric-compiler --compile` CLI collects
imports inside the entry directory. The builder installs each executable against
its manifest hash and verified imports in dependency order. The root files are
`instance.plan`, `instance.debug` and `instance.lock`. Linked plans and debug
attachments live under `plans/`, named by executable hash. The shell uses the
root's explicit `[UI]` view from the lock, recorded in `manifest.json` alongside
the import edges and per-plan bindings.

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
They share one lineage. Pass `--bootstrap FILE` to supply a JSON object like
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

## Checking survey and system plans

`check-flows.ts` reports the flow count and executable hash for each plan in
Lunch Poll, Topics, FabriChat and Home. Pass one or more names (`lunch-poll`,
`topics`, `fabrichat`, `home`) to limit the check. It uses the survey sources
for Lunch Poll and Topics and the system patterns for FabriChat and Home.

The `fabrichat-browser.ts` and `home-browser.ts` launchers compile the survey
entries and exercise their linked plans in Chrome with two viewers. FabriChat
checks the conversation window, quote visibility and thread panel. Home checks
the owner's overview and the unavailable view for the other viewer.

```sh
deno run -A --frozen runtime/client/scripts/fabrichat-browser.ts --verify --cache-assets --port 0
deno run -A --frozen runtime/client/scripts/home-browser.ts --verify --cache-assets --port 0 --extended
```

The cold browser suite in `runtime/client/integration/screen.browser.test.ts`
exercises the system patterns.

## Mixed List and Mixed Board

Both survey modules export a consumer and providers. The native compiler rejects
the `object` type in each module before fixture loading or Chrome startup. Use a
record type or `JSX.Element` for these declarations.

```sh
deno run -A runtime/client/scripts/mixed-list-browser.ts --cache-assets
deno run -A runtime/client/scripts/mixed-board-browser.ts --cache-assets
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
at least 4,222 consecutively numbered topics. To start with an empty board,
replace the import command with
`deno run -A "$r/scripts/build-browser.ts" patterns/apps/topics/ui.tsx "$d/topics" --bootstrap "$r/demo/topics.json"`.

```sh
r=runtime/client
d=$(mktemp -d)
snapshot="$HOME/cf-snapshots/topics-board-snapshot.json"
deno run -A "$r/scripts/build-browser.ts" base/pattern-language/survey/lunch-poll/main.tsx "$d/lunch" --bootstrap "$r/demo/lunch-poll.json"
deno run -A "$r/scripts/import-topics-snapshot.ts" --snapshot "$snapshot" --limit 4222 --out "$d/topics"
deno run -A "$r/scripts/space-demo.ts" --space demo --port 8096 --cache-assets \
  --dev-origin https://bernis-macbook-pro.saga-castor.ts.net:8096 \
  lunch="$d/lunch" topics="$d/topics"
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
`deno run -A runtime/client/demo/serve.ts --cache-assets "$d/space.json"`. Paths
resolve relative to the manifest. Space and instance slugs start with an ASCII
letter or digit and may also contain hyphens and underscores. The outer manifest
owns `listen` and optional `dev_origins`. The shell accepts the same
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

Run `deno test -A runtime/client/integration/instances.browser.test.ts` to check
direct native editing and two simultaneous routes in one Chrome profile.

## Development origins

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

On `/ws`, the shell offers
[per-delivery compression](../core/server/README.md#open-a-session) when the
browser supports it. The session socket expands each compressed delivery before
routing its CRAB frame to the host.

`RowClientHost` connects an authenticated row transport, a browser core, and the
renderer. The TypeScript CRAB v1 envelope in
[`src/protocol/codec.ts`](src/protocol/codec.ts) defines the browser-host wire
contract. The [browser adapter](../core/abi/browser-codec.ts) translates between
the host and the four session exports. The host integration test builds release
Wasm and replays messages from the Rust server encoder.

The trusted iframe host takes a local core from `bindWasmCore` at mount time.
Load the Wasm module before mounting. A message handler checks the guest's
accumulated label synchronously through `guest_can_write` before forwarding an
event. The worker bridge is asynchronous and cannot supply that check.

The worker bridge offers `deliverAndTick` for an isolated live frame. When the
host is idle, it gives queued messages one event loop turn to join the batch. If
the frame is still alone, the worker returns both replies in one message and the
host applies the changes immediately. The entry counter still records one
`deliver` and one `tick`. A burst shares an animation frame tick. Messages
arriving after a tick has started collect for the next frame. Initial views,
subscription replies, and recovery use the animation frame scheduler.

While the trusted confirmation dialog is open, an idle worker can preview a
reviewed gesture. A preview consumes no event number and creates no pending
edit. Only confirmation permits the host to attach evidence and send the event.
If the subscription, positions, gesture, clock second and core state still
match, the host can send as soon as the bridge confirms it posted the commit to
the worker. Without that confirmation it waits for the submission result. A
failed dispatch or a preview unanswered for five seconds closes the session
without sending the gesture. Disconnecting invalidates the review.

Each authenticated session has its own mapping from class numbers to exposed
labels. A fresh baseline can therefore redact a principal whose delegation
expired. Each subscription retains the classes its confirmed rows need across
incremental catch-up. A live replacement keeps the session mapping and rebuilds
the review labels from the complete baseline without completing an outstanding
request.

When a new authenticated session opens, the host queues a
[reconnect control](../core/abi/browser-wire.md#requests-and-replies) before
delivering any views to the retained core. A catch-up resumes only its own
subscription. A sequence gap or a position reset on the same connection keeps
the session binding.

After a sequence gap, the host delivers a space's frame deltas and outcomes
together once all its recovering subscriptions install replacement baselines.
Each baseline covers earlier deltas for its view. Frames for spaces with
installed baselines continue to reach the core during recovery. The host checks
transport sequence numbers before splitting frames, and deferred fragments
retain their original frame numbers in the queue. The host numbers each view
delivery separately and checks the applied number in its reply. Paint and event
replay resume after all recovering subscriptions are resolved and deferred
frames are drained. If the connection drops during the drain, replacement
baselines and replay supersede the remaining deltas and committed outcomes
together. A plan reload pauses event sends and retries for the affected space
until its replacement baselines arrive. Unmounting a subscription cancels its
sends and retries. Disconnecting expires unanswered sends. Replies retained
during recovery can settle after recovery, and a `plan-changed` outcome can
still reload mounted views in the same space.

While it is open, a page sends at most `EVENT_WINDOW` events ahead of what the
server has read (CLIENT-136). A reply to an event shows that the server has read
all events sent before it. Later events wait. With `recoverEvents`, the
transport keeps a journal and applies the limit itself, so the host hands it
every event at once. When the page closes, `RowSession` sends more of the
waiting events first. `boot/browser.ts` stores each event before it sends it.
Later messages wait with the event, so the order stays the same. It sends the
events it saved before a reload without this limit.

Queued deliveries and deferred frames share a default byte budget of two
maximum-size CRAB frames. They also share a limit of 256 messages. Editor
packets count only toward the byte budget. Set `maxQueuedDeliveryBytes` to
change the byte budget. Overflow closes the session and reports the error
through `onError`. When using `openWorkerCore()`, pass its `close` callback as
`releaseCore`. The host terminates an owned worker immediately if a core call is
outstanding. When the core is idle, it gives the session unsubscribe up to
`shutdownTimeoutMs` (5 seconds by default) before terminating the worker. For a
caller-owned core with a call still running, the host closes the transport and
disposes the renderer immediately, then calls session unsubscribe when that call
settles.

## Renderer

`@commonfabric/client/render` applies decoded core change lists to HTML under a
browser root. Pass a browser `Document` and root container to
`new Renderer(document, root, options)`. Tests can supply the same structural
DOM interface. The renderer owns the nodes it mounts under the root. Call
`dispose()` to release the mounts, listeners, and blueprint cache.

The renderer honors `prefers-reduced-motion: reduce` on native template
transitions, including when the viewer changes the setting while a view is open.
Position and size changes take effect immediately. Only `opacity`, `color`,
`background-color` and `border-color` keep their transitions and delays. The
browser applies the preference when it adopts a server-rendered screen. The
preference stays out of the serialized markup and pattern inputs.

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
- Each registered list carries the core's positive `windowId`. A reviewed action
  uses its owning list's window to select the displayed row's labels. The
  subscription itself uses slot zero. Lists with equal window definitions share
  a slot even when their positions in the template differ.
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
the list's key lookup and the row in the `path` of the parts inside the item.
[Custom element move behavior](https://html.spec.whatwg.org/multipage/custom-elements.html#custom-element-conformance)

### Event arguments

`onEvent` receives the instance reference, binding index, event type and
declared handles. A binding that requests scalar fields also receives a
`payload`. The core computes arguments from rows and the host supplies only the
person's input
([CLIENT-30](../../docs/specs/compiled-row-runtime/09-client-and-rendering.md)).
A field the host cannot supply is absent, so the core refuses a binding that
requests it.

- A native `input`, `textarea` or `select` supplies the event's `type` on its
  own `input` and `change` events. Checkbox and radio inputs supply only
  `checked` and `type`. Other inputs, textareas and selects supply `value` and
  `type`. A click and a pointer's press, release and move on a native element
  supply `fractionX` and `fractionY`, the place in that element. An activation
  with the keyboard, by a screen reader or through a label has no place. An
  optional field of the handler is then absent. Clicking or focusing a control
  supplies none of its contents.
- `cf-drop` of a `cf-drop-zone` supplies `sourceCell`, the handle of the dropped
  row, on its own or in `detail`. It also supplies `fractionX` and `fractionY`,
  the place in the zone where the person let go.
- A component supplies only its own event's fields listed in `EVENT_DATA` in
  [the renderer](src/render/renderer.ts). Other tags, events and fields supply
  no scalar detail. The renderer ignores a nested control's edits and custom
  events. Text edits, submissions and selections can supply the new value. The
  compiled `detail` field wraps that value. A checkbox supplies `checked`, and
  an expandable list item supplies `expanded`. A key press supplies the key and
  modifiers. Properties such as previous values, labels, names and copied text
  stay in the component.
- A new control that sends data needs a matching entry in
  [the compiler's `sent_data`](../core/compiler/src/types/jsx.rs) and tests on
  both sides. Uploads use the separate picker below.

### Who supplied the arguments

In a direct browser session, the core predicts entered values with empty
confidentiality and `AuthoredBy(principal)` integrity. A typed message or vote
can therefore reach a public `PerSpace` row. The server derives the supplier
from the authenticated session. It records the class on the submitted argument
row and on captured session inputs for replay. The protocol carries values, so
the supplier identifies who submitted the bytes. It proves neither a human
gesture nor the origin of each byte. A reviewed action requires independent
evidence and the server reconstructs its template captures, which have to equal
the values that the page sent
([LANG-32–34](../../docs/specs/compiled-row-runtime/02-pattern-language.md),
[CLIENT-53, CLIENT-67](../../docs/specs/compiled-row-runtime/09-client-and-rendering.md),
[LABEL-24, LABEL-25, LABEL-75](../../docs/specs/compiled-row-runtime/08-labels-and-policy.md)).
Declared event floors still apply. The kernel checks the resulting integrity and
all data dependencies at commit (LABEL-46, LABEL-71, LABEL-92–93).

[Directory admission](../core/server/src/directory/application/event.rs)
requires an unrestricted engine session without an `acts-for` link and a mounted
plan for a browser-only binding. Ordinary exported verbs use their own admission
path. The [engine route](../core/server/src/directory/routing.rs) also excludes
`acts-for` sessions. The [verified session](../core/server/src/session/chain.rs)
derives `write_bound` from a stated nonempty read bound on an `acts-for`
session. The server applies that confidentiality floor to nested arguments and
any captured session inputs, records the labels and decodes them again on
replay. Bounded sessions cannot submit a branch event or control refresh. A
session without a stated read bound gets no automatic floor
([IDENT-13–16, IDENT-26](../../docs/specs/compiled-row-runtime/22-identity-and-delegation.md#acting-for-a-principal)).
The harness sink additionally checks that a prompt came directly from the
authenticated input before retaining its authorship
([EFFECT-55](../../docs/specs/compiled-row-runtime/10-effects-and-agents.md)).

### File controls

For file controls, pass `fileSession(base, token, space, instance, takesNames)`
as the renderer's `files` option. The base URL comes from the authenticated
deployment. `token` is a function that returns the hex token of the current
session's welcome, and each request calls it. `takesNames` returns whether the
offers in that welcome include `computed-files`. A `cf-file` picker uploads the
selection in order. One `cf-files` gesture carries the admitted entries and
their receipts. The control shows progress and each refusal locally. A fully
refused selection produces no gesture.

The picker also draws a field for the web address of a picture. `bindPicker`
sets the picker's `addPicture` property, and the field passes the address to it.
The session then has the server download and store the picture, and the renderer
sends the same `cf-files` gesture. The address is in no attribute or DOM event,
so a pattern cannot supply it or read it. Without `files`, the picker has no
such field.

A `BlobSource` hole targets `src` on `img`, `audio`, `video`, or a `cf-file`
download button. The host asks for the current field by instance, view, list row
and column. It also names the file if the server offers `computed-files`,
because the server does not know a view that the page computes. The session
token travels in the authorization header. The renderer revokes the element's
object URL when the value changes or the element is removed.

### Editing and component bindings

For a `cf-submit` from `cf-input` (Enter) or `cf-textarea` (Ctrl/Cmd+Enter), the
standard component bindings read `detail.value` from the live editor. This
includes an empty string when the user clears the editor. A submit handler works
without a `value` binding or an `oncf-input` handler, even when the component
buffers changes.

During IME composition the renderer suppresses editing and submit events,
including `cf-submit`, `keydown`, `keypress`, `cf-keydown`, and `cf-keypress`.
It keeps the latest core value write for each composing control's destination
and applies it on `compositionend`. A value from the server also waits while the
server has yet to answer an edit of the same text control, because it can be
older than the text that the control shows. The optional `onDeferredIssue`
callback receives sink violations from these deferred writes.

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

### Rendering values

Text writes use `textContent`. URL writes accept HTTP, HTTPS, mailto, and
explicit relative paths or fragments, including the empty string. Style writes
accept checked CSS declarations and individual properties from the same safe
subset. That subset includes font stacks, grid and flex layout, bounded stacking
order, arithmetic with `calc()`, and references without a fallback to declared
inline custom properties and to the variables that `cf-theme` publishes. A theme
variable is accepted by name, so `cf-theme` ignores any entry of a theme that is
not self-contained. A refused declaration removes the whole attribute, and the
issue names it in `declaration`. For a hole, which can carry row data, the issue
names at most a supported property. The Rust JSX compiler accepts literal style
attributes. For a state-dependent style, use a conditional view with a literal
on each branch. The renderer also accepts a verified `Style` hole.

SVG templates accept only shapes, with the geometry, paint and accessibility
attributes listed in `src/render/svg.ts`. An `Attribute` hole can fill each
listed attribute except `role`. A refused value removes that attribute, and the
issue names it in `declaration`. Links opening a new tab force
`rel="noopener noreferrer"`. The `cf-markdown` display renders headings,
emphasis, code, lists, quotes and HTTP(S) links through DOM constructors. Raw
HTML remains text. The display wrappers `cf-theme`, `cf-screen`, `cf-card`,
`cf-badge`, `cf-avatar`, `cf-profile-badge`, `cf-text` and `cf-heading` provide
default styling and slots, and `cf-separator` draws a styled divider. `cf-tones`
plays the frequencies in `notes` on a press. The listener can mute the page at
any tone control. The controls send no event to the pattern. `cf-progress` draws
its `value` out of `max` as a bar, or a moving bar while `indeterminate`, and
`cf-hover-reveal` shows the controls in its `actions` slot while the pointer or
the focus is on it, always while `revealed`, and always on a device that cannot
hover. `cf-chip` sends `cf-click` and `cf-remove` and `cf-list-item` sends
`cf-click` without data a compiled handler reads, and a list item sends its
`expanded` state with `cf-expand`. A compiled `cf-keybind` matches shortcuts
that bubble to its parent. It ignores text entry even when `ignoreEditable` is
false, events inside dialogs, and shortcuts while a modal dialog is open.
`cf-collapsible` sends `open` with `cf-toggle`, and a resizable panel group lays
out the panels and handles that joined it before it connected. The renderer's
vocabulary is independent of the elements accepted by the native compiler.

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
deno task --cwd runtime/client test
deno test -A runtime/client/integration/serve.test.ts
deno test -A runtime/client/integration/files.browser.test.ts
deno check runtime/client/src/mod.ts runtime/client/test/*.test.ts
```
