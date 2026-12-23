# Browser shell

Start at `src/entry.ts` and `src/start.ts`. Use the row client for subscriptions
and commands. Keep shared browser logic in `runtime/lib-shell/src/` and device
linking in `src/lib/device-link.ts`. Register controls after checking the first
screen.

Run `deno task shell-assets` at the repository root and
`deno test -A --frozen runtime/shell/test/shell-browser.test.ts` for the live
browser round trip. Use `bin/cf dev` for local development.
