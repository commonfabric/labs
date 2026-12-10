# Run the compiled row workloads

From the checkout root, start the Rust server with a persistent SQLite path. The
launcher uses the workspace's pinned Rust toolchain and builds both the native
executable and the browser WebAssembly module.

```sh
./runtime/core/server/run-local.sh ../run-10481/compiled/interactive.sqlite 17363
```

Open [Lunch Poll](http://127.0.0.1:17363/#lunch_poll). Enter a name, choose
**Join**, and select **Like**, **Neutral**, or **Rule out** beside an option.
Selecting the same mark again clears it. Scores and the order update in other
open browsers. Use a separate browser profile to try a second voter.

- **FabriChat** opens General. Send a message and reply to a root message.
- **Home** lets you edit your profile or create a personal room. Open it to
  switch to that room's conversation.
- **Topics** lets you file a numbered topic and reference another topic from one
  you authored. The board shows the reverse link.

The server listens on loopback. Local browser profiles receive writer sessions.
The port-specific cookie identifies the actor, including after a process
restart. Restart on the same port with the same database to reopen the data.
Each space records its plan digest. If you change its plan, use a different
trial database or implement a migration for that space.

The server compiles the four hand-authored plans on startup. It passes events to
the shared Rust evaluator and commits the resulting patches and replay receipt
in a single SQLite transaction. Lunch Poll also installs the plan in a browser
worker. That worker can predict a vote from the local public rows. Other views
refresh from the server following a change notice. The local session model,
synthetic data and per-workload scope are described in the
[fixture notes](../workloads/README.md).

To check the built server against a fresh database, run this from the checkout
root. The test starts and stops its own listeners.

```sh
python3 runtime/core/server/tests/http_acceptance.py
```

The [browser test](../../row-client/README.md) drives all four workloads from
three independent browser sessions.
