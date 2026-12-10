# Compiled row browser

Open the URL printed by the [compiled row server](../core/README.md). Lunch Poll
opens by default. The workspace navigation links to FabriChat, Home, and Topics.
Browser storage isolates local sessions, so use a new browser profile to try
another identity.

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

## Templates and Topics search

The four workloads use the native template bundle in `src/render/`. It defines
fixed elements, typed display bindings, conditional regions, keyed rows and verb
bindings. The host updates existing elements when subscribed rows change. A
browser smoke checks focus across ranking changes, text composition and reset,
and private scope boundaries. This bundle is the native DOM adapter for the
installed projections. Compiler-emitted JSX templates and existing `cf-*`
component bindings are separate milestone work.

A fresh profile can open `?role=reader` for a read-only session. Readers can
view chat threads and navigate rooms available to the session. Topics search is
available to both roles. It queries the server's public title and body index and
treats the last term as a prefix. The board and each search result have separate
selections, and Clear search returns to the board.

`test/first-screen-probe.cjs` records JavaScript response bodies and encoded
bytes from Chromium's network events for each workload in a cold profile. It
reports a diagnostic first authoritative layout. The shipped prototype still
opens the session and then subscribes, and its Wasm worker starts on the first
predictable gesture. Those observations do not establish the single-response
first screen or the Wasm start and JavaScript byte gates.
