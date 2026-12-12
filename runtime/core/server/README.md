# Compiled-row server

`commonfabric-row-server` serves one space. It delivers the configured browser
assets and verified compiled plans over HTTP and carries CRAB v1 messages over
an authenticated WebSocket. The [server host specification] describes the
transport and scheduling contracts.

Run from `runtime/core` with a JSON configuration file.

```sh
cargo run -p commonfabric-core-server -- path/to/server.json
```

| Setting      | Value                                                                                                                                                                           |
| ------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `listen`     | Socket address. Defaults to `127.0.0.1:8090`. Terminate TLS at the proxy in a remote deployment.                                                                                |
| `database`   | SQLite path for the space. Put it outside the public asset directory. Keep the adjacent `.ingress` journal with the database.                                                   |
| `static_dir` | Public directory containing `index.html`, the row-client bundle, and any assets it loads, including WebAssembly. The browser entry point chooses its space, instance, and view. |
| `space`      | Space identifier in lowercase hex.                                                                                                                                              |
| `server`     | Canonical Ed25519 `did:key` the client expects to reach. An ephemeral server identity is available when development signing is enabled.                                         |
| `principals` | Array of authorized Ed25519 `did:key` values. Defaults to an empty array. Supply at least one principal for a remote deployment.                                                |
| `plans`      | Array of compiled plan paths. Include the named imports of each plan. Defaults to an empty array.                                                                               |
| `limits`     | Optional overrides for [`Limits`](src/queue.rs).                                                                                                                                |

Paths are relative to the process working directory. `GET /plans/{hash}.plan`
returns the supplied plan file by executable hash. `GET /health` reports the
space identifier, availability, and installed plan hashes. Treat the asset
directory and plan files as public.

## Opening a browser session

Fetch `GET /auth/challenge` for a one-use nonce. Check the `server` in the
response against the expected Ed25519 DID. Sign the concatenation of the ASCII
domain `commonfabric-row-session/v1` followed by a NUL byte, the server's
32-byte Ed25519 public key, and the 32-byte nonce decoded from hex. Offer these
two subprotocol strings when opening `/ws`.

- `cf-row-v1`
- `cf-auth.<nonce hex>.<signer key token>.<signature hex>`

Use the signer's `did:key` suffix beginning with `z` as the key token. An
accepted upgrade selects `cf-row-v1`. The server binds the connection to the
verified key and assigns its principal to every request. Treat the proof
subprotocol as a credential in proxy logs. Reconnect with a fresh challenge and
the last confirmed subscription positions.

For local tabs, pass `--dev-principals COUNT` before the configuration file. The
server generates that many ephemeral Ed25519 keypairs and requires a loopback
listen address. Each tab can make a same-origin `POST /auth/dev/{index}`, with
an index starting at zero, and use the returned `proof` as its second
subprotocol. Each request produces a fresh, one-use signature through the same
verifier used for configured identities.

## Connecting an execution core

The standalone binary runs the asset and session host. Until it links an
execution core, subscriptions and events receive uniform refusals. Embed the
server crate with a `SpaceCore` that installs the configured `PlanAssets` when
the space opens, evaluates decoded requests, and provides per-session
deliveries.

Authenticated requests enter a bounded FIFO. The worker assigns ingress IDs and
resolves retry keys as it builds the admitted batch for the sequencer. Each turn
takes the queued events up to the wire byte and event caps. A view operation
forms a boundary so it observes preceding durable turns. The sequencer
separately bounds its serialized inputs. After a durable commit the worker
combines each viewer's deltas and the outcomes for their own session into a
sequenced frame. A slow reader reconnects and resumes from its confirmed
positions.

The default rate is 100 events per principal and instance per second, with up to
16 held for the next second. When the queue or rate fills, events receive a
retry interval. A dependent event on the same connection receives `busy` until
its prerequisite is admitted on retry. On shutdown the worker stops admission,
drains queued work, and parks the store.

[server host specification]: ../../../docs/specs/compiled-row-runtime/11-server-host.md
