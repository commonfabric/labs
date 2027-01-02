# Row-client conformance (C.18, VERIFY-18)

Run from the repository root. The offline checks need Deno and the locked
dependencies. The live run also needs Cargo, rustc, the locked crates and the
`sqlite3` command.

```sh
deno run --frozen runtime/client/conformance/runner.ts --offline
deno run -A --frozen runtime/client/conformance/runner.ts
deno run -A --frozen runtime/client/conformance/runner.ts --json
deno test -A --frozen runtime/client/conformance/vectors.test.ts
deno test -A --frozen runtime/client/conformance/conformance.test.ts
```

The default run includes the offline checks. JSON on stdout contains `rows` with
a name in `row`, a `status` of `pass`, `fail` or `pending`, and optional `count`
and `detail`. Any failed or pending row sets exit status 1. The live matrix has
12 contracts. The two surface adapter results also appear individually.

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

The `surface/cf` adapter runs the native `cf` commands for `describe`, `read`,
`call` and `outcome`. To check redelivery, a separate row client resolves the
root on its session and resends the event from the command's journal. This
checks the server's handling of duplicates. It does not exercise the standalone
`cf replay` command.

- Signed discovery and session opening include explicit refusals for a damaged
  signature and a signature for another authority.
- Resolution compares an absent ID with a private home instance that only its
  owner can resolve. An empty projection establishes demand for a plan-free
  description. A window request after a one-shot read must be refused.
- A follower checks incremental values. Calls check receipts and redelivery.
  After a disconnect, a separate follower witnesses the commit before a fresh
  session queries the outcome. The other writer sees `not-recorded`.
- One restart preserves the store. A second simulates a restore by raising the
  stopped fixture's generation in SQLite. The driver must receive a fresh
  baseline and be able to release and reuse the same subscription ID.
- A signed genesis creates a directory space. The owner resolves, describes and
  opens its root. A second space tests refusal before an invitation and
  membership after a reviewed invitation and named redemption.
- The native
  [directory socket test](../../core/server/tests/space_admin_wire.rs) supplies
  the operator revocation provider. It exercises represents and acts-for reads,
  refusal of reviewed actions and session closure on revocation. The adapter
  checks that the named test actually ran.

## Use another client

Import [mod.ts](mod.ts) from a Deno script. Implement [Surface](matrix.ts) using
the [RowDriver and CLI adapters](conformance.test.ts) as examples. Each adapter
opens a signed session, reads a window, calls `add` with the supplied integer
and stable action ID, and returns the wire event ID and reference or handle. The
next window must have the integer. An independent driver checks the delta and
receipt. Replaying the action must preserve both the result and the window.

```ts
import { runMatrix, withDeployment } from "./mod.ts";
import { adapter } from "./my-client.ts";

const rows = await withDeployment((d) => runMatrix(d, [adapter]));
console.log(JSON.stringify({ rows }));
if (rows.some((row) => row.status !== "pass")) Deno.exitCode = 1;
```

For a separate test deployment, pass a `Deployment` directly to `runMatrix`. It
must provide the same fresh fixture, two writers, a private target, restart
controls, a creation directory and a delegation adapter. The suite writes rows
and restarts the server. Use disposable data. The optional third argument
replaces the driver for subscriptions, calls and recovery. The raw protocol
probes use the kit's signed transport.
