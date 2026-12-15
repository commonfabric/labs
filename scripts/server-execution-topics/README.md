# Server-execution topics verification probes

These tools support the
[campaign ledger](../../docs/plans/server-execution-topics-campaign.md). They
run against synthetic local stores and retain evidence outside temporary
scratch. A successful mechanism probe is not a latency result or completion of
an implementation gate.

## Capture a mechanism

Run from the repository root with its pinned Deno version. The artifact
directory must be new; its parent must already exist.

```sh
deno run -A scripts/server-execution-topics/capture-probe.ts watch /absolute/new-watch-run 100 1000 10000
deno run -A scripts/server-execution-topics/capture-probe.ts serving /absolute/new-serving-run
deno run -A scripts/server-execution-topics/capture-probe.ts event-visibility /absolute/new-event-run
deno run -A scripts/server-execution-topics/capture-probe.ts sidecar /absolute/new-sidecar-run
```

Each capture saves the exact runtime head, tracked worktree patch, script
snapshots and SHA-256 hashes, command, Deno version, flags, machine information,
load observations, raw stdout/stderr, and result hashes. It preserves failed
captures and exits unsuccessfully when the probe fails. Restore the recorded
runtime head and script snapshots to reproduce an older capture.

The retained index-demand ablation is JSON-encoded so its unified-diff context
spaces remain byte-exact without becoming trailing whitespace in repository
source. Decode its `patch` field before applying it; the adjacent `sha256` field
hashes those decoded bytes. The raw patch is also retained in the campaign's
durable artifact directory.

| Probe              | What it establishes                                                                                       | What it does not establish                                                       |
| ------------------ | --------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------- |
| `watch`            | Iterator work on real session add, refresh, and replacement; exact session/interest cardinalities         | Allocation bytes, CPU attribution, complete traversal cost, or latency           |
| `serving`          | Plain-root terminal sync calls, re-confirmation after demand departure, grace coalescing and input bypass | Cold browser latency, creation races, or multi-user fairness                     |
| `event-visibility` | Admitted entries can remain absent after covered sync and become visible on real frame application        | Handler consequences, watermark coverage, or avoided backstop duration           |
| `sidecar`          | Repeated resolution/compilation across distinct slots, same-slot reuse, and destination source closure    | Fresh-runtime compiled reload or closure persistence through a real serving wave |

The watch counter is active across an asynchronous phase window. Ancillary
client delivery can enter from an earlier operation or spill into the next
window. Treat those rows as observed work, not an operation's causal frame
count. The named server add/refresh loops support the whole-session scaling
claims. Loaded-address iteration and its nested map iteration overlap; do not
sum them as separate costs.

Watch setup and mutation phases print their names to stderr before awaiting
their completion. These in-process manual-fan-out waits have no persistent timer
or socket keeping an unresolved promise alive: Deno reports an unresolved
top-level await and exits unsuccessfully once the event loop drains. The capture
wrapper records that exit and stderr in its failed manifest. The final phase
name identifies the stalled operation without adding a timing limit.

The serving probe holds the existing grace callback and preserves other timers.
It rejects causal observations containing an input-wait timer wake, a deadline
callback firing, or a deadline-exhausted cycle. It identifies the deadline by
its SpaceServer caller and callback result token, and requires observing a
deadline arm so source drift cannot silently disable that discriminator. This
instrumentation belongs in a dedicated process, not alongside unrelated work in
the same JavaScript runtime.
