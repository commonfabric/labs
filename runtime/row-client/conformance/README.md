# Row-client conformance (C.18, VERIFY-18)

Run from the repository root. The offline checks need Deno and the locked
dependencies. The live run also needs Cargo, rustc, the locked crates and the
`sqlite3` command.

```sh
deno run --frozen runtime/row-client/conformance/runner.ts --offline
deno run -A --frozen runtime/row-client/conformance/runner.ts
deno run -A --frozen runtime/row-client/conformance/runner.ts --json
deno test -A --frozen runtime/row-client/conformance/conformance.test.ts
```

The default run includes the offline checks. JSON on stdout contains `rows` with
a name in `row`, a `status` of `pass`, `fail` or `pending`, and optional `count`
and `detail`. A failure sets exit status 1. Space creation, invitation and
redemption, and live delegation remain pending until the test server exposes
those operations. Pending rows do not count as passes.

[The vector checks](vectors.ts) import the original
[messages](../../core/abi/vectors/messages.json),
[addresses](../../core/abi/vectors/addresses.json),
[delegations](../../core/identity/tests/vectors/delegations.json) and
[identity proofs](../../core/identity/tests/vectors/hybrid-identity.json). The
message count includes two row deliveries decoded against one interface.

## Live deployment

The kit builds `commonfabric-row-server` and the
[add fixture](../../core/server/tests/driver.rs). It creates temporary signers
and stores, listens on loopback ports chosen by the OS, and stops the processes
and removes the data on exit.

- Signed discovery and session opening include explicit refusals for a damaged
  signature and a signature for another authority.
- Resolution compares an absent ID with a private home instance that only its
  owner can resolve. An empty projection establishes demand for a plan-free
  description. A window request after a one-shot read must be refused.
- A follower checks incremental values. Calls check receipts and redelivery.
  After a disconnect, a separate follower witnesses the commit before a fresh
  session queries the outcome. The other writer sees `not-recorded`.
- One restart preserves the store. A second simulates a restore by raising the
  stopped fixture's generation in SQLite. The kit discards the old subscription
  and checks a new baseline on a fresh ID. The report flags a refusal if the
  driver retries on the occupied ID.

## Use another client

Import [mod.ts](mod.ts) from a Deno script. Implement [Surface](matrix.ts) using
the [RowDriver, harness and CLI adapters](conformance.test.ts) as examples. Each
adapter opens a signed session, reads a one-row window, calls `add` with the
supplied integer and stable action ID, and returns the wire event ID and
reference or handle. An independent driver checks the delta and receipt.
Replaying the action must preserve both the result and the read position.

```ts
import { runMatrix, withDeployment } from "./mod.ts";
import { adapter } from "./my-client.ts";

const rows = await withDeployment((d) => runMatrix(d, [adapter]));
console.log(JSON.stringify({ rows }));
if (rows.some((row) => row.status === "fail")) Deno.exitCode = 1;
```

For a separate test deployment, pass a `Deployment` directly to `runMatrix`. It
must provide the same fresh fixture, two writers, a private target and restart
controls. The suite writes rows and restarts the server. Use disposable data.
The optional third argument replaces the driver for subscriptions, calls and
recovery. The raw protocol probes use the kit's signed transport.
