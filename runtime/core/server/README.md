# Compiled-row server

`commonfabric-row-server` serves a directory of spaces. A signed `create`
publishes each space. Its durable member relation determines access. A principal
can open a session before joining any space.

## Start a directory

Run from `runtime/core`. Create an empty public asset directory and a private
data directory. Provision a private file containing exactly 32 raw bytes for the
deployment's ML-DSA-65 signing seed. Keep the same seed across restarts. The
process refuses to listen without it.

Save this configuration as `server.json`.

```json
{
  "listen": "127.0.0.1:8090",
  "static_dir": "public",
  "data_dir": "data"
}
```

Save the creation policy as `data/creation.json`. An empty map disables new
space creation while allowing sessions, invitations and existing grants.

```json
{
  "creators": {},
  "invitation_lifetime_ms": 60000
}
```

To allow creation, add a creator's canonical ML-DSA-65 DID as a key in
`creators` and set its value to the maximum number of spaces that creator may
hold. The optional booleans `sender_role` and `invitation_by_secret` default to
false. Set `invitation_lifetime_ms` to a positive bound to issue time-limited
invitations.

```sh
CF_ROW_SIGNING_SEED_FILE=/private/row/deployment.seed \
  cargo run --locked -p commonfabric-core-server -- server.json
```

The server resolves relative paths from its working directory. Keep the seed,
configuration and data outside the public asset tree. Keep the entire
`data/spaces` subtree together when moving a stopped deployment.

## Signed space storage

Under `data/spaces`, the first two bytes of a space ID select two levels of
directories. For an ID starting with `abcd`, the registration lives at
`records/ab/cd/<id>`, the database at `data/ab/cd/<id>/space.sqlite`, and the
restore journal at `restore/ab/cd/<id>`. Each leaf uses the full 64-character
lowercase hexadecimal ID. Readers also accept flat entries directly under each
tree. A deleted space keeps its registration tombstone.

Include `catalog.sqlite` and its SQLite sidecars in the stopped deployment
backup. A directory without a catalog requires a one-time scan to import
registrations and recover writers. Subsequent starts reconcile only marked
writers, interrupted creations and deletions, and pending effects. Disabling
connectors leaves pending effects marked for recovery. The catalog also holds
creator counts, revocations, one-shot wake deadlines and follow subscriptions.
Deleting the catalog loses schedules and subscriptions.

`Directory::reschedule` sets or cancels a wake. The parking thread waits for the
earliest deadline and opens the due writer. `Directory::replace_follows` updates
the subscriptions of one space together. `follows` and `followers` query them in
either direction without opening space databases.

## Server settings

The configuration rejects unknown fields.

| Field         | Meaning                                                                                                                                              |
| ------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------- |
| `static_dir`  | Required public asset directory.                                                                                                                     |
| `data_dir`    | Required private directory containing `creation.json`.                                                                                               |
| `listen`      | Socket address, defaulting to `127.0.0.1:8090`. Port zero selects an available port.                                                                 |
| `server`      | Optional deployment DID. Startup checks it against the signing seed.                                                                                 |
| `features`    | Arrays named `offers` and `requires`, each defaulting to `["base"]` when the object is omitted. Require `base` and offer every required feature.     |
| `compile`     | [Compiler worker, queue and resource limits](src/compile.rs). The command-line override is `--compile-mode isolated` or `--compile-mode in-process`. |
| `dev_origins` | Exact additional HTTP or HTTPS origins for a loopback listener. Repeat `--dev-origin ORIGIN` to add entries on the command line.                     |

On Unix, send the process SIGHUP to reload the feature lists from the same file.
Sessions that no longer satisfy the requirements receive a closing message.
Other settings take effect at startup.

For a reverse proxy, terminate TLS at the proxy and set `CF_ROW_AUTHORITY` to
the authority used in the signed exchange. For a loopback development proxy an
exact origin such as `https://example.ts.net:8090` can be supplied with
`--dev-origin`. Omit paths, trailing slashes, credentials and wildcards.

## Open a session

1. Fetch the signed description at `/.well-known/cf-server`. Check the
   deployment identity and authority. The liveness endpoint `/health` returns
   only `{"status":"ready"}`.
2. Upgrade `/ws` with the `cf-row-v1` WebSocket subprotocol. Read the binary
   CRAB `challenge` and sign the module 17 opening statement for that nonce,
   deployment and authority.
3. Send `open` with the signing key, proof, feature lists, client kind and any
   delegation chain or narrower scope. Check the server proof in `welcome`. Use
   a fresh challenge on reconnect. The compiler socket at `/api/compile` also
   requires the handshake.
4. Use signed `create` for genesis, `save` to install source and
   `~space/instantiate` to make an instance. To designate the root, reserve its
   lineage in genesis and instantiate that lineage with `root` set to true. An
   invited principal can redeem through `~space`. The server checks membership
   and scope for subsequent requests.

For browser boot, a live unrestricted reader can send its session token as
`Authorization: Bearer <hex token>` to
`/spaces/<hex space digest>/api/bootstrap` for that space's visible root. The
client receives verified plan bytes through its subscription. Public assets,
discovery and health provide no space index or executable download.

See
[Connection and compatibility](../../../docs/specs/compiled-row-runtime/17-connection-and-compatibility.md)
for the signature inputs and
[Spaces and membership](../../../docs/specs/compiled-row-runtime/21-spaces-and-membership.md)
for the administration verbs.
