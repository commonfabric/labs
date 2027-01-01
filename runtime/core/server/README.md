# Compiled-row server

`cf serve` serves a directory of spaces. A signed `create` publishes each space.
Its durable member relation determines access. A principal can open a session
before joining any space.

## Start a directory

From the repository root, build a standalone binary with the browser files
embedded. Deno is a build dependency only.

```sh
deno task row-assets
(cd runtime/core && cargo build --locked --release -p commonfabric-core-cf --features embed-assets)
export PATH="$PWD/runtime/core/target/release:$PATH"
cf keygen owner.key
cf init deployment --creator-key owner.key
cf serve deployment
```

The default address is <http://127.0.0.1:8090/>. In another terminal with the
binary on `PATH`, install Home on a signed session.

```sh
cf --server ws://127.0.0.1:8090 --key owner.key home setup patterns/system/home/main.tsx
```

Open the address and select `owner.key` to sign in. The server never creates a
personal space, root instance or signing seed. For the local development
workflow, including `bin/cf dev --agent`, see
[Using cf](../../../docs/development/cf.md).

`cf init DIR` writes `deployment.seed` (32 random bytes, mode 0600),
`server.json` and `data/creation.json`. Repeating it preserves the deployment.
Keep the seed private and stable across restarts. Operators can mount the seed
as a secret and set `CF_SIGNING_SEED_FILE`. Startup requires it.

At startup the deployment uses its key to publish the bundled system patterns
Home, Proposals and Profile with source for everyone. Its publication space has
the deployment DID and a separate creation allowance. A changed plan starts a
new release on the same lineage. The signed `/.well-known/cf-server` description
names the lineages, the publisher and the space in `system_patterns`. The
catalog can park between requests.

If a bundled pattern does not compile over the installed lock, or if its save is
refused, for example because it loosens a label, the server starts anyway. The
installed version stays installed, and people keep the version that was last
published. If none was published yet, the server publishes the installed one.
The log says `<name> was not updated and keeps its installed version` with the
reason. Until a server starts that can update the pattern, `/health` returns its
name and the rule that refused it:

```json
{
  "status": "ready",
  "spaces": { "waiting": 0, "damaged": 0 },
  "refused_updates": { "Home": "upgrade" }
}
```

The start fails if a pattern without an installed version cannot be installed,
if a release cannot be published, or if the storage or its checkpoint fails.

Repeat `--creator-key FILE_OR_DID` for each named creator. The limit is eight
spaces per named creator unless set with `--creator-limit N`. Use
`--any-creator-limit N` to allow every other principal up to N spaces each. The
optional `default` in `data/creation.json` supplies this limit. A named entry in
`creators` takes precedence, including zero. Without either grant, a principal
can join existing spaces but cannot create one.

```json
{
  "creators": {},
  "default": 1,
  "invitation_lifetime_ms": 60000
}
```

Owners can grant the `sender` role and issue invitation links. Set
`invitation_lifetime_ms` to a positive bound for invitations. The server accepts
`sender_role` and `invitation_by_secret` in `creation.json`, logs each key it
finds and ignores its value.

A pattern declares
[reviewed actions](../../../docs/development/cf.md#reviewed-pattern-actions) in
its verified template. Each action requires the person's signed confirmation.
Before deploying, remove `require_plan_endorsement`, `endorsed_plans` and
`reviewed_actions` from `data/creation.json`. The server cannot start with
unknown keys in that file.

On a field that declares authorship, a direct write from a person's session
carries that person's `AuthoredBy` claim. A write from an agent's session
carries `AuthoredFor`, which names the agent and the person it acts for, even
when the agent copies the text unchanged (LABEL-112).

To enable file uploads, set positive values for `max_file_bytes`,
`max_pending_file_bytes` (per principal per space), and `upload_lifetime_ms` in
`creation.json`. Each defaults to zero. The optional `file_retention_ms`
defaults to zero. The directory sweeps eligible files on its parking interval.
The retention period begins when the last field releases a file, or when an
unused receipt expires. The connector keeps `files.sqlite` beside each space
database. A space backup alone cannot restore collected bytes.

A writer sends a raw body to `POST /api/upload` with the session token in
`Authorization: Bearer …`, the hexadecimal space ID in `X-CF-Space`, and the
media type in `Content-Type`. Supply the returned receipt with the file in the
event.

A session can instead send `{"address":"https://…"}` to
`POST /api/upload/address` with the same authorization and space headers. The
server downloads a PNG, JPEG, GIF or WebP picture of at most `max_file_bytes`
from that address and returns the receipt of an upload. It connects only to
public addresses, also after a redirect, and sends no cookie, credential or
referrer. An address that is malformed or not public, more than five redirects,
a host that does not answer within 30 seconds, and a reply with an error status
all get 422. A host with no direct route to the internet answers 422, since the
server uses no proxy.

An agent's session can do this too. **The server does not check whether the
address that an agent sends holds private data that the agent has read.** A tool
that sends one makes that check first, as `web_fetch` does (EFFECT-76).

| Status | Meaning                                                                       |
| ------ | ----------------------------------------------------------------------------- |
| 400    | The space or the body is malformed, or the body is over 10,000 bytes.         |
| 401    | The session is not open.                                                      |
| 403    | Uploads are off, or the role is below `writer`.                               |
| 413    | The picture is larger than `max_file_bytes`.                                  |
| 415    | The reply is not a picture of a listed type.                                  |
| 422    | No picture came from the address. The answer does not say why.                |
| 429    | The person's quota is used, a download for them is running, or 16 are in all. |
| 503    | The space is busy. Repeat the request.                                        |

For `POST /api/fetch`, use the same authorization header and a JSON body with
the delivered `space`, `instance`, `view`, `row`, `column`, and any nested
`path`. A single byte range is optional. The session must still have that
subscription and permission to read the value. The server checks the page again
with the same reader's wishes and the controls of the subscription that
delivered the file. If the file belongs to another space, the session also needs
a role that reads there. The server cannot yet fetch a file whose space another
server holds. If a space the page reads is unavailable or the server cannot take
the required turns within five seconds, the answer is 503 with `Retry-After`.

`cf serve [DIR]` reads `DIR/server.json` in the selected directory (default
`.`). Use `--config FILE` to select another file. Relative file settings resolve
beside the configuration. Command-line and environment paths resolve from the
working directory. Keep private files outside the public tree. Move the entire
`data/spaces` subtree together.

With no static directory, an embedded release publishes the browser build under
`data/public` at startup, retaining digest paths for prior builds. Use
`--assets DIR` for an external browser build. A development binary without
embedded files can serve sessions without a browser build.

## Signed space storage

Under `data/spaces`, the first two bytes of a space ID select two levels of
directories. For an ID starting with `abcd`, the registration lives at
`records/ab/cd/<id>` and the database at `data/ab/cd/<id>/space.sqlite`. The
restore journal is two files that belong together: `restore/ab/cd/<id>.entries`
with an entry for each thing that a restored space must not forget, among them
the responses of external services, and the checkpoint `restore/ab/cd/<id>`,
which counts the entries. Back up and move both, with the files that SQLite
keeps beside the entries, such as `<id>.entries-wal`. Each leaf uses the full
64-character lowercase hexadecimal ID. Readers also accept flat entries directly
under each tree. The server moves the database directory of a deleted space to
`data/.tmp-<id>` before it removes the files, and a start removes what a stop
left there. A deleted space keeps its registration tombstone and, in the
checkpoint, the revocations that it signed.

The entries keep the response of an external service for some time after its
request has expired: `journal_retention_ms` in `creation.json`, or 30 days if it
is absent. This is a minimum. A space with a connector removes old responses
when it opens and when it sends requests, so the responses of a space that does
neither stay. So does a response whose request the space does not know, such as
one that was made after the backup from which the space was restored.

Set the time to at least the age of the oldest backup that you would restore.
With 0, a response goes as soon as its request has expired. A restore from a
backup that is older than this time can send a request a second time: a response
that was waiting for its handler in the backup is handled again, and the
requests that the handler makes are sent. A request that the backup shows as not
sent ends as expired and is not sent again, but its response is lost.

A backup of a stopped deployment holds the whole of `data/spaces`: `records`,
`data`, `restore`, and `catalog.sqlite` with its SQLite sidecars. Restore them
together. The server serves a space only under its registration in `records`,
and the journal in `restore` holds what an older database must not forget. Copy
and restore each space directory whole, so `space.sqlite`, its `-wal` file and
its `-synced` file come from one moment. A space whose log is older than its
`-synced` file does not open.

A start fails and removes nothing if a space with content in `data` has no
registration and either `records` or the catalog is absent. The message says how
many registrations are missing and names the directories under `records` where
up to five of them belong. Restore `records` from the backup that holds `data`
and start again. If you do not want one of the spaces, move its directory out of
`data` instead. Do not start an earlier version of the server on these files,
because it deletes spaces that have no registration.

A creation can stop before its registration. If its directory in `data` has only
the files of a new database and the database has no content, the next start
removes them and logs this. Any other file in that directory keeps all of them.

With a catalog, the server starts, does not serve a space whose registration is
missing, and keeps its files. Only the deployment's own space is needed for the
start, which fails with the same message if that registration is missing. A
catalog can mark a space with content as a creation that did not finish, for
example if it is older than `data`. The server keeps this space too. Restore its
registration. Moving its directory out of `data` does not help while `restore`
has a `.pub` or `.entries` file for it.

A start also fails and removes nothing if `catalog.sqlite` cannot be read. If
another process has locked it, or if the server has no permission to read it,
correct that and start again. If the file is damaged, move it and its sidecars
away. The next start builds the catalog from `records` and from the journals in
`restore`, which hold the revocations. The schedules and subscriptions are lost.
Restore the file from a backup only together with the rest of that backup,
because an older catalog can lack later revocations.

A directory without a catalog requires a one-time scan to import registrations
and recover writers. The server logs this. Subsequent starts reconcile only
marked writers, interrupted creations and deletions, and pending effects. A
pending effect whose service has no entry any more waits until its time is over
(`request_ms`, one hour by default) and then ends with an error. If the entry
comes back before that, the server sends it. The catalog also holds creator
counts, revocations, one-shot wake deadlines and follow subscriptions. Deleting
the catalog loses schedules and subscriptions.

`Directory::reschedule` sets or cancels a wake. The parking thread waits for the
earliest deadline and opens the due writer. `Directory::replace_follows` updates
the subscriptions of one space together. `follows` and `followers` query them in
either direction without opening space databases.

## Server settings

The configuration rejects unknown fields. Command-line options override the
environment, which overrides the file. `--listen ADDR` replaces the listener,
`--dev-reload` enables browser manifest reload and repeated
`--dev-origin ORIGIN` entries extend the configured origins.

Use the uppercase field name prefixed with `CF_`, for example `CF_STATIC_DIR`,
`CF_LISTEN`, `CF_DATA_DIR` or `CF_AUTHORITY`. The deployment DID uses
`CF_SERVER_DID` because the client uses `CF_SERVER` for its URL. Use plain
strings for paths, addresses and `CF_COMPILE_MODE`, and JSON for numbers,
booleans, arrays and objects. For example,
`CF_DEV_ORIGINS='["http://localhost:8090"]'` adds a loopback origin.
`CF_FEATURES` accepts the object and `CF_OFFERS` and `CF_REQUIRES` replace
individual lists. By default, the server requires `base` and offers `base`,
`acts-for-write-bound`, `lock-edits`, `d52-compact`, `first-view`, `held-plans`,
`editor-occurrence`, `event-provenance` and `signed-acts`. Every signed session
receives `signed-acts` in its welcome, even with a custom offer list. Clients
sign membership acts and send recovery as an ordinary event. Include
`first-view` in a custom offer list to let an engine request a view during the
handshake, and `editor-occurrence` to let people type in shared editors in an
instance's own view, including its conditions and lists, even when another page
shows that instance. Editors in patterns that the view applies stay read-only.
With `event-provenance`, sessions state where the values of an event are from.
Include `held-plans` to let a browser name the plans that it kept, so that the
server does not send their bytes again. Use `CF_CREATION_FILE` to select a
policy file or `CF_CREATION` to supply the policy as JSON.

`CF_COMPILE` accepts the entire compiler configuration. Each field also has an
individual override such as `CF_COMPILE_WORKERS`, `CF_COMPILE_TIMEOUT_MS` or
`CF_COMPILE_LIMITS_WORK_BUDGET`. Isolated mode starts the running program again
as a confined `compile-worker` with an empty environment. On Linux this works
even after the program's file has been replaced or removed. A save whose child
fails or passes a limit is answered `fault`, and the server logs the reason and
how long the child ran. An explicit `compile.executable` selects a standalone
framed compiler, which receives its memory and processor time limits as
arguments and sets them itself, so build it from the server's revision. The
compatibility binary `commonfabric-row-server` uses its sibling
`commonfabric-compiler` and resolves paths from the working directory.

| Field          | Meaning                                                                                                                                              |
| -------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------- |
| `static_dir`   | Public asset directory, defaulting to `data_dir/public`.                                                                                             |
| `data_dir`     | Required private directory containing `creation.json`.                                                                                               |
| `listen`       | Socket address, defaulting to `127.0.0.1:8090`. Port zero selects an available port.                                                                 |
| `server`       | Optional deployment DID. Startup checks it against the signing seed.                                                                                 |
| `features`     | Arrays named `offers` and `requires`. Require `base` and offer every required feature.                                                               |
| `compile`      | [Compiler worker, queue and resource limits](src/compile.rs). The command-line override is `--compile-mode isolated` or `--compile-mode in-process`. |
| `dev_origins`  | Exact additional HTTP or HTTPS origins for a loopback listener. Repeat `--dev-origin ORIGIN` to add entries on the command line.                     |
| `host_origins` | Exact page origins or HTTPS machine names under a named tailnet, on a listener of any address. Defaults to none.                                     |

Additional settings include `signing_seed_file`, `authority`, `dev_reload`,
`creation_file`, the inline `creation` policy, `max_sessions`,
`events_per_second`, `valid_for_ms`, `lifetime_ms`, `represents_ms`,
`acts_for_ms` and `reads_for_ms`. Each has the same environment override
convention, for example `CF_MAX_SESSIONS` and `CF_ACTS_FOR_MS`. The
`represents_ms`, `acts_for_ms` and `reads_for_ms` caps each default to
2,592,000,000 ms (30 days). The browser shell issues device and profile read
grants for that lifetime, and `cf delegation issue --acts-for` issues agent
links for it. A lower cap rejects the corresponding grants. A person who revokes
a delegation ends its sessions at once, whatever its remaining lifetime.
`lifetime_ms` controls the session renewal schedule separately.

On Unix, send the process SIGHUP to reload the feature lists from the same file.
Sessions that no longer satisfy the requirements receive a closing message.
Other settings take effect at startup.

`CF_DIRECTORY_WORKERS` sets the lookup worker count and the limit on
simultaneous background deliveries. The default is available parallelism clamped
to 8–32. Values from 1 through 128 allow tuning for memory limits or storage
waits. The lookup queue holds four requests per worker with a minimum of 32. The
directory starts the same number of additional engine workers at initialization.
Each space keeps its cached worlds on one of those threads. For a batch with
multiple recipients and server projections, the engine can share the work with a
process-wide pool of up to eight threads. Each additional worker uses a private
world and a read-only connection while the engine holds the space turn. The
engine collects the checked deliveries in session order before releasing the
batch. Spaces without separate readers run on the engine thread.

Set `CF_WORK_LOG` to a file path to record the store work of each request to a
space. The server appends one JSON line per turn. A one-time read also records a
`subscribe` line for each evaluation on a copy, even if the server has to
evaluate it again. Sum the lines for the total work. Each line gives the kind
(`subscribe`, `window`, `event` or `other`), the time in `micros` spent
evaluating the copy or holding the turn (including wake and any wait for an
engine worker, excluding waits for the turn and the lookup queue), the
`rows_read`, `rows_decoded`, `pages_read` and `read_steps` (SQLite virtual
machine instructions in read statements) that the store binding counted on the
space's projection reader while the request was served, and under `writer` the
`rows_read`, `read_steps`, `pages_read`, `bytes_read`, `bytes_written`, `syncs`
and `transactions` it counted on the space's writer connection and auxiliary
projection readers. `projections` is how often the server collected the rows of
an instance of the space with `project_with()`. It includes the instances that a
page refers to. It does not grow with the pages that other people have open. A
line holds no content of the space. The setting has no field in the
configuration file and is read once at startup.

Each space decodes and verifies a plan before it first runs it, and keeps the
verified plan in memory by its hash. Two spaces that run the same plan hold a
copy each. A plan that a session or a request uses stays in memory. The server
keeps up to an estimated 256 MiB of the plans that open spaces have used and
nothing uses at the moment, and removes the least recently used first. The next
use of a removed plan decodes and verifies it again.

The space engine keeps a checked image for each subscription. Row exports use
the declared output columns even on a browser connection. Indexed windows can
read a bounded page from SQLite without promoting the collection into the
resident image. Public pages can be shared at the same generation and batch.
Each recipient still passes its own authority and release checks.

A viewer's projection can retain up to 256 decoded storage rows with an
estimated size of up to 1 MiB. These rows count toward the projection's existing
limits. Each read still selects live IDs and checks visibility and references
before building a fresh page. An edit to a relation that is only read in this
way invalidates the projection. If the projection has loaded the whole relation,
the server reads the changed rows and replaces them in it. It loads the relation
again after some changes, for example if a row that the viewer could read was
removed, or if more rows changed than the projection holds. For a scoped ID
lookup, the expiry index can prove that no row has expired on the same snapshot.
Otherwise SQLite filters expired rows before applying the limit.

Each release to a subscriber records the last second of the periods that its
page or export read. A period is a date, a time bucket, a freshness interval, or
the budget interval of a request that was refused. A freshness interval shorter
than a minute counts as one minute. The periods of the child patterns that a
page shows count too, and so do those of the patterns whose exports it uses. The
next expiry among the stored rows of the collections that the server loads for
the page or export counts in the same way, to the second. It does not count for
a wish that reads another space, a search, or a list that an index supplies. The
rows of those may expire only once their plans declare `NextExpiry`. A space
with subscribers keeps one timer for the earliest of these times. When the timer
ends, the server evaluates the views whose time has passed and sends what
changed, with no write to the space. An open page therefore issues a demanded
request again when its freshness interval ends, or when the date that its query
reads ends. A page that reconnects after the end of a period gets its whole
window again instead of the changes. So does every page whose pattern demands a
request, and a page for which the server loads a collection in which a row that
its reader may read has expired since. The browser evaluates its own views again
at the end of a period. If it evaluates every view of a page, the server keeps
no timer for that page.

Set `CF_CHECK_LOADS` to any value to compare narrowed reads, handler inputs and
the rows loaded for a rule with a full load of the instance. The server panics
if the two evaluations disagree on rows, labels, positions, dependencies,
bounds, or the events of the rule. For a handler it compares the results and
omits the set of spaces read, because a full load can read more spaces. For a
rule it skips the event comparison if either evaluation could not read a space
that the narrowed evaluation needed, for example because it was in use. The
events can then differ without an error. It also evaluates each rule that a
commit skips because nothing that its query reads has changed, and panics if
that rule has an event to send. It also computes pages that a commit skips
because their inputs did not change. When a change concerns only another
instance or another person's rows, the comparison leaves out pages that depend
on another space, which can change between reads. The server panics if a skipped
page would change or end. The comparison deliberately scans relations and
disables page reuse. Leave it unset when measuring indexed read costs. It does
not apply to projections over already resident inputs. The server reads the
setting once at startup. It has no field in the configuration file.

Within one paint of a page, the server can reuse a pure call for the same viewer
and label dictionary. The arguments, their labels, the control label and the
label of work already done must match. Set `CF_CHECK_CALLS` to any value to
compute these later calls too. The server panics if one of them differs from the
kept result in its value, labels, fuel or allocation. A build with debug
assertions, such as that of the tests, always does so. Leave it unset when
measuring what a page costs. It also has no field in the configuration file.

For a reverse proxy, terminate TLS at the proxy and set `CF_AUTHORITY` to the
authority used in the signed exchange. For a loopback development proxy an exact
origin such as `https://example.ts.net:8090` can be supplied with
`--dev-origin`. Omit paths, trailing slashes, credentials and wildcards.

A host such as a local service that serves the shell's build from its own
origin, and draws patterns in its own document, lists that origin in
`host_origins`, for example `CF_HOST_ORIGINS='["https://host.example.ts.net"]'`.
A page there opens `/ws` at this server's authority and signs that authority in
`open`. Its description, its build, and the token routes `/api/upload`,
`/api/upload/address`, `/api/fetch` and `/spaces/{space}/api/bootstrap` answer
such a page with `Access-Control-Allow-Origin` set to its origin, and every
other origin gets no such header. Write an origin as a browser sends it:
lowercase, and with a port only where it is not the scheme's default. An origin
cannot be both a host origin and a development origin.

To allow pages on every machine in one tailnet, set
`CF_HOST_ORIGINS='["https://*.example.ts.net"]'` with the tailnet's DNS name.
This admits `https://laptop.example.ts.net` and `https://vm-2.example.ts.net` on
standard HTTPS. Only one tailnet may be configured by wildcard. The star covers
exactly one machine label. Other ports, nested names and the bare tailnet name
do not match. Sessions still require identity proofs and space access. Use this
setting only when every machine in that tailnet may host pages.

## Local harness requests

The service `harness` takes agent requests in every space. Every person who can
read the space can follow their own `requests` on its space instance. The option
`all` lists the space, request ID and visible state in every space on this
server that the session covers. A session that acts for the person can use the
verbs its delegation names.

A worker takes a waiting request with `claim-request`. The lease lasts 30
seconds by default and at most five minutes. Only its signing key can call
`renew-request`, `report-request` or `settle-request` until it expires. Another
worker may then claim the request if the one-day deadline for the answer has not
passed. The answer and progress carry the limits of the run.

The first of `cancel-request` and `settle-request` to commit stands. After the
pattern has received the outcome, `remove-request` clears the prompt, progress
and answer but keeps the request key. See `tests/support/harness_delivery.rs`
for the server and worker setup.

Before changing a deployment that uses a separate pattern queue, check that
queue for outstanding requests. Finish or cancel them there. The service does
not import pattern rows into the outbox.

## Standalone delivery

For a standalone `ExecSpaceCore`, call `bind_deployment` with the deployment's
persistent signing key before opening subscriptions. The core retains the
derived redaction key. Directory routing requires the authenticated session for
first delivery, updates and resume.

## Open a session

1. Fetch the signed description at `/.well-known/cf-server`. Check the
   deployment identity and authority. The liveness endpoint `/health` returns
   the status `ready` and two counts of the spaces that the server cannot open
   now: `{"status":"ready","spaces":{"waiting":0,"damaged":0}}`. After a refused
   update of a system pattern it also has `refused_updates`, which maps the
   pattern's name to the kind of reason.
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

A browser can also offer `cf-row-v1.deflate` alongside `cf-row-v1` on `/ws`. If
the server selects it, a binary WebSocket message from the server is either an
ordinary CRAB frame or a zero byte, the four-byte little-endian length of the
frame, and one independent zlib stream containing that frame. The server
compresses only routed first deliveries and updates of at least 4 KiB, and only
when the result is smaller. The frame limit applies before compression. Requests
and handshake messages use plain CRAB frames.

For browser boot, a live unrestricted reader can send its session token as
`Authorization: Bearer <hex token>` to
`/spaces/<hex space digest>/api/bootstrap` for that space's visible root. The
client receives verified plan bytes through its subscription. Public assets,
discovery and health provide no space index or executable download.

An HTML file of the build is served with the content security policy in
[src/page_policy.rs](src/page_policy.rs), which admits scripts from this server
and the inline scripts the file holds. `/.guest` serves the document in which
the shell places a guest frame. A proxy must pass both through with their
headers (CLIENT-74, CLIENT-133 in
[Client and rendering](../../../docs/specs/compiled-row-runtime/09-client-and-rendering.md#guest-frames)).

See
[Connection and compatibility](../../../docs/specs/compiled-row-runtime/17-connection-and-compatibility.md)
for the signature inputs and
[Spaces and membership](../../../docs/specs/compiled-row-runtime/21-spaces-and-membership.md)
for the administration verbs.

## Router interconnect

A router that fronts several servers reaches each one over `cf-crrt/1`, a QUIC
connection that carries every session it routes there as one bidirectional
stream. The `interconnect` module implements the server's end. Pass
`Auth::with_interconnect` an `Interconnect` bound with
`interconnect::server_config`, and the server accepts routers on it until
shutdown. The connection is TLS 1.3 with the ALPN `cf-crrt/1` and a client
certificate that chains to the configured router roots. The cryptography is CNSA
2.0 Level 5 (aws-lc-rs): the cipher suite is always `TLS13_AES_256_GCM_SHA384`,
and key exchange is the hybrid `SECP384R1MLKEM1024` or `MLKEM1024`. A router
offering any other group alone (`X25519MLKEM768`, `X25519`, a NIST curve) fails
the handshake, and one that does not offer AES-256-GCM is refused. AES-128-GCM
stays in the provider only because QUIC protects its Initial packets with it
(RFC 9001, section 5.2) and rustls requires it there; the server picks by its
own order, so it never negotiates it.

The router verifies its client's `open` and starts each stream with a header:
`CRRT\x01`, a 16-byte session identifier, the 32-byte principal (the digest its
`did:peer:3` carries), the epoch as a little-endian `u64`, the space's DID as a
length byte and its text, and the extensions. The extensions are a count byte
and then, in ascending order of tag, a tag byte, a little-endian `u32` length
and the value of each: tag 1 is a signed session's binding, 2 the proof of that
binding, 3 the client kind and 4 the session's delegation, which holds its
chain, scope and read grant. After the header each direction is a sequence of
frames, a little-endian `u32` length and then the bytes. Towards the server a
frame is one CRAB message of at most `MAX_FRAME_BYTES`. Towards the router it is
tag 0 and a CRAB message, tag 1 and the server's epoch (stale epoch), or tag 2
followed by 0, or by 1 and the server's epoch (gate closed). A refusal is the
last frame on its stream.

The server serves each stream under a lease of its own: the principal acting as
itself, or with the delegation the header carries, through the same dispatch as
the session socket. A request may act only on the header's space, and the server
answers any other with its refusal, as it answers a request for a space the
session cannot see. The router renews the client's session, so a renewal on a
stream ends it. A session that ends for another reason ends the stream without a
CRAB `closing`, since the router's client session goes on.

A revoked delegation is the exception. The router knows no revocations, so when
the server ends or refuses a session and has the revocation of one of its
delegations on record, the stream's last frame is the CRAB message `closing`
with the reason `authority`, and the router ends the client's session for good.
When the gate refuses the space of such a session, this `closing` takes the
place of the refusal. The server does not send it when the revocation records
are unavailable. It then resets a new stream and ends an open one without a
`closing`, and the client can open its session again once the records are back.
A delegation that has expired and is not revoked gets no `closing` either,
because the router ends the client's session at that time itself.

A client may name only an identifier the server has sent to its session
([CLIENT-18](../../../docs/specs/compiled-row-runtime/09-client-and-rendering.md)).
The router splits one client session into a stream for each space, so the server
keeps those identifiers for the client session: an event on one stream can carry
a reference the server sent on another. Streams belong to the same session when
the router's certificate and the header's session identifier, principal, binding
and delegation are all equal. A stream leaves its session when it ends or when
the router stops reading it. A stream that opens after the last one has left
starts with no identifiers. An event that the server had accepted by then keeps
the identifiers its session had. The router knows that a stream has left once it
sees the server finish or reset that stream. A router must draw the session
identifier at random for each client session it authenticates and never take it
from the client. A stream whose session identifier is zero shares with no other.

The server logs `Refused event` with the reason class of an event it refuses, a
pseudonym for the space that lasts until the process exits, and the router if
there is one. It logs at most 32 for each client session.

The `InterconnectGate` the `Interconnect` holds decides which spaces the server
may act on. The server asks when a stream opens, before each request, and
whenever the gate reports a change for the space, so an idle stream is refused
too. A refused stream receives the refusal, or the `closing` of a revoked
delegation in its place, and ends; other streams on the connection carry on.

Every other path to a space answers to the same gate, at whatever epoch the host
serves the space: the session socket, uploads and downloads, followers'
releases, connectors' responses and the parking sweep. The socket answers a
refused event, subscription or creation as busy, HTTP answers 503 (a download,
404), and work that nobody is waiting on keeps until the gate admits the space.
A server without an interconnect has no gate.

Each admission is a `WritePermit`, which the server holds until the request has
committed, failed or been abandoned. To move a space, seal its gate, await
`drained`, and then take the final cut: the cut holds every write the gate
admitted, and nothing commits after it. Before the gate forgets the space, its
`space_location` must return where the space is now. Otherwise readers on other
servers hide the space's values for at least a lease. `GateTable` is a gate the
operator sets directly. Its epochs only grow, including after it forgets a
space.

`Interconnect::spaces` returns a `SpaceControl` for the server that accepts the
interconnect. Its `evict_space` closes every file the server holds open for a
space the gate refuses, once `drained` resolves and the space's writer is free,
and leaves its database checkpointed with an empty WAL. The space's own files
then hold all of it: its registration, its data directory and its restore
journal. A deployment without a catalog imports a space from those three alone.
The server forgets an evicted space as if it had exited: a session subscribed to
it must subscribe again, and the next request the gate admits reopens it from
its files. A space with effects still to deliver stays marked for recovery.

With a gate, the server neither opens nor changes the files of a space that was
open when the last process exited until the gate admits it. The first turn the
gate admits recovers the space before anything else uses it, and then delivers
its pending effects. A space that fails to recover stays unavailable; the server
still starts. Without a gate, opening a directory recovers every such space.

A router verifies its client's `open` with
`lifecycle::chain::verify_routed_open`, given the statement the client signed
(`open_bytes` of the router's nonce, the identity its `challenge` named, and the
authority). It accepts only an `open` with no chain and no scope and returns the
principal. A router that accepts a delegated `open` verifies the chain itself
and puts it in the header's delegation extension, and the server verifies it
again when the stream opens. `verify_routed_open` currently lives in
`session/chain.rs` alongside the core workspace crates (`core-abi`, `core-exec`,
`core-identity`, `core-kernel`, `core-protocol`, and `core-store`).

## Peer reads

Another server of the deployment can read exports of this server's spaces for
its own viewers over `cf-peer/1`. The
[`abi` README](../abi/README.md#peer-reads) lists the messages.
`PeerSource::new` takes the identity on which the deployment's sessions open and
returns a `PeerAcceptor` with the source. Give the source to
`Auth::with_peer_source`. The directory needs an interconnect, whose gate names
the epoch of each space. The embedding server owns the transport: it
authenticates the consumer server, limits how many streams that server opens,
and passes each stream to `PeerAcceptor::accept`.

A stream serves one viewer in one space. Its `Open` forwards the evidence the
consumer server got from its router. The source verifies the client's signature,
the delegation and its revocations again, and refuses evidence that does not
name its own server and authority. It caps the viewer at reader, whatever the
viewer's role in the space. It refuses a signed read proof.

> **Security:** Forwarded evidence names neither the consumer server nor a
> space, and has no expiry of its own. A server that holds it can read whatever
> that viewer can read here. For a delegated session that lasts until the
> delegation ends. For a session on the viewer's own key it has no end. Accept
> streams only from servers of the same deployment.

The source sends an image of each watched export set and a new one when it
changes. A revocation, a closed gate, another epoch and expired evidence each
end the stream without waiting for a request. The source finds a delegation that
another server revoked at its next read or renewal. `Renewed` states that every
watch is current to its cut. The source checks the gate and the evidence first,
and has already sent every change up to that cut. A consumer renews on its own
schedule and stops showing an image that it has not renewed.

A space that is unknown, deleted or closed to the viewer gets the same bytes in
reply. So does an instance. The gate comes before the viewer's access, as it
does for a router, so `Ended` can show that a space exists here. A consumer
server must not show its viewer which of the two it got. A plan is sent only
after an image on the stream has named it, or as an import of a plan sent for a
current watch. A stream holds at most 64 watches. The source refuses a watch
with arguments, because it does not select from parameterized exports.

### Showing exports of other servers

`peer_protocol::consumer::RemoteExports` is the reading side. Give it to
`Auth::with_remote_view`. The directory needs a gate, which says which spaces
this server has. The embedding server implements `PeerConnector`, which says
where a space is served, opens a stream to that server and asks for a parked
space to be opened. The connector authenticates the servers to each other.

> **Security:** Whoever `connect` reaches receives the viewers' evidence. Return
> a stream only to an authenticated server of the same deployment.

A view reads a remote export from memory and shows it as syncing while it is
absent. An event that names a remote instance is set aside until its image
arrives. One task for each viewer, space and path fetches the images and keeps
them current, so no space turn, lock or permit waits for the network. A handler
never reads a remote value.

A consumer renews every 5 seconds. It shows an image for at most 15 seconds
after it sent the renewal that confirmed the image, however late the answer
came. A refusal removes the image at once. A lost stream is opened again with a
growing delay, and its images stay until they lapse. An image goes unwanted when
no open view reads its space and no turn has read it for 10 seconds. `Limits`
bounds the images and bytes held in total, and the images held for one viewer.

The consumer forwards evidence only while the session that brought it is open.
Only a session that a router opened over the interconnect brings evidence. An
image belongs to a viewer and an authority, not to a session. A direct WebSocket
session can therefore show the images of a routed session with the same viewer
and authority, and finds other remote exports unavailable. `Route::Unknown`
refuses the viewer at once, as a server that has the space does. A connector
whose routes can trail the deployment must therefore yield no route until they
have caught up.

A source evaluates only its own spaces, so an export that itself needs a third
server stays pending. An export that takes arguments is unavailable. When an
instance inherits some of the watched exports from another plan, only those of
one plan are available.
