# Browser shell

Run `bin/cf dev` from the repository root to serve the application.
`deno task row-assets` builds the assets for the server. The entry point in
[src/row/entry.ts](src/row/entry.ts) starts the row shell. The
[browser test](test/row-shell-browser.test.ts) exercises device linking, an
action and a reload against a local server.
