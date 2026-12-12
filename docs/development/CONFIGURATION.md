# Configuration Reference

A categorized reference for environment variables, build flags, CLI args, and
developer tasks across the Common Fabric labs repo.

This doc is **not** the source of truth — it points to the schemas that are.
For exhaustive, always-current lists check the Zod schemas linked at the top
of each section.

| Component | Schema file |
|---|---|
| Toolshed (server) | [`runtime/toolshed/env.ts`](../../runtime/toolshed/env.ts) |
| Shell (browser, build-time) | [`runtime/shell/felt.config.ts`](../../runtime/shell/felt.config.ts), [`runtime/shell/src/lib/env.ts`](../../runtime/shell/src/lib/env.ts) |
| CLI | [`runtime/cli/launcher.ts`](../../runtime/cli/launcher.ts), [`runtime/cli/mod.ts`](../../runtime/cli/mod.ts) |
| cf-harness | [`runtime/cf-harness/src/cli.ts`](../../runtime/cf-harness/src/cli.ts), [`runtime/cf-harness/src/provenance.ts`](../../runtime/cf-harness/src/provenance.ts) |
| Integration tests | [`runtime/integration/env.ts`](../../runtime/integration/env.ts) |
| Experimental flags | [`docs/development/EXPERIMENTAL_OPTIONS.md`](./EXPERIMENTAL_OPTIONS.md) |

When defaults shown here disagree with the schema, the schema wins — please
update this doc.

---

## Server / core

Required only if you're running the toolshed.

| Var | Default | Notes |
|---|---|---|
| `ENV` | `development` | `development`, `production`, or `test`. `ENV=test` is required by the test runner, and marks a unit-suite run in cf-harness provenance. |
| `HOST` | `0.0.0.0` | Bind address. |
| `PORT` | `8000` | Server port. Also overridable via the `--port=N` CLI arg (used by `deno --watch`, which doesn't forward env vars). |
| `LOG_LEVEL` | `info` | One of `fatal`, `error`, `warn`, `info`, `debug`, `trace`, `silent`. |
| `DISABLE_LOG_REQ_RES` | `false` | Suppress per-request log lines. |
| `CACHE_DIR` | `./cache` | Local disk cache root. |
| `EXPOSE_GC` | `false` | `true` turns on `/api/health/collected-memory`, which runs a full garbage collection of each thread it measures, pausing it, for any caller, and reports the memory each still holds. Off, the route answers 404; the server still exposes V8's collector at startup, for the serving-worker pool to collect a worker before it ends one for its heap. `scripts/start-local-dev.sh` and the servers CI starts set it, for leak tests. With `ENV` other than `development` or `test`, a server set to `true` refuses to start. |
| `HEAP_PROFILE_MAIN_THREAD` | `false` | `true` has the main thread sample its heap from startup, so the profiles SIGUSR2 writes include its own ([profiling.md](debugging/profiling.md#take-a-heap-profile-of-a-running-toolshed)); the serving workers sample either way. Off by default because the sampler's inspector session makes Deno hold each worker the main thread starts for about a second, waiting for a debugger. |
| `API_URL` | `http://localhost:8000` | The toolshed's public origin: the audience authority every first-party proof on the signed invitation and inbox routes is checked against, the base of the webhook and ingest URLs the server returns, and the fallback for `SANDBOX_TOOLSHED_URL`. Set it to the public origin clients dial, or those routes refuse every correctly signed request; the server prints it at startup as its configured first-party authority. The server's own runtimes also address their pattern-source loads, compiles and HTTP API calls to it, and record it as a space's host; `API_INTERNAL_URL` changes where those requests are sent, not what they are addressed to. The routes that require a first-party request proof refuse a request naming a host other than the host of `API_URL`, `API_INTERNAL_URL` or `SANDBOX_TOOLSHED_URL`, `localhost`, or an IP address, so a toolshed reached under another name sets `API_URL` to that name (see [toolshed-access-control.md](../specs/toolshed-access-control.md)). |
| `API_INTERNAL_URL` | _(unset)_ | Where this process's own runtimes send the requests they address to `API_URL`: the serving runtimes' and the webhook runtime's pattern-source loads, compiles and HTTP API calls. Unset, they go to `API_URL`, which on a deployment leaves through the public path (`tailscale serve`, nginx) and comes back in, once for each of the many fetches a pattern load makes. `self` names this process's own listener, `HOST` and `PORT`, so the one `.env` a multi-instance host shares names each instance to itself; a wildcard or loopback bind is reached on `127.0.0.1` (`[::1]` for an IPv6 bind), and a bound address on itself. An HTTP or HTTPS origin names a specific listener of this same process, such as a private address it is bound to; an `https://` origin with a certificate Deno does not trust fails the check below. The value decides whose bytes this server compiles, so it is checked rather than taken: once the listener is bound, and before any runtime exists, the server sends `GET /api/meta` to the origin carrying a one-time token and refuses to run unless that request arrives at its own listener, naming what happened instead (nothing answered, with the connection failure's cause; an error status; an answer that did not come through this process, as from another toolshed or nginx in front of several). Until the check passes, the public listener answers 503 to every request but that probe; a routed Mode A private listener is separate and not gated. The check does not cover a proxy that forwards the probe and alters later responses; `self` names a port this process has bound, where none can sit, and an explicit origin is the operator's statement that none does. Only the transport changes: `API_URL` stays what is recorded as a space's host, compared against source origins, published on `/api/meta`, checked as the invite audience, and returned in webhook and ingest URLs, and sandbox `CF_API_URL` stays `SANDBOX_TOOLSHED_URL` or `API_URL`. The LLM client reads `API_URL` once at module load and keeps calling it. Anything but `self`, an origin or unset refuses startup. Local development needs none of this: a second toolshed on another port sets `API_URL` and `MEMORY_URL` to that port (see [LOCAL_DEV_SERVERS.md](LOCAL_DEV_SERVERS.md)), and a loopback `API_URL` is already the shortest path. |
| `SHELL_URL` | _(unset)_ | When set, toolshed proxies non-API paths to this upstream — used by local dev to route to the Shell dev server on `:5173`. |

---

## LLM providers

A provider's models are **only registered when its env var is set**. See
[`runtime/toolshed/routes/ai/llm/models.ts`](../../runtime/toolshed/routes/ai/llm/models.ts)
for the registration logic — that file is the whole provider abstraction, and
[`docs/features/llm-provider-boundary.md`](../features/llm-provider-boundary.md)
explains why it lives in the toolshed rather than in `@commonfabric/llm`.

| Var | Provider |
|---|---|
| `CFTS_AI_LLM_ANTHROPIC_API_KEY` | Anthropic (Claude) |
| `CFTS_AI_LLM_OPENAI_API_KEY` | OpenAI |
| `CFTS_AI_LLM_GROQ_API_KEY` | Groq |
| `CFTS_AI_LLM_GOOGLE_APPLICATION_CREDENTIALS` + `CFTS_AI_LLM_GOOGLE_VERTEX_PROJECT` + `CFTS_AI_LLM_GOOGLE_VERTEX_LOCATION` | Google Vertex AI |

> Note: toolshed uses the `CFTS_AI_LLM_` prefix (not the conventional
> `ANTHROPIC_API_KEY`, etc.). The exact variable names are required.

### LLM gateway

| Var | Default | Notes |
|---|---|---|
| `CFTS_AI_GATEWAY_URL` | `https://llm.stage.commontools.dev` | OpenAI-compatible `/v1/models` endpoint. Toolshed probes it as it starts up, alongside binding its port rather than ahead of it; reachable models are registered and `gateway:claude-sonnet-5` becomes the default when present. **The default URL is Tailscale-only — external users will not be able to reach it.** That fallback path is supported: an unreachable gateway logs a warning and the direct-provider models continue to work. A request naming a direct-provider model such as `anthropic:claude-sonnet-4-6` is served while the probe is still out, because that model was registered as toolshed loaded. What waits for the probe is a request naming a model that is not registered yet — a `gateway:` one, the `default` alias, or a name that is no model at all — and `GET /models`, which answers for the whole list. Off Tailscale that wait is however long the connection takes to fail, so set to `""` to skip the probe entirely. |

**Default model resolution order** (defined in `models.ts` as
`DEFAULT_MODEL_CANDIDATES`):

1. `gateway:claude-sonnet-5`
2. `gateway:gpt-5.6-luna`
3. `gateway:gemini-3.5-flash`

The first available candidate becomes the `default` alias and the model the
registry names for the `coding` and `json` tasks. Only these candidates can become
the default. If none is registered, the alias remains unavailable even when
other language models are registered. A request naming an unavailable `default`
or an unknown model is rejected.

---

## Other AI services

| Var | Purpose |
|---|---|
| `FAL_API_KEY` | `/routes/ai/img` (image gen), `/routes/ai/voice` (transcription). |
| `JINA_API_KEY` | `/routes/agent-tools/web-read` (page extraction), `/routes/link-preview` (link previews). |

---

## OAuth integrations

All blank by default. Each integration is gated on its `_CLIENT_ID` /
`_CLIENT_SECRET` pair; routes return 404 / fail predictably if not set.

| Service | Vars |
|---|---|
| Google | `GOOGLE_CLIENT_ID`, `GOOGLE_CLIENT_SECRET` |
| GitHub | `GITHUB_CLIENT_ID`, `GITHUB_CLIENT_SECRET` |
| Notion | `NOTION_CLIENT_ID`, `NOTION_CLIENT_SECRET` |
| Linear | `LINEAR_CLIENT_ID`, `LINEAR_CLIENT_SECRET` |
| Spotify | `SPOTIFY_CLIENT_ID`, `SPOTIFY_CLIENT_SECRET` |
| Discord | `DISCORD_CLIENT_ID`, `DISCORD_CLIENT_SECRET` |
| Strava | `STRAVA_CLIENT_ID`, `STRAVA_CLIENT_SECRET` |
| Airtable | `AIRTABLE_CLIENT_ID`, `AIRTABLE_CLIENT_SECRET` |

---

## Ingest channels

Not an OAuth integration: nothing here needs a client id and secret. The
control plane is always mounted, and Gmail push is gated on a service
account.

### Ingest registry

| Var | Default | Notes |
|---|---|---|
| `INGEST_SERVICE_SPACE` | _(unset: the space named by this deployment's identity)_ | The space this deployment keeps its ingest registry in: channel registrations, their indexes, and Gmail mailbox bindings. A space named here must exist already, with an access list in which this deployment's identity is `OWNER` and nobody else is listed, so that nothing but this deployment reads it. Identities in `MEMORY_SERVICE_DIDS` hold `OWNER` on every space whatever its access list says, so that list is held to identities trusted with the registry. It is also the space a Gmail push is addressed to, so a deployment reached through something that dispatches by space names a space dispatched to it. Pointing it somewhere new on a deployment that already has channels leaves them behind: nothing reads the registry it left, so their tokens stop working and their owners mint again. |

### Gmail push ingest

On only when a service account is set; see
[`gmail-push-ingest.md`](../features/gmail-push-ingest.md).

| Var | Default | Notes |
|---|---|---|
| `INGEST_GMAIL_PUSH_SERVICE_ACCOUNTS` | _(unset)_ | Comma-separated service accounts a push token may be signed for. |
| `INGEST_GMAIL_PUSH_AUDIENCE` | the ingest registry space's DID | The audience the Pub/Sub push subscriptions put on their OIDC tokens. |
| `INGEST_GMAIL_OAUTH_CLIENT_IDS` | _(unset)_ | Comma-separated OAuth client ids whose Google ID tokens a mint accepts as proof of a mailbox. Unset, a mint proves a mailbox with an access token only. |

---

## Identity & auth

There are two interacting identity concepts. Pick one column based on which
process you're configuring.

| Process | Path-to-keyfile var | Passphrase var | Default fallback |
|---|---|---|---|
| Toolshed | `IDENTITY` | `IDENTITY_PASSPHRASE` _(deprecated)_ | `"implicit trust"` (dev only) |
| CF CLI | `CF_IDENTITY` env or `--identity <path>` | _(none)_ | _(none — error if remote)_ |

For local dev, toolshed defaults to the implicit-trust passphrase. To match
the CLI to the local server (only needed for operator/admin tasks on your own
localhost):

```bash
deno run -A runtime/cli/mod.ts id derive "implicit trust" > claude.key
export CF_IDENTITY=./claude.key
```

`"implicit trust"` is a shared, publicly-derivable identity — never use it
against a shared or remote server (everyone who derives it becomes the same
principal). For a personal or unique identity, use `id new`. See
[`docs/features/shared-identity.md`](../features/shared-identity.md) for the
browser-import flow.

---

## Memory store

The toolshed-embedded memory service has two modes:

| Var | Default | Notes |
|---|---|---|
| `MEMORY_DIR` | `./cache/memory/` (as a `file://` URL) | **Directory mode** — one SQLite file per space. Default; backwards-compatible. |
| `DB_PATH` | _(unset)_ | **Single-file mode** — absolute path to one SQLite database holding every space, instead of a file per space. Takes precedence over `MEMORY_DIR`. Validated as an absolute path. |
| `MEMORY_URL` | `http://localhost:8000` | Where this server's own runtime and its scripts reach the memory service. A host-internal address that is never published to clients; `MEMORY_PUBLIC_URL` is the one they get. Under [routed Mode A](../specs/memory-v2/routed-mode-a.md) it must name a route that honors per-space affinity, one that sends `?space=<DID>` to the toolshed owning that space, such as a loopback-only proxy route to the toolsheds' direct listeners; the toolshed's own runtime reaches it with dedicated connections whatever `EXPERIMENTAL_SHARED_MEMORY_CONNECTION` says (rollout steps 4 and 5 of the spec), and so do the scripts, which build their Runtime without the flag. Under `SERVER_EXECUTION_OWNER_ROUTING`, on by default, the serving loop's writes into other spaces (its event appends, foreign wave batches, access-list changes and the genesis of a space it creates) and the lifecycle verbs' registration deliveries go to those spaces' owners through it too, and so do the loop's read sessions in other spaces; all of that relies on that same affinity, since a route that does not send `?space=<DID>` to the owning toolshed lands them on a process that does not own the space ([the registry](EXPERIMENTAL_OPTIONS.md#server_execution_owner_routing)). |
| `MEMORY_PUBLIC_URL` | _(empty)_ | Where this deployment's clients open Memory, for a deployment that puts a memory router in front of its toolsheds ([routed Mode A](../specs/memory-v2/routed-mode-a.md)). Set the same value on every toolshed. An HTTP or HTTPS origin, such as `https://memory.example.com`; anything else refuses startup, and an `http://` origin that is not loopback is warned about, since a shell served over https cannot open its socket. The toolshed publishes it as `memoryUrl` on `/api/meta`, which `cf`, the pieces controller (FUSE mounts, cf-harness) and the GitHub and agents hosts read beside the experimental posture. A compiled toolshed also puts it in a `<meta name="cf-deployment">` element in every `index.html` it serves, whose content is JSON of the shape `{"memoryUrl": <origin> | null, "experimental": {...} | null}`: the memory URL, `null` when it is unset, and the flags the shell adopts from its deployment (`SHELL_DEPLOYMENT_FLAGS`, the `"deployment"` entries of `SHELL_FLAG_SOURCES`, among them `serverExecution`, `webViewScopedReplication` and `sharedMemoryConnection`), out of the posture `/api/meta` publishes, `null` before a Runtime exists. The page is built on its first request, once. The shell reads the element at startup. A shell whose page has no element (a development shell proxied through `SHELL_URL` or served by felt), or whose page came from another origin than its API URL (a CDN copy), reads both from its API URL's `/api/meta` instead, in one request. A 404, 405 or 410 from `/api/meta` means the server publishes no meta document, as an older server does, so the client opens Memory on the API URL without a warning or a retry. A client that cannot read `/api/meta` for any other reason warns and opens Memory on the API URL. It tries up to three times when the failure is transient (a connection failure, 408, 429, 502, 503 or 504), and once otherwise. A request stays outstanding until the server responds, which is logged at error level at five seconds. The whole read, retries included, ends at 60 seconds, and a server that says nothing is therefore asked once. The health check that follows has the same bound. A redirect off the API URL's deployment (anything but its own origin, or the same host on https where the API URL names http) gives no memory URL, with a warning naming where it ended; the posture is still read from it, as before. Only Memory moves: the HTTP APIs, patterns, LLM requests and the health check stay on the API URL. The health check does not ask the memory host, so it does not report an unreachable one: that shows up as a Memory connection that keeps reconnecting. While a client has a memory URL, a site-table row or other host hint naming the API host's own origin or the memory URL is the default route, and one naming any other origin opens that space's Memory where that origin's deployment serves it: the client reads `/api/meta` on the hinted origin once and keeps the answer for the runtime's lifetime, up to 64 origins. A published `memoryUrl` is where that space's Memory opens, while its HTTP work goes to the hinted origin; an origin publishing none serves Memory itself; one publishing this client's own memory URL is a sibling toolshed of this deployment behind the same router, so its HTTP work goes to the hinted origin while its Memory takes the default route. The first route a space is given this way is fixed for the runtime's lifetime; a later hint naming another origin is refused as `known-different-host`. A hint whose origin cannot be read (any failure other than a 404, 405 or 410, a redirect off its deployment, or a published value that is not an HTTP or HTTPS origin) is refused as `foreign-host-unread`, warned about once per origin, and leaves the space on no route rather than on this deployment's router; one past the 64 origins as `foreign-host-limit`. Empty: clients open Memory on the API host. |
| `MEMORY_MINIMUM_CLIENT_GENERATION` | `0` | Client retirement is disabled. Only unset or the exact string `0` is accepted; every other value refuses startup. No setting enables retirement. See [client attribution](../../runtime/memory/README.md#client-attribution). |
| `MEMORY_ACL_MODE` | `enforce` | Space ACL policy: `off`, `observe`, or `enforce`. `observe` logs ordinary access shortfalls, while malformed ACLs, fresh-space genesis violations, any shortfall of OWNER (an ACL write, a disk-source registration), and a session signed by, or presenting a delegation issued by, a space's own key after genesis where that key is not a person's ([profile delegation](../specs/profile-delegation.md#the-root-delegation-is-recorded)) still fail closed. Under `enforce` the server says so in each `session.open` result (`accessListsEnforced`), and under anything else a pattern reclassification releases nothing ([EXPERIMENTAL_OPTIONS.md](EXPERIMENTAL_OPTIONS.md#cfcpatternreclassification)). |
| `MEMORY_SYNC_CID_REFERENCES` | `true` | Whether this deployment's memory server offers `cid:` schema documents by reference ([`syncCidReferencesV1`](EXPERIMENTAL_OPTIONS.md#synccidreferencesv1)). A client takes them only when its runtime opts in (`EXPERIMENTAL_SYNC_CID_REFERENCES`, or `RuntimeOptions.experimental`), so the offer changes nothing for a client that has not. `false` or `0` turns the offer off, and every client then gets every body; `true` or `1` keeps it; any other value refuses startup. |
| `MEMORY_WATCH_WALK_YIELD` | `false` | Whether this deployment's memory server gives up the thread between slices of a `session.watch.set`'s walk ([`MEMORY_WATCH_WALK_YIELD`](EXPERIMENTAL_OPTIONS.md#memory_watch_walk_yield)), so that one session's large walk does not hold up every other session of the process until it ends. `true` or `1` turns it on; `false` or `0` leaves it off; any other value refuses startup. |
| `MEMORY_STORE_READS_DIGEST` | `true` | Whether this deployment's memory server stores an admitted commit's reads as a digest of the whole submission where nothing reads them afterward ([02-storage.md §3.3](../specs/memory-v2/02-storage.md)). On a read-heavy space this is most of what the commit log writes. Every server reads both forms whatever this says. A version from before digest-form rows does not: it refuses a retry of a commit stored with a digest as a replay mismatch. So before rolling back to such a version, turn this off, deploy, and let the commits already stored with digests settle, so that none is still being retried or read as a pending layer when the older version starts. `cf inspect conflicts` cannot check a read set stored as a digest, and reports how many it skipped. `false` or `0` turns it off; `true` or `1` keeps it on; any other value refuses startup. |
| `MEMORY_ROUTER_CONFIG_FILE` | _(empty)_ | A tracked private Mode A policy file ([routed Mode A](../specs/memory-v2/routed-mode-a.md)): version 1, deployment, private bind hostname/port, certificate/key paths, the shared directory, the epoch ledger and per-router allowlists. Its optional `limits` object sets the capacity the toolshed admits from routers (`RoutedHostLimits` in `runtime/memory/v2/routed-host.ts`): omitted fields retain defaults, `null` disables an individual quota, and a positive safe integer sets a custom quota. The object itself cannot be `null`; malformed or unknown limits fail startup. `limits.frameSlots` (default 150,000) bounds JSON values in a received frame, one slot per value with keys free, and must equal the router's `max_frame_slots`, including `null` to disable counting. The router advertises this value in `hello.ok.routerFrameSlots`; clients apply it to sends and receives, defaulting to 150,000 when the field is absent. A frame over an enabled cap closes the socket. Byte, depth and unambiguous-JSON checks remain enforced with a null slot cap. `limits.watchesPerSession` (default 2,048) bounds watch IDs and must match the router's `max_watches_per_session`, including `null`; `limits.viewsPerSession` defaults to 64. Exceeding either enabled session quota is refused for good. `limits.holdingsPerSession` defaults to 8,192 declared entries per frame; exceeding its enabled bound closes the socket. `limits.outputBytesPerSocket` (default 4 MiB, at most 8 MiB, `null` disables it) bounds output queued behind other output on one private socket; a message sent to a socket holding nothing is admitted up to 8 MiB regardless, and none over 8 MiB is sent. Retained output at half of it pauses reads and dispatch of further requests on that socket, released once retained output falls below a quarter of it, so a slow reader is back-pressured before a response can exceed the bound; output past the bound is refused as `queued-output` as before. With `null`, half and a quarter of the 8 MiB ceiling take that role. Size enabled watch quotas with `frameSlots`, since a session restores its whole watch set in one frame. Disabling router quotas alone leaves toolshed quotas enforced; disable both for a quota-free rehearsal. Changes take effect on restart. Whole-space syncs can exceed byte limits and need bounded delivery (infra#244). Empty: the private endpoint is disabled. |
| `MEMORY_DOCUMENT_CACHE_BUDGET_BYTES` | _(engine default, 128 MiB)_ | Byte budget of each space's decoded-document cache on the memory server, in encoded UTF-8 bytes of the documents as stored (expect a few times that in heap per active space; a Topics-board page load retains ~18 MB across ~13,300 documents). Caching a revision of a document drops the older revisions of it the cache holds (`superseded`), so the budget is spent on current documents rather than on the history of documents that change. A read at an older seq may add an older revision beside the newest, only while it fits without evicting anything, until a newer revision supersedes both. Least-recently-read eviction under a budget smaller than a corpus's working set serves nothing, so lower it only with `/api/health/stats` → `documentCaches` in view: `evictions` climbing for a space being read repeatedly means it no longer fits, and `patchReplays` far above `misses` means a document under a run of patch commits is being lost between the commits that write it, each one rebuilding it from its base or snapshot rather than from the revision before it. A document under patch commits adds one replayed row to `patchReplays` per commit even while it stays resident, so the ratio is the signal rather than the count. |
| `MEMORY_DOCUMENT_CACHE_MAX_ENTRIES` | _(engine default, 65536)_ | Entry cap of the same cache — the cardinality backstop beside the byte budget, kept well above any real working set (a Topics-board page load is ~13,300 documents). |
| `MEMORY_DOCUMENT_CACHE_TOTAL_BUDGET_BYTES` | _(server default, 256 MiB)_ | Bound across every space's document cache on the memory server this process hosts, held as documents are cached, least-recently-used space first. The per-space budget decides what one corpus may keep; this decides what the server keeps in total (one memory server per toolshed process, so in deployment: the process). `documentCaches.totalBudgetEvictions` on `/api/health/stats` counts what holding it has cost. |
| `MEMORY_UNTRUSTED_MESSAGE_SLOTS` | _(server default, 1000000)_ | The most slots one client message may stand for on the memory server: the places its values fill or leave absent, an array counting its length (holes included) and a record its members. A message past it is refused with `MessageTooLargeError` before it is read. It bounds the work one message can cost the server, so raise it only for a bounded operation that needs more and unset it afterwards. The server tells each client of a raised limit in its `hello.ok` (`messageSlots`), and a direct client holds its own requests to it, so it sends a commit that the default would have had it refuse unsent. It can only raise the default: a value below 1000000 refuses startup, because a client that does not read `messageSlots` sizes the parts it stages a watch set in by the default. Moving the source of a holder with thousands of members is one: its update sends one watch per member document, about 91,000 for a Topics board of 3,264 topics. |
| `RATE_LIMIT_TRUST_FORWARDED_FOR` | `false` | Set to `true` ONLY when a trusted reverse proxy that overwrites `X-Forwarded-For` sits in front of toolshed. Control-plane rate limiting keys on the real TCP peer by default. Enabling it without such a proxy makes the header client-controlled and the limiter a no-op; leaving it off behind a proxy collapses every caller onto one bucket. |
| `MEMORY_SERVICE_DIDS` | _(empty)_ | Comma-separated DIDs with implicit OWNER on every space. These identities may initialize ACLs but still cannot make an ordinary first write before genesis. |
| `MEMORY_DELEGATING_DIDS` | _(empty)_ | Comma-separated Ed25519 DIDs a person's own toolshed admits as delegating peers, in place of the memory router directory's toolsheds: the serving identities of the provider that person chose. Those peers read the spaces the toolshed holds, through sessions bound to each space's owner or as themselves, and change nothing: no served request, no store created by their open, no write. Requires server execution, `MEMORY_ACL_MODE=enforce`, directory storage and no `MEMORY_ROUTER_CONFIG_FILE`, and each DID must be an Ed25519 DID that is neither this toolshed's own identity nor in `MEMORY_SERVICE_DIDS`; the toolshed refuses to start otherwise. See `docs/specs/memory-v2/04-protocol.md` §4.3.13. |
| `SERVER_EXECUTION_SPACE_HOST_ORIGINS` | _(empty)_ | Comma-separated HTTP or HTTPS origins at which the serving loop reads a space its owner's home site table places there, each exact (`https://alice.toolshed.example:8443`) or with a first label of `*` (`https://*.toolsheds.example`, which allows every host under that suffix with the same scheme and port). The serving loop reads each such space at that toolshed, for reads alone, and reads a space the table places at any other origin through the route as before; unset, it reads no site table. Requires owner routing (`SERVER_EXECUTION_OWNER_ROUTING` on and `MEMORY_URL` set); the toolshed refuses to start with an entry that is not such an origin, or without the route. The toolshed hosting the spaces runs under its owner's own identity, which the serving loop checks before it signs a session open there, and sets `MEMORY_DELEGATING_DIDS` to this deployment's serving identities. See `docs/specs/server-side-execution/serving-loop.md`, "A space hosted by the owner's own toolshed". |
| `CF_MEMORY_FRAME_LOG` | _(unset)_ | Read by the memory **client** (`runtime/memory/v2/client.ts`), in every Deno process that opens one — `cf` is the usual one — and never in a browser. Path of a file it appends one JSON line per wire frame to, in both directions: the frame's type and uncompressed UTF-8 size; for a watch mutation, its roots and their selectors, each distinct selector written once as a separate `dir: "selector"` line and named by its hash after; for a commit, its operations and the shape of its read set, including how many reads assert a document absent; for a response or pushed sync, every document delivered with its size and its first twelve top-level keys — a key past that limit is not recorded, so its absence from the record says nothing about the document. It answers what a request carried and what came back, which neither the timing statistics nor the server's slow-query buffer record. [`debugging/profiling.md`](./debugging/profiling.md#what-the-client-sent-and-what-came-back) says how to read the file. |
| `CF_SLOW_QUERY_THRESHOLD_MS` | `100` | Operations slower than this land in `slowQueries` on `/api/health/stats`, with the per-operation root, read and upsert counts described in [`debugging/profiling.md`](./debugging/profiling.md#read-apihealthstats). A local investigation on a fast machine sets it lower — `0` records every operation — since the default leaves a 90 ms watch that delivered ten thousand documents invisible. The buffer holds the last hundred either way. |
| `CF_COMMIT_STORM_PER_MINUTE` | `120` | Commits to one space in the last sixty seconds, accepted and rejected together, at or over which the space is over the write-storm threshold. `commitRates` on `/api/health/stats` and the `storm` attribute of the `ct.memory.commits` counter report a storm once a space has stayed over it for `CF_COMMIT_STORM_SUSTAINED_SECONDS`; [`debugging/profiling.md`](./debugging/profiling.md#alerting-on-a-write-storm) says how to read and alert on them. |
| `CF_COMMIT_STORM_SUSTAINED_SECONDS` | `300` | How long a space has to stay over that threshold to be in a storm. A page load's burst of commits settles inside the default, and a loop does not. |

With ACL policy active, a fresh space is read-only until its space identity or a
configured service DID writes a valid ACL with a concrete OWNER. A populated
space that has never had an ACL remains authenticated-public READ/WRITE as a
temporary pre-launch compatibility rule; public access never includes OWNER.
Retracted, malformed, and ownerless ACLs fail closed.
Creating a space writes its genesis document in a session authenticated as a
key generated for that one commit: `{ [creator]: "OWNER" }` together with any
grants the creator chose, so a new space is private to its creator unless it
asked otherwise. After genesis the server refuses a session that generated key
signs, since it is no person's identity. A Home space's first open writes
`{ [user]: "OWNER" }`, and its key, being its user's identity, goes on signing.
The space's owner shares it afterwards with `cf acl set`, and
`cf acl set ANYONE WRITE` opens it to every authenticated principal. Legacy
named spaces carry `"*": "WRITE"` in their genesis document, and
`cf acl remove ANYONE` closes one (see
[tutorial chapter 10](../tutorial/10-identity-and-security.md#reading-and-changing-a-spaces-acl)).
Whatever writes the ACL must send it as a single whole-document replacement —
the server's admission rules for ACL commits are INV-12 and INV-13 in
[`docs/specs/memory-v2/09-invariants.md`](../specs/memory-v2/09-invariants.md).

---

## Sandbox service

Used by `/routes/sandbox/exec` to execute untrusted pattern code.

| Var | Default | Notes |
|---|---|---|
| `SANDBOX_SERVICE_URL` | `https://sandbox.stage.commontools.dev` | External sandbox executor. |
| `SANDBOX_TOOLSHED_URL` | _(falls back to `API_URL`)_ | Origin injected into sandboxes as `CF_API_URL` so they can call back to this toolshed. Anything but an HTTP or HTTPS origin refuses startup. A sandbox runs on another host, so `API_INTERNAL_URL` does not apply to it. The routes that require a first-party request proof accept requests naming its host (see [toolshed-access-control.md](../specs/toolshed-access-control.md)). |

The executor itself is not in this repo; the toolshed only forwards to
`SANDBOX_SERVICE_URL`. The service is `commonfabric/common-cluster` (Go): its
`node-agent` serves `/v1/sandboxes` and runs each sandbox as a gVisor container
on a per-node ZFS dataset. Its `runsc` is upstream gVisor's, from a pinned
`google/gvisor` release in common-cluster's `Dockerfile`, and the cluster is
provisioned by `commonfabric/infra` (Terraform).

---

## OpenTelemetry

Off by default; flip `OTEL_ENABLED=true` to start exporting.

| Var | Default | Notes |
|---|---|---|
| `OTEL_ENABLED` | `false` | |
| `OTEL_SERVICE_NAME` | `toolshed` | Also read by cf-harness, independently of `OTEL_ENABLED`, to name the service that launched it. |
| `OTEL_EXPORTER_OTLP_ENDPOINT` | `http://localhost:4318` | |
| `OTEL_TRACES_SAMPLER` | `always_on` | |
| `OTEL_TRACES_SAMPLER_ARG` | `1.0` | |

---

## Build info

| Var | Default | Notes |
|---|---|---|
| `TOOLSHED_GIT_SHA` | _(unset)_ | Explicit toolshed commit override, surfaced via `lib/build-info.ts`. Takes priority over the build-baked SHA for `/api/meta`. |
| `TOOLSHED_RELEASED_AT` | _(unset)_ | When this deployment released what it serves, as an RFC 3339 date-time with an offset, such as `2026-10-16T14:03:00Z`; any other non-empty value refuses startup, and so does a time more than five minutes ahead of the host's clock. Set by each deploy to the time of that deploy, a deploy of a commit already deployed included, and the same on every instance a deploy restarts ([Deploying a commit](deploying.md#a-deploy-states-when-it-happened)). The patterns route sends it beside every identity it advertises, in a `CF-Released-At` header, and `/api/meta` publishes it as `releasedAt`. A piece following a `system:` origin records it with the revision that adopts that source, moves it forward when a later release offers the same source, and is then not moved to an earlier release unless its running pattern cannot load and its history records no move to it from that release. Unset or empty: identities go out alone. A piece whose running source records no release time follows them by identity, and one whose source records a time takes an answer without one as an earlier release, under the same rule. |
| `COMMIT_SHA` | _(unset)_ | Source-run build metadata fallback. It lets `/api/meta` present the same `gitSha` field that a compiled toolshed obtains from baked metadata. On a compiled toolshed, baked metadata takes priority. The system-pattern updater does not consult this value. |

Set `COMMIT_SHA` to the Labs revision that describes a source checkout when you
want source-run metadata to match compiled-binary metadata. A parent start
script can export it once so toolshed and shell diagnostics describe the same
checkout; `scripts/start-local-dev.sh` defaults it to the checkout's HEAD. It is descriptive metadata, not update authorization; only stamp a
revision that actually describes the launched sources. The explicit
toolshed-only `TOOLSHED_GIT_SHA` override remains highest priority.

The compilation cache for compiled patterns is the content-addressed cell
cache (always on under an enforcing CFC mode; see
`runtime/runner/src/compilation-cache/cell-cache.ts`). The former
`COMPILATION_CACHE_*` env vars configured an earlier whole-bundle cache and no
longer exist.

---

## Runner diagnostics

Environment toggles read by `runtime/runner` when it starts. None of them
change what a traversal computes; they decide what it records about itself.
All are off by default, and each is read once, so a process picks up a change
to the environment only on restart.

A test therefore cannot switch one on by setting the variable. For doc-visit
diagnostics, call `setTraverseDiagnostics(true)` from
`runtime/runner/src/traverse.ts`, which overrides the variable for the process
and is read again at the start of every traversal; pass `undefined` to hand the
decision back to the environment. For captures, construct a
`TraverseCaptureRecorder` directly, as `traverse-replay.test.ts` does — the
variables only decide whether the module installs one of its own on startup.

| Var | Default | Notes |
|---|---|---|
| `CF_TRAVERSE_DIAGNOSTICS` | _(unset)_ | Set to exactly `1` to count, for each traversal, how many times it visited each doc and how many distinct doc-and-path pairs it reached. Only the slow-traverse warning reads those counts. Without this, that warning reports `uniqueDocs=0`, `uniquePaths=0`, and `topDocs=n/a`. It is off by default because the tracking builds a string and touches a `Map` and a `Set` on every schema visit, which is measurable on large traversals. |
| `CF_TRAVERSE_CAPTURE` | _(unset)_ | Path to write a traverse fixture to. Every `SchemaObjectTraverser.traverse()` call is recorded in order, along with the value of each doc it visited, and written to that path periodically and on unload. `runtime/runner/test/traverse-replay/replay.ts` replays a fixture against a read-only transaction; `runtime/runner/src/traverse-recorder.ts` documents the fidelity limits, of which the important one is that a doc written during the run replays with its earliest captured value. |
| `CF_TRAVERSE_CAPTURE_MAX` | `20000` | How many invocations one capture records before it stops. Anything that is not a finite number above zero falls back to the default. Read only when `CF_TRAVERSE_CAPTURE` is set. |

---

## Experimental flags

[`docs/development/EXPERIMENTAL_OPTIONS.md`](./EXPERIMENTAL_OPTIONS.md) is the
central registry of every experimental flag: what each gates, who added it, its
default, its planned end state, and its removal path, plus the propagation paths
(server / shell / CLI) and verification steps. Briefly:

- Server-side toggles take effect on restart.
- Server-authoritative flags propagate to clients not built alongside the
  server (cf among them) on their own: the server publishes its resolved
  posture on `/api/meta` and those clients adopt it at boot. An explicit
  `EXPERIMENTAL_*` still wins per flag, and `CF_ADOPT_SERVER_FLAGS=false`
  turns adoption off wholesale.
- The shell adopts the flags `SHELL_FLAG_SOURCES`
  (`runtime/runner/src/deployment-meta.ts`) gives the deployment, among them
  `serverExecution` and the view-scoped replication flags, from the toolshed
  that serves it, unless a build define pins them.
- Everywhere else — the shell's other flags included — the same env var must
  be set wherever the flag is read; shell-side that means a build-time define,
  so toggling requires a rebuild, and only the flags the shell defines can be
  toggled there at all; `runtime/shell/felt.config.ts` and
  `runtime/shell/src/lib/env.ts` say which.

The environment-backed flags (the only ones settable without editing code) are
declared once in `EXPERIMENTAL_ENV_VARS`
(`runtime/runner/src/runtime-presets.ts`), which is the authority; today
that is:

| Flag | Env var |
|---|---|
| `modernCellRep` | `EXPERIMENTAL_MODERN_CELL_REP` |
| `contentAddressedSchemas` | `EXPERIMENTAL_CONTENT_ADDRESSED_SCHEMAS` |
| `plainResultReceipts` | `EXPERIMENTAL_PLAIN_RESULT_RECEIPTS` |
| `computedCellIds` | `EXPERIMENTAL_COMPUTED_CELL_IDS` |
| `lazyMaterialization` | `EXPERIMENTAL_LAZY_MATERIALIZATION` |
| `readerSchemaPrecedence` | `EXPERIMENTAL_READER_SCHEMA_PRECEDENCE` |
| `serverExecution` | `EXPERIMENTAL_SERVER_EXECUTION` |
| `syncCidReferences` | `EXPERIMENTAL_SYNC_CID_REFERENCES` |

The runtime-only flags (`commitPreconditions`, the CFC enforcement dials) and the
storage, memory-protocol, and shell flags are documented in the registry. See it
for the complete list.

---

## Shell (browser)

Most shell config is **build-time**: esbuild injects defines in
`runtime/shell/felt.config.ts` and they become globals read by
`runtime/shell/src/lib/env.ts`. Browser-side changes require a rebuild.

| Build-time var | Runtime global | Default | Notes |
|---|---|---|---|
| `PRODUCTION` | `$ENVIRONMENT` (`"production"` if set, else `"development"`) | _(unset = dev)_ | Triggers minified bundle and disables sourcemaps. |
| `API_URL` | `$API_URL` | falls back to `location.origin` | Backend the shell calls. |
| `COMMIT_SHA` | `$COMMIT_SHA` | _(unset)_ | Surfaced for diagnostics and used by deployed shells to select the immutable `/builds/<sha>` worker asset graph. In development the explicit worker URL remains `/scripts/worker-runtime.js`. It does not authorize system-pattern updates. |
| `EXPERIMENTAL_*` (`MODERN_CELL_REP`, `COMPUTED_CELL_IDS`, `SERVER_EXECUTION`, `CONTENT_ADDRESSED_SCHEMAS`, `READER_SCHEMA_PRECEDENCE`) | `EXPERIMENTAL.<flag>` | _(unset)_ | Per-flag build-time values; changing one requires a rebuild. A flag `SHELL_FLAG_SOURCES` gives the deployment, `SERVER_EXECUTION` among them, takes the deployment's value where its define is unset. See experimental flags. |
| `SHELL_PORT` | _(server-only)_ | `5173` (from `ports.json`) | Dev server port. |

---

## CLI (`cf`)

The `cf` CLI is invoked via the launcher in
[`runtime/cli/launcher.ts`](../../runtime/cli/launcher.ts), which discovers
the labs checkout and dispatches to `runtime/cli/mod.ts`.

### Env vars

| Var | Default | Notes |
|---|---|---|
| `CF_IDENTITY` | _(none)_ | Path to identity keyfile. Required for the server-touching commands — `cell`, `piece`, `space recreate-root`, `wish`, `acl`, `exec` — against a remote toolshed. |
| `CF_API_URL` | _(none)_ | Toolshed URL. Required for the same commands as above. |
| `CF_SPACE` | _(none)_ | The space a command acts on, when `--space` is absent. Read by `cell`, `piece`, `space recreate-root`, `wish`, `acl` and `deps`. `check`, `fuse` and `ingest` take a space and do not read it. `--space` overrides it, and a written `--space` beside `--url` is still refused where an ambient one yields to the space the URL carries. A command that writes names the space it wrote to on stderr, which is what makes an ambient default safe to leave set. |
| `CF_INVOCATION_SESSION` | _(none)_ | Invocation session `cf piece call` scopes an invocation id to. Mint one per agent run with `cf invocation-session new`. Carried here rather than as `--invocation-session <id>` because the session is what makes a call's outcome unguessable, and an argument is readable in a process listing. |
| `CF_LOG_LEVEL` | `error` | `debug` \| `info` \| `warn` \| `error` \| `silent`. Also settable per-invocation with `--log-level`. |
| `CF_CLI_TRACE_TIMINGS` | `0` | Set to `1` for detailed timing traces. |
| `CF_SKIP_VERSION_CHECK` | _(unset)_ | Set to any non-empty value to skip the cf ↔ server version check. By default, server-touching commands compare this cf's commit (baked build metadata, or the checkout's HEAD for source runs) with the server's self-reported commit — the `gitSha` riding the `/_health` response the health check already fetches (same value as `/api/meta`) — and warn on stderr when they differ. Source runs grade the warning by git ancestry: cf newer than the server is the normal local-dev case and stays silent unless the command fails, where its note prints as neutral version context. Commit distance alone does not establish incompatibility or explain a failure. `cf piece call` suppresses the held note for confirmed unknown verbs, rejected payloads, and argument validation failures before dispatch; cf **older** than the server gets the loud OUTDATED warning immediately; diverged or unorderable pairs (including all compiled binaries, which carry no history) get the undirected wording immediately. |
| `CF_ADOPT_SERVER_FLAGS` | `true` | Set to `false` to keep this process on its own `EXPERIMENTAL_*` posture instead of adopting the one the toolshed publishes on `/api/meta`. A cf binary is installed independently of the server it talks to, so by default it takes the deployment's experimental flags and lets an explicit `EXPERIMENTAL_*` override them per flag; this turns the mechanism off wholesale when a deployment publishes something this client cannot run. The client still reads `/api/meta` for the memory URL it may name (`MEMORY_PUBLIC_URL`). Read by every client that is not built alongside its server — cf, the pieces controller behind a FUSE mount, the agents host. See [the flag registry](./EXPERIMENTAL_OPTIONS.md#clients-that-are-not-built-alongside-their-server). |
| `XDG_CACHE_HOME` | `~/.cache` | Where `cf` keeps the modules it compiles, under `common-fabric/compiled-modules`. A command that compiles a pattern for a space it connects to, such as `cf piece new` against a deployment that does not run the serving loop, compiles through that directory, so it reads what an earlier command compiled from the same source with the same compiler rather than compiling it again. On Linux, Deno keeps its own cache under this variable too. See [the CLI README](../../runtime/cli/README.md#where-a-piece-is-created). |
| `CF_CLI_INTEGRATION_USE_LOCAL` | _(unset)_ | Used by integration tests to dispatch through local source rather than a built binary. |
| `CF_LABS_ROOT` | _(unset)_ | Read by `bin/cf` only. Selects which labs checkout answers, overriding the nearest one walking up from the cwd. Must be a checkout (a directory with `runtime/cli/launcher.ts`) or `bin/cf` exits 2. Chooses the CLI, not the working directory. |

### Global args

| Arg | Notes |
|---|---|
| `--log-level <level>` | Equivalent to `CF_LOG_LEVEL`. |
| `--help`, `help` | Usage text. |

### Per-command args

`piece`, `acl`, `exec`, and `fuse` accept their own subcommand options
(`-i,--identity`, `-a,--api-url`, `-s,--space`, etc.). Use `cf <command> --help`
for the authoritative list — it's not duplicated here.

### Launcher args

Passed before the CLI args; rarely needed:

| Arg | Default | Notes |
|---|---|---|
| `--deno <path>` | system `deno` | Use a specific Deno binary. |
| `--labs-root <path>` | auto-detected from launcher location | Override the labs checkout root. |
| `--config <path>` | `<labs-root>/deno.jsonc` | Override the Deno config. |
| `--cli-entrypoint <path>` | `<labs-root>/runtime/cli/mod.ts` | Override the CLI entry. |
| `--cwd <path>` | `INIT_CWD` env or `process.cwd()` | Override the working directory passed to the CLI. |

---

## cf-harness

Environment reading for the harness lives in
[`runtime/cf-harness/src/cli.ts`](../../runtime/cf-harness/src/cli.ts), which
resolves the gateway, model, sandbox, and credential settings, and in
[`runtime/cf-harness/src/provenance.ts`](../../runtime/cf-harness/src/provenance.ts),
which reads the variables below.
[`runtime/cf-harness/README.md`](../../runtime/cf-harness/README.md) is the
reference for the full set.

### Provenance

Every request the harness sends to the LLM gateway says what caused it, so
gateway traffic can be read by the workload behind it. These variables govern
what it reports;
[`docs/features/gateway-request-provenance.md`](../features/gateway-request-provenance.md)
states the invariants.

| Var | Default | Notes |
|---|---|---|
| `CF_HARNESS_PRINCIPAL` | _(generated)_ | Declares the label naming this machine. Generated on first use and kept in `$CF_HARNESS_HOME/principal` otherwise. |
| `CF_HARNESS_INTEGRATION` | _(unset)_ | Set to `1` to report the invoker as `integration-test`. Nothing else reads it. |

The invoker is read from the environment rather than declared: `ENV=test`
marks the unit suite, `GITHUB_ACTIONS` or `CI` a continuous-integration run,
`OTEL_SERVICE_NAME` a service, and a Loom run manifest a Loom dispatch.
`CF_HARNESS_INTEGRATION` is the exception, declared by hand. A test run keeps
no principal, so it never writes to the harness home.

The harness also reads variables it does not define: `OTEL_SERVICE_NAME` for
the service that launched it, `ENV=test` to recognize the unit suite,
`GITHUB_ACTIONS` and `CI` for a continuous-integration run, and `CLAUDECODE` and
`CODEX_SANDBOX` for the coding-agent session it is running inside.

---

## Integration tests

[`runtime/integration/env.ts`](../../runtime/integration/env.ts) reads these
when you run `deno task integration`:

| Var | Default | Notes |
|---|---|---|
| `API_URL` | `http://localhost:8000/` | Toolshed under test. |
| `FRONTEND_URL` | `API_URL` | Override when testing the shell dev server directly (`http://localhost:5173`). |
| `HEADLESS` | `false` | Browser tests headless when `true`. |
| `PIPE_CONSOLE` | `false` | Pipe browser console output into the test runner. |
| `SPACE_NAME` | unset | A legacy space name, for a test that targets an existing space rather than creating one. Opening a name creates nothing, so the space must already exist. |

A test that needs a space of its own creates one with `createTestSpace` (or
`createLegacyTestSpace`, for a test of a legacy space name) from
`@commonfabric/integration`, and addresses it by the DID that returns.

Additionally, [`tasks/integration.ts`](../../tasks/integration.ts) sets
`CF_TEST_RECORDS_DIR` for each package to the run's spool, or to a scratch
directory of its own where the run has none. The package's tests write their
results there, and the run's closing summary is read from the results each
package wrote. Per-package `deno.jsonc` `integration` scripts expand
`$INTEGRATION_TEST_FLAGS`, which reaches them unchanged from the environment, to
forward extra `deno test` flags (e.g. `--filter`).

---

## Tasks

### Workspace root (`deno task <name>` from repo root)

| Task | What it does |
|---|---|
| `check` | Type-check all packages (`./tasks/check.sh`). |
| `test` | Run all package tests (`./tasks/workspace-tests.ts`). |
| `integration` | Run integration tests (`./tasks/integration.ts`). |
| `build-binaries` | Build all standalone binaries, build only the named targets passed after the task (`toolshed` or `cf`), or use the legacy `deno task build-binaries --cli-only` alias to build only `cf`. |
| `cf` | Run the CLI via the launcher. |
| `initialize-db` | Initialize the local development database. |
| `install-hooks` | Install git pre-commit hooks. |
| `profile` | Restart local dev with `--inspect-brk` for profiling. |
| `cf-profile`, `cf-inspect-brk`, `cf-profile-brk` | Profile / debug the CF CLI. |

### Toolshed (`runtime/toolshed`)

| Task | What it does |
|---|---|
| `dev` | Hot-reload server reading `.env` (`--watch`). |
| `production` | Server without `--watch`. |
| `test` | `ENV=test` with `.env.test`. |
| `llm-exercise` | Smoke-test configured LLM providers. |

### Shell (`runtime/shell`)

| Task | What it does |
|---|---|
| `dev` | Build against the cloud toolshed at `toolshed.saga-castor.ts.net`. Use this for shell-only work. |
| `dev-local` | Build against `http://localhost:$TOOLSHED_PORT`. **Use this for local dev** — `dev` points at the cloud backend. |
| `build` / `production` | Optimized build (`production` sets `PRODUCTION=1`). |
| `serve` | Serve pre-built `dist/` on `0.0.0.0:9099`. |
| `test`, `integration` | Test suites. |

### CLI (`runtime/cli`)

| Task | What it does |
|---|---|
| `cli` | Run the CLI via the launcher (handles cwd / config discovery). |
| `cli-no-pwd-override` | Run `mod.ts` directly without the launcher. |
| `test` | Unit tests. |
| `integration`, `fuse-integration`, `acl-integration` | Integration suites against a local toolshed. |

---

## Where defaults live

- **Numeric / boolean / string defaults**: in the Zod `.default(...)` clauses of
  the relevant `env.ts`.
- **URLs that vary per environment**:
  - `CFTS_AI_GATEWAY_URL` → `https://llm.stage.commontools.dev` (Tailscale-only).
  - `SANDBOX_SERVICE_URL` → `https://sandbox.stage.commontools.dev`.
  Both fall back gracefully when unreachable, but expect logs warning about
  the failed probes if you're off the corporate network.
- **`"implicit trust"`** appears as the development identity passphrase in two
  places (the identity a toolshed with `ENV=development` signs as when neither
  `IDENTITY` nor `IDENTITY_PASSPHRASE` is set, and the CLI dev recipe). They
  must match for toolshed and the CLI to share an identity in local dev.

---

## Common scenarios (quick recipes)

**External contributor, local dev, no LLMs needed:**
```bash
# Just defaults work. The gateway probe will warn but is harmless.
./scripts/start-local-dev.sh
```

**Local dev with Anthropic models only:**
```bash
# In runtime/toolshed/.env:
CFTS_AI_LLM_ANTHROPIC_API_KEY=sk-ant-...
CFTS_AI_GATEWAY_URL=""        # silence the off-Tailscale gateway probe
```

Name a registered Anthropic model explicitly in LLM requests. This setup has no
gateway candidate for the `default` alias.

**Local dev, on Tailscale, using the gateway:**
```bash
# Defaults are fine. CFTS_AI_GATEWAY_URL already points at stage.
# default prefers gateway:claude-sonnet-5 when it is registered.
```

**Production deploy:**
```bash
ENV=production
TOOLSHED_GIT_SHA=<deploy-sha>
TOOLSHED_RELEASED_AT=<time of this deploy, e.g. 2026-10-16T14:03:00Z>
# Provider keys, OAuth secrets, MEMORY_URL, etc. as appropriate.
```
