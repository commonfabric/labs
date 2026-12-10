# Compiled row browser

Open the URL printed by the [compiled row server](../core/README.md). Lunch Poll
opens by default. The workspace navigation links to FabriChat, Home, and Topics.
Browser storage isolates local sessions, so use a new browser profile to try
another identity.

The browser evaluates Lunch Poll events in the Rust Wasm worker when the server
supplies prediction input. The current view marks its source with
`#content[data-view-source]` and counts successful Wasm evaluations in
`data-wasm-evaluations`. Server reads reconcile local predictions and refresh
other browsers. After an interrupted write, Retry sends the original event ID
and payload.

## Browser smoke

Start the row server with a new disposable SQLite path and port 17367. Use a
recent Node.js and install Playwright in any directory outside this repository.
Set `ROW_PLAYWRIGHT_MODULE` to its installed package directory and `CHROME_PATH`
to a local Chrome binary if needed.

```sh
ROW_SMOKE_PORT=17367 ROW_PLAYWRIGHT_MODULE=/path/to/node_modules/playwright \
  node runtime/row-client/test/smoke.cjs
```

The smoke opens three isolated browser contexts and writes fixture data. It
holds one Lunch Poll request to observe a real prediction, retries a committed
vote after a simulated disconnect, checks General conversation and replies,
verifies private room authorization, and files linked topics. Set
`ROW_SMOKE_ARTIFACTS` to save screenshots in an external directory.
