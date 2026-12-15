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

See [Testing](TESTING.md#browser-tests-in-agent-sandboxes) before starting a
browser test from an agent sandbox.
