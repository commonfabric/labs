# Compiled row browser

Open the URL printed by the [compiled row server](../core/README.md). Lunch Poll
opens by default. The workspace navigation links to FabriChat, Home, and Topics.
Browser storage isolates local sessions, so use a new browser profile to try
another identity.

Open **Installed patterns** in the sidebar to find operator-installed patterns.
They also open directly with `?plan=<id>`. The generic view displays the
session's projected rows. Writers can submit actions using the arguments
declared by the installed descriptor. To pass a row identifier to an action,
copy its **Row ID** from the view. **Pattern source** opens the installed
authoring source. Installed views clear on disconnect and reload from the server
when the session reconnects.

An installed pattern can supply a verified authored template. The browser binds
it to the authorized projection and dispatches its declared actions through the
same session as the generated forms. Authored actions can carry the row key
directly from the rendered item.

The browser evaluates Lunch Poll events in the Rust Wasm worker when the server
supplies prediction input. The current view marks its source with
`#content[data-view-source]` and counts successful Wasm evaluations in
`data-wasm-evaluations`. Scoped server subscriptions send the current view on
connect and ordered deltas afterward. The browser applies each delta to an
authoritative subscription state and reconciles local predictions with server
updates. After an interrupted write, Retry sends the original event ID and
payload.

## Browser smoke

Start the row server with a new disposable SQLite path and port 17367. From the
repository root, install the pinned browser test dependencies, install Chromium,
and run the smoke.

```sh
npm ci --prefix runtime/row-client/test
runtime/row-client/test/node_modules/.bin/playwright install --only-shell chromium
ROW_SMOKE_PORT=17367 node runtime/row-client/test/smoke.cjs
```

The smoke opens three isolated browser contexts and writes fixture data. It
verifies a predicted vote rolls back on a real receipt conflict and that an
interrupted request can retry a committed vote. It also checks General
conversation and replies, confirms a private room keeps its title and messages
after reload, verifies outsider denial, and files linked topics. It also checks
that remote edits converge via deltas without full view requests and a reconnect
catches up from a fresh snapshot. Set `ROW_SMOKE_ARTIFACTS` to save screenshots
in an external directory. Set `CHROME_PATH` to use an existing Chrome binary.

With the separately compiled Checklist fixture installed on a disposable server,
run `node runtime/row-client/test/installed.cjs http://127.0.0.1:17367/`. It
checks the four built-in routes, finds Checklist through the catalog, and
exercises the add form and the keyed Done button from the compiled template. An
independent reader observes the updates and reloads the persisted result. For a
Checklist artifact without an authored template, add `--generic` to exercise the
generated forms.

## Templates and Topics search

All four workloads declare their screens in the same TSX sources that define
their durable behavior. The server returns the verified template descriptor in
`/api/first`. The browser uses scalar, conditional, keyed-list, and verb
bindings without loading the legacy layout bundle. The executable plan and its
stored identity are independent of the display descriptor.

FabriChat and Topics use the fixed, host-provided presentation adapters in
`src/render/presentation.js`. FabriChat uses the authorized room label and local
thread selection, and mounts replies for the open thread. Topics uses local
selection and its existing authenticated public search and older-topic detail
endpoints. These capabilities are limited to the corresponding built-in catalog
entries. Installed templates can bind their verified projections and verbs. The
adapter verifier bounds template nesting. A large open FabriChat thread still
shows its full authorized reply list. Existing `cf-*` component bindings remain
separate milestone work.

A fresh profile can open `?role=reader` for a read-only session. Readers can
view chat threads and navigate rooms available to the session. Topics search is
available to both roles. It queries the server's public title and body index and
treats the last term as a prefix. Starting or clearing a search clears the
selected topic, and Clear search returns to the board.

`test/first-screen-probe.cjs` records JavaScript response bodies and encoded
bytes from Chromium's network events for each workload in a cold profile. It
asserts one authenticated `/api/first` response before the first authoritative
layout of each workload. That response establishes or finds the session,
includes the authorized view and any prediction input, and includes a personal
room's title when allowed. Scoped updates begin after the first render. A
browser that loses the stream marks a retained public screen stale and disables
submission until a fresh authoritative snapshot arrives. Private screens clear
while disconnected. Drafts are held in the current tab.

The Wasm worker starts on the first predictable gesture. The probe reports
browser-observed JavaScript bytes and the local layout endpoint. The approved
byte ceiling, first Wasm entry budget, and reference measurements remain
separate.

## Compiled Lunch Poll over the delay proxy

Build the row server in release mode and run the browser probe from the
repository root with the pinned Chromium installation.

```sh
node runtime/row-client/test/lunch-proxy-probe.cjs \
  runtime/core/target/release/commonfabric-row-server /path/to/results.json 300
```

The probe creates a disposable database and uses ten joined voters, ten options,
and three distinct browser processes. A local forwarding gateway preserves the
server's origin and routes each browser through the M0 TCP relay. The probe
checks every subscriber's authoritative winner, tally, revision, and own
selection after each cast, recast, and untimed reset. The results distinguish
local predicted feedback, visible server acknowledgement, the designated second
viewer, and the last of all three viewers. Smaller runs omit percentiles
according to the sample requirements.

This is a loopback diagnostic of the compiled host. It exercises the local
session authority and requested SQLite sync configuration. The raw results keep
reference stable-media qualification, production CFC parity, a history sweep and
a matched current-runtime control outside the run.
