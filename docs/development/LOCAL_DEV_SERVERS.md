# Local development server

From the checkout root, run `bin/cf dev`. Open the URL it prints
(default <http://127.0.0.1:8090/>) and choose `~/.cf/dev.key` to sign in.
The Rust server serves the browser assets and the session endpoint together.
Press Ctrl-C to stop it. A restart reuses the deployment in `.cf/dev`.

- If the port is occupied, pass `--port PORT`.
- For a separate deployment, use `--dir DIR` and `--key FILE`.
- To rebuild the shell, run `deno task row-assets` and restart the server.
- For a delegated harness session, use `bin/cf dev --agent` and follow
  [Using cf](cf.md#start-a-local-deployment).
- To check a linked device, action and reload in Chrome, run
  `deno task integration shell row-shell-browser`. The test brings up
  its own server.

## Share a local server over Tailscale

`bin/cf dev` listens on the loopback address and refuses a session opened under
any other name. To let people on your tailnet open it, name your machine's HTTPS
origin when you start the server:

```sh
CF_DEV_ORIGINS='["https://HOST.TAILNET.ts.net"]' bin/cf dev
```

In another terminal, run `tailscale serve --bg 8090` and share
`https://HOST.TAILNET.ts.net/`. `tailscale status --json` prints the machine's
name as `Self.DNSName`; leave out its trailing dot. Remove the route with
`tailscale serve --https=443 off`.

Each person signs in with their own key, so do not share `~/.cf/dev.key`. Give
them access to a space with `cf grant` or `cf invite`, as [Using cf](cf.md)
describes. The development policy lets any identity that reaches the server
create up to eight spaces. Use `tailscale serve`, which only your tailnet can
reach, rather than `tailscale funnel`, which publishes to the internet.

## Browser tests

See [Testing](TESTING.md#browser-tests-in-agent-sandboxes) before starting a
browser test from an agent sandbox.
