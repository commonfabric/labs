# Compiled-row server

`commonfabric-row-server` serves a single space or a pool of spaces. It delivers
the configured browser assets and verified compiled plans over HTTP and carries
CRAB v1 messages over an authenticated WebSocket. The
[server host specification] describes the transport and scheduling contracts.

Run from `runtime/core` with a JSON configuration file.

```sh
cargo run -p commonfabric-core-server -- path/to/server.json
```

| Setting      | Value                                                                                                                                                                           |
| ------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `listen`     | Socket address. Defaults to `127.0.0.1:8090`. Terminate TLS at the proxy in a remote deployment.                                                                                |
| `database`   | SQLite path for the space. Put it outside the public asset directory. Keep the adjacent `.ingress` journal with the database.                                                   |
| `static_dir` | Public directory containing `index.html`, the row-client bundle, and any assets it loads, including WebAssembly. The browser entry point chooses its space, instance, and view. |
| `space`      | Canonical ML-DSA-65 space DID or its 32-byte digest in lowercase hex.                                                                                                           |
| `server`     | Canonical ML-DSA-65 `did:peer:3z…` the client expects to reach. An ephemeral server identity is available when development signing is enabled.                                  |
| `principals` | Array of authorized ML-DSA-65 `did:peer:3z…` identifiers. Defaults to an empty array. Supply at least one principal for a remote deployment.                                    |
| `plans`      | Array of compiled plan paths. Include the named imports of each plan. Defaults to an empty array.                                                                               |
| `limits`     | Optional overrides for [`Limits`](src/queue.rs).                                                                                                                                |

The optional `libraries` array lists paths to additional providers. The server
verifies imports by content hash before installing their parent. A linked child
that shares its parent's lineage takes its inputs from the application, even
when listed in `libraries`. An explicitly registered library with a separate
lineage can own independent state. Only roots appear in the bootstrap response.
A reference application requires a unique provider for the declared interface.

## Initial state

The optional `bootstrap` object supplies data for the installed plan. Each
`inputs` entry gives an input, relation and field ID in that order. In `rows`,
each entry selects one relation and supplies values keyed by numeric field ID.
The verified plan defines the types and defaults. For example, a plan with an
integer column 5 in relation 12 and a record in column 6 can use this setup.

```json
{
  "bootstrap": {
    "inputs": [[2, 12, 5]],
    "rows": [
      { "relation": 12, "fields": { "5": 3, "6": { "71": "Open" } } }
    ]
  }
}
```

A value such as `{"row":12}` references another seed row. Per-user relations get
one row per authorized principal. Set `each_principal` to true for the same
behavior in a shared collection, or set `subject` to an authorized DID for a
single shared row. Use `{"context":"principal"}` for a principal value and
`{"context":"subject"}` for its DID as a string. The installer can attest that
specified columns represent that principal by listing their IDs in `attest`. The
writer inserts only missing rows. Session state uses plan defaults.

A `members` entry keyed by input ID supplies a durable `collection` (an array of
32 bytes) and an `order` column ID from the required interface. The evaluator
reads occurrences and their projected fields at the parent query's snapshot.

## Pooled spaces

For pooled service, supply `plans_dir` and a `spaces` array in place of the
single database, space and plan paths. Each registration gives a `space_id`,
`sqlite_path`, root `plan_hash` and optional `libraries` array of provider
hashes. Use the same space ID format as for `space`. Use lowercase hex for plan
hashes and store each plan as `<hash>.plan`. If the root file is absent, the
server reads the native compiler's `manifest.json` in `plans_dir`. The manifest
root must match `plan_hash`. Its plan filenames must be local to that directory.
The catalog follows hash imports recursively. A registration can also specify a
`deadline` with `rule_id`, `installer` and `due_ms` for the initial scheduled
wake.

Keep the adjacent `.directory` and `.ingress` files with each database. The
directory records the path, space ID, generation, open mark and current
schedule. On restart the pool loads persisted deadlines and recovers marked
spaces before serving requests. Parking publishes the next deadline and clears
the mark in one atomic replacement.

`GET /api/bootstrap` returns `spaceId`, installed `instances` with `instanceId`,
`planHash` and `rootViewId`, and the development signer list `viewers`. The
server uses the templated `[UI]` export or the unique top-level template.
Bootstrap omits a plan without an unambiguous entry view. The
[row client](../../row-client/README.md) includes a standalone build and a
two-session Chrome test.

Paths are relative to the process working directory. `GET /plans/{hash}.plan`
returns the supplied plan file by executable hash. `GET /health` reports the
space identifier, availability, and installed plan hashes. Treat the asset
directory and plan files as public.

## Opening a browser session

Open `/ws` with the `cf-row-v1` subprotocol. The server's first WebSocket
message is a JSON text frame with `server` and `nonce`. Check `server` against
the expected ML-DSA-65 DID. Sign the concatenation of the ASCII domain
`commonfabric-row-session/v1` followed by a NUL byte, the server's 32-byte DID
digest, and the 32-byte nonce decoded from hex. Use the signer's full canonical
DID as the ML-DSA-65 context.

Send the proof in a text frame on that WebSocket. Include the full signer DID
and the lowercase hex encoding of the 1,952-byte public key followed by the
3,309-byte signature.

```text
cf-auth.<nonce hex>.<signer DID>.<principal proof hex>
```

Send binary application messages after the proof. The server verifies the proof
against the challenge it issued on that connection and assigns the verified
principal to every request. Reconnect with a fresh exchange and the last
confirmed subscription positions.

A refused subscription receives a CRAB refusal with its subscription and request
IDs. The connection remains available for another request. Server diagnostics
identify the phase, step, plan hash prefix, view when known, and error category.
Row values and event arguments stay out of these diagnostics.

For local tabs, pass `--dev-principals COUNT` before the configuration file. The
server generates that many ephemeral ML-DSA-65 keypairs and requires a loopback
listen address. After receiving the WebSocket challenge, each tab can send it as
the JSON body of a same-origin `POST /auth/dev/{index}`, with an index starting
at zero. Send the returned `proof` over the same WebSocket for signature
verification. `POST /dev/sign` uses the same challenge and signer as
`POST /auth/dev/0`.

### Development behind a loopback proxy

For Tailscale Serve, keep the listener on `127.0.0.1:8090` and substitute the
machine's full tailnet name for `example.ts.net`. Run the commands in separate
terminals.

```sh
cargo run -p commonfabric-core-server -- --dev-principals 1 \
  --dev-origin https://example.ts.net:8090 path/to/server.json
tailscale serve --bg --https=8090 http://127.0.0.1:8090
```

Each `--dev-origin ORIGIN` adds to the optional `dev_origins` array in
`server.json` (default `[]`). Both server modes require an exact HTTP or HTTPS
origin with a host and optional port. Wildcards, credentials, paths (including a
trailing slash), queries, and fragments fail startup.

Development signing and WebSocket upgrades require a loopback peer. The usual
local HTTP origin must match the listener or `localhost` and its port. For an
added origin, `Origin` must match byte for byte. If present, `Host` must match
that origin's authority or either local address. Limit proxy access to trusted
users. Anyone who can reach the proxy can request development signatures by
sending matching headers.

## Connecting an execution core

The binary runs `ExecSpaceCore` with browser bindings. It installs `PlanAssets`
under the single writer, resolves handler state from the current overlay, and
checks each recipient's image or delta before delivery. The browser binding
selects one root per lineage. The wire protocol identifies that executable by
its canonical hash. The store persists a separate owner for the lineage, so a
compatible executable upgrade reuses its singleton rows. Installation checks the
stored relation layouts, scopes, and state bindings before writing any plan. A
server embedding the crate can provide other `Bindings` for a verified plan with
a different argument or projection format.

A browser event addresses the durable `instanceId` from bootstrap and names the
`planHash` that supplied its handler. The instance ID survives a plan upgrade.
The server refuses a fresh event without a version. A version mismatch returns
`plan-changed` without running the handler. The client can subscribe again to
the same instance to receive the current executable.

Before evaluating any function, the server checks that the handler is bound or
exported. Unknown and internal handlers receive the same refusal. Calls from
another pattern resolve through the exported interface. A view refresh uses the
maximum ID and omits the argument record. Even a void handler at that ID carries
an encoded empty record.

Admission resolves an authenticated event's retry key and assigns fresh ingress
IDs before enqueueing. The space worker owns the SQLite writer and reserves
blocks of IDs durably. Admission looks up retries through a read-only connection
and returns `busy` for fresh events while it waits for a new block. A committed
retry receives its durable outcome even while the queue is full. An in-flight
retry can wait for the original commit within the queue's bounds.

The execution adapter supplies the sequencer arguments and fuel budget at
admission. The worker batches events in admission order, using the sequencer
input sizes and both configured byte bounds, the event cap, and the aggregate
fuel cap. A view operation forms a boundary so it observes preceding durable
turns. After a durable commit the worker combines each viewer's deltas and the
outcomes for their own session into a sequenced frame. A slow reader reconnects
and resumes from its confirmed positions.

The default rate is 100 events per principal and instance per second. Requests
above that rate receive `busy` with a retry interval. A dependent event on the
same connection receives `busy` until its prerequisite is admitted on retry. On
shutdown the worker stops admission, drains queued work, and parks the store.
HTTP connections have up to two seconds to finish their responses after shutdown
begins.

[server host specification]: ../../../docs/specs/compiled-row-runtime/11-server-host.md
