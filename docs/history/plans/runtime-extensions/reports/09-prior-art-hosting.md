---
status: historical
created: 2026-12-22
archived: 2026-12-22
reason: "Published facts on idle connections, WebAssembly engines and crypto, read on 2026-12-22."
---

# Prior art and numbers: sleeping importers, wasm engines, native crypto

Date of all lookups: 2026-12-22. "Raw" means I read the page or source text
itself. Figures I computed or estimated are marked **[computed]** or
**[estimated]**. I ran no benchmarks. Process sizes marked as our own were
measured on one production instance and come from [importer
operations](06-importer-operations.md).

## Conclusions first

1. **Idle sockets are cheap. The code behind them is not.** Public measurements
   put an idle connection at 4 KB of kernel memory plus roughly 4 to 27 KB in
   the process. A process per account costs 17 to 85 MB in our own measurement
   ([importer operations](06-importer-operations.md)). One machine holds a
   million idle plaintext WebSockets in about 15.5 GB. Tens of thousands is not
   a hard number for a host that owns the sockets.
2. **I found "host keeps the socket, code sleeps" as a general facility for
   inbound sockets only.** Cloudflare and Dovecot do it in production.
   Cloudflare does not support it for outbound sockets and says it needs "deep
   architectural changes". Importers need the outbound case, and I found no
   general implementation to copy.
3. **Keepalives decide how much protocol the host must own.** A fixed automatic
   reply works for plain WebSocket. It does not work for WhatsApp, whose
   keepalive is a new stanza every 20 to 30 seconds, encrypted with a
   per-connection counter. The host has to own the encrypted transport layer
   there, and not only TLS.
4. **Several services can wake us without a socket.** Gmail, Microsoft Graph,
   Drive, Calendar, Slack, GitHub, Linear, Notion, Stripe and Plaid send
   webhooks. Telegram user accounts can register a web push endpoint.
   MollySocket shows a Signal connection held by a process that has no
   decryption key.
5. **Do not keep suspended wasm instances.** Wasmtime cannot serialize a running
   stack and has no plan to. Durable execution systems replay a log or keep
   explicit state. Store importer state as rows, and create a fresh instance per
   wake (microseconds).
6. **The case against growing the trusted code is stronger than it was a year
   ago.** Wasmtime published 94 of its 118 security advisories in 2026. Seven
   were critical; five of those are in the Cranelift compiler. Pulley,
   Wasmtime's interpreter, still needs Cranelift and was affected by one of
   them. An interpreter that removes the compiler from the trusted code is Wasmi
   or similar, not Pulley.
7. **The 100x crypto ratio is real in two configurations and wrong in the
   rest.** It holds for AES-GCM without AES instructions (64x measured in
   Wasmtime), and for almost any primitive in an interpreter (150x to 830x).
   Elliptic curves, ChaCha20 and hashes compiled by Cranelift are about 1.5x to
   7x slower.

## 1. Holding sockets while code sleeps

### What platforms do

| Platform | Inbound socket survives sleep | Outbound | What is kept | Limits |
|---|---|---|---|---|
| Cloudflare Durable Objects | Yes (hibernation API) | **No** | See below | 32,768 sockets per object; attachment 16,384 bytes; one alarm per object |
| Dovecot `imap-hibernate` | Yes, IDLE connections move to one shared process | n/a | Socket plus enough state to recreate the session | Not on kqueue systems (2.3 docs) |
| Pushpin / Fastly Fanout | Yes, the proxy holds, the backend is plain HTTP | No | Channel subscriptions | Tested to 1 million HTTP connections, 8 cores, 32 GB |
| AWS API Gateway WebSocket | Yes, backend is called per message | No | Connection id | 10 min idle, 2 h maximum, neither adjustable |
| Fly Machines | Machine is suspended to a disk snapshot when the proxy sees no traffic | Not described | Whole VM memory | Resume takes "a few hundred ms" |
| Deno Deploy | No. A WebSocket that sends data, pings included, keeps the app alive | No | n/a | Idle stop after 5 s to 10 min |
| Erlang/Elixir | The process stays; it is small | Same | Heap and stack, 327 words (2.6 KB) for a new process | Memory |

Sources (raw): Cloudflare
[WebSockets](https://developers.cloudflare.com/durable-objects/best-practices/websockets/)
(2026-12-18), [state
API](https://developers.cloudflare.com/durable-objects/api/state/) (2026-09-30),
[lifecycle](https://developers.cloudflare.com/durable-objects/concepts/durable-object-lifecycle/)
(2026-10-30),
[alarms](https://developers.cloudflare.com/durable-objects/api/alarms/);
[Dovecot
hibernation](https://doc.dovecot.org/2.3/configuration_manual/hibernation);
[pushpin-c1m](https://github.com/fanout/pushpin-c1m); [AWS
quotas](https://docs.aws.amazon.com/apigateway/latest/developerguide/apigateway-execution-service-websocket-limits-table.html);
[Fly suspend](https://fly.io/docs/reference/suspend-resume/); [Deno Deploy
runtime](https://docs.deno.com/deploy/reference/runtime/); [Erlang
processes](https://www.erlang.org/doc/system/eff_guide_processes.html).

**Cloudflare in detail.** The object is removed from memory after 10 seconds
without events. The socket object in C++ survives; the JavaScript one does not.
Per sleeping socket, workerd keeps the URL, protocol, extensions, tags, the
serialized attachment and close flags (`HibernationPackage` in
[`web-socket.h`](https://github.com/cloudflare/workerd/blob/main/src/workerd/api/web-socket.h);
[`legacy-hibernation-manager.h`](https://github.com/cloudflare/workerd/blob/main/src/workerd/io/legacy-hibernation-manager.h),
raw). Protocol pings are answered by the runtime. For application keepalives the
object registers one request/response text pair, at most 2,048 characters each;
a frame equal to the request is answered natively and only a timestamp is
recorded. Any other frame runs the constructor again and then the message
handler. The replacement manager in the same repository is still an
unimplemented skeleton, so the design is being revised.

**Outbound.** The docs say: "Outgoing WebSockets do not hibernate." The feature
request is [workerd #4864](https://github.com/cloudflare/workerd/issues/4864).
Kenton Varda wrote on 2025-08-22 that they want it but it "requires some deep
architectural changes". It was still open on 2026-12-22. Since
[2026-06-19](https://developers.cloudflare.com/changelog/post/2026-06-19-outbound-connections-keep-dos-alive/)
an outbound connection keeps the object alive, for at most 15 minutes.

### Keepalives by protocol

| Protocol | Keepalive | Can the host do it without waking code? |
|---|---|---|
| Plain WebSocket | Ping/pong frames | Yes |
| WebSocket with fixed text | Equal frame, equal reply | Yes, with a registered pair |
| IMAP IDLE | Client re-issues IDLE at least every 29 min ([RFC 2177](https://www.rfc-editor.org/rfc/rfc2177.txt)) | Yes, if the host knows IMAP. Gmail ends sessions after about 24 h, or about 1 h with OAuth ([Google](https://developers.google.com/workspace/gmail/imap/imap-smtp)), so the host also needs token refresh and login |
| WhatsApp (whatsmeow) | A `w:p` query with a new id every 20 to 30 s, answer due in 10 s, sealed with an AEAD and a send counter ([`keepalive.go`](https://github.com/tulir/whatsmeow/blob/main/keepalive.go), [`noisesocket.go`](https://github.com/tulir/whatsmeow/blob/main/socket/noisesocket.go), raw) | Only if the host owns the Noise layer: two keys, two counters, and a ping template |
| Signal | [MollySocket](https://github.com/mollyim/mollysocket) (Rust) connects as a linked device "which doesn't have an encryption key" and forwards only "notifications present" | Yes. The holder needs credentials, not message keys |

At 25 seconds per ping, 10,000 WhatsApp accounts send 400 pings a second and
50,000 send 2,000 **[computed]**. That is trivial native work and would be
constant wake-ups if each ping ran guest code.

### Memory per idle connection

| Setup | Figure | Source |
|---|---|---|
| Kernel, per socket | about 4 KB, not visible in RSS | [Centrifugo, 2026-08-17](https://centrifugal.dev/blog/2026/08/17/tuning-idle-connections), measured |
| Go WebSocket, default | 27 KB (12.3 stacks, 12.7 heap), 200,000 connections | same |
| Go WebSocket, tuned | 10.9 KB at 200,000; 11.6 KB at 1,000,000 with 2.33 cores | same; the million run is a single run; the post does not mention TLS |
| Go, bare TCP | 3.7 to 3.9 KiB, up to 23,000 connections | [Segflow](https://segflow.github.io/post/million-idle-connections/) (Go 1.16) |
| Go TLS input buffer | Was held at record size while blocked in Read; released to a pool since commit `0d1836382f`, 2026-09-02 | [`conn.go`](https://github.com/golang/go/blob/master/src/crypto/tls/conn.go), raw. I did not check which release has it |
| rustls session, handshake peak | 13 KiB; 132 MiB for 10,000 | [ISRG, 2024-01-04](https://www.memorysafety.org/blog/rustls-performance/) |
| OpenSSL session, same test | 69 KiB; 688 MiB for 10,000 | same |
| rustls read buffer while idle | shrinks to 4,096 bytes | [`buffers.rs` 0.23.31](https://github.com/rustls/rustls/blob/v/0.23.31/rustls/src/msgs/deframer/buffers.rs), raw |
| OpenSSL with released buffers | saves about 34 KB; a Perl server went from 346 to 171 MB at 10,000 clients (17 KB each **[computed]**) | [public-inbox, 2019-06](https://public-inbox.org/meta/20190624025258.25592-44-e@80x24.org/) |
| IMAP with COMPRESS=DEFLATE | about 300 KB more per connection | [EmailEngine docs](https://learn.emailengine.app/docs/advanced/performance-tuning) |

BoringSSL has `SSL_set_shed_handshake_config` to free configuration after the
handshake (`ssl.h`, raw); I found no published number. I found **no published
idle figure for rustls with tokio**. My estimate for a native Rust holder is 15
to 30 KB per connection, kernel memory included: 4 KB kernel, 4 KB read buffer,
keys and connection state below the 13 KiB peak, and task and registry entries
**[estimated]**. It needs one measurement.

Large counts on one machine: WhatsApp 2,277,845 sockets on 24 cores and 96 GiB
with 27 GB free ([2012](https://blog.whatsapp.com/1-million-is-so-2011));
Phoenix 2 million on 40 cores and 128 GB
([2015](https://phoenixframework.org/blog/the-road-to-2-million-websocket-connections)).

### Limits for outbound connections

- **Ports.** The limit is per (source address, destination address, destination
  port). The Linux default range gives about 28,000 per tuple, a widened one
  about 64,000 (Segflow, above). More source addresses multiply it. Importers go
  to many destinations, so this matters only for one popular endpoint.
- **NAT.** AWS NAT gateways allow 55,000 simultaneous connections per address
  and unique destination, and drop connections idle for 350 seconds
  ([basics](https://docs.aws.amazon.com/vpc/latest/userguide/nat-gateway-basics.html),
  [troubleshooting](https://docs.aws.amazon.com/vpc/latest/userguide/nat-gateway-troubleshooting.html)).
  An IMAP IDLE of 29 minutes therefore needs TCP keepalives below 350 seconds.
- **Per account.** Gmail allows 15 simultaneous IMAP connections per account
  (secondary sources citing Google; I did not find Google's own page). Nylas
  holds two IDLE connections per account
  ([docs](https://developer.nylas.com/docs/provider-guides/imap)); EmailEngine
  says to count on two or more.
- **Reconnect storms.** EmailEngine recommends 3 to 5 seconds between account
  starts for 100 to 1,000 accounts, because a restart otherwise spikes CPU. At 3
  seconds, 1,000 accounts take 50 minutes. A host restart needs a plan for this.

**One address for many accounts.** I found no primary source that states a limit
or a flagging rule for WhatsApp, Signal or Google. What is documented:

- Telegram: "all accounts that log in using unofficial Telegram API clients are
  automatically put under observation" ([obtaining an
  api_id](https://core.telegram.org/api/obtaining_api_id)).
- Telegram API terms, section 1.5, prohibit using data obtained from Telegram
  for the "development, enhancement or deployment of artificial intelligence"
  ([terms](https://core.telegram.org/api/terms)). How this applies to a person's
  own messages is open.
- An operator of 1,000+ whatsmeow sessions on three servers says bans do not
  depend on the library ([discussion
  979](https://github.com/tulir/whatsmeow/discussions/979)).
- Beeper, with "millions of registered users", added connections made from the
  user's own device and plans to retire its cloud ([TechCrunch,
  2025-07-16](https://techcrunch.com/2025/07/16/beepers-all-in-one-messaging-app-relaunches-with-an-on-device-model-and-premium-upgrades/)).
  The stated reason is privacy, not cost or flagging.

Treat the shared-address risk as unknown, and ask the providers first.

**Sleeping too long also loses the session.** Signal unlinks a device after 45
days without use, and WhatsApp logs out linked devices when the phone is unused
for 14 days (search results quoting
[Signal](https://support.signal.org/hc/en-us/articles/360007320551) and
[WhatsApp](https://faq.whatsapp.com/378279804439436/); I could not load the
pages).

## 2. How services deliver changes

| Service | Without a socket | Lifetime and renewal | Notes |
|---|---|---|---|
| Gmail | `watch` through Pub/Sub | Call again within 7 days; daily recommended | Carries only a history id. At most one event per second per user; more are dropped, and delivery can fail, so also poll ([docs](https://developers.google.com/workspace/gmail/api/guides/push)) |
| Google Calendar | HTTPS channel | 7 days by default; no automatic renewal ([docs](https://developers.google.com/workspace/calendar/api/v3/reference/events/watch)) | No content in the message |
| Google Drive | HTTPS channel | 1 hour by default; at most 1 day for `files`, 7 days for `changes` ([docs](https://developers.google.com/workspace/drive/api/guides/push)) | |
| Microsoft Graph | Subscriptions | Outlook mail, events, contacts: under 7 days, or under 1 day with content. OneDrive: under 30 days. Teams chat messages: 3 days. Presence: 1 hour ([docs](https://learn.microsoft.com/en-us/graph/api/resources/subscription)) | |
| Slack | Events API | None | Answer within 3 s; 3 retries; 30,000 events per workspace, app and hour. Socket Mode allows 10 connections and is not allowed in the public Marketplace ([1](https://docs.slack.dev/apis/events-api/), [2](https://docs.slack.dev/apis/events-api/using-socket-mode)) |
| GitHub | Webhooks | None | **No automatic redelivery** ([docs](https://docs.github.com/en/webhooks/using-webhooks/handling-failed-webhook-deliveries)) |
| Linear | Webhooks | None | 5 s; retries after 1 min, 1 h, 6 h ([docs](https://linear.app/developers/webhooks)) |
| Notion | Webhooks | Not checked | Content updates are aggregated and delayed ([docs](https://developers.notion.com/reference/webhooks)) |
| Airtable | Webhooks | 7 days, extendable by a refresh call ([docs](https://airtable.com/developers/web/api/webhooks-overview), from search results) | |
| Stripe | Webhooks | None | Retries for 3 days; order not guaranteed ([docs](https://docs.stripe.com/webhooks)) |
| Plaid | Webhooks | None | 10 s; retries for 24 h, then lost; poll as a fallback ([docs](https://plaid.com/docs/api/webhooks/)) |
| Telegram bot | Webhook or `getUpdates` | None | Updates kept 24 h ([docs](https://core.telegram.org/bots/api)) |
| Telegram user | MTProto socket, **or** `account.registerDevice` with type 10 (web push) or 4 (PUT to an HTTPS endpoint) | Repeat registration at least every 24 h | The client then connects and fetches ([docs](https://core.telegram.org/api/push-updates)) |
| WhatsApp user | Socket. whatsmeow contains FCM, APNs and web push registration, marked "generally not necessary" ([`push.go`](https://github.com/tulir/whatsmeow/blob/main/push.go)) | Unknown | Untested idea: disconnect and wait for a push |

The consistent rule across these documents: **a webhook is a hint that something
changed. It can be lost, duplicated, delayed or out of order. Correctness comes
from a cursor and a slow poll.** EmailEngine polls every 10 minutes when no
notification arrives, for Gmail and Graph; for 10,000 Graph accounts it gives
about 17 requests a second.

Google requires an annual third-party security assessment for apps that move
restricted data (Gmail) through a server
([docs](https://developers.google.com/identity/protocols/oauth2/production-readiness/restricted-scope-verification)).

### How connector companies structure code

| | Form | Size per connector | State between runs |
|---|---|---|---|
| Airbyte | 525 of 621 sources are built on a YAML manifest; 473 of them (76%) have no code, and 52 add a Python `components.py`; 44 Python, 20 mixed, 22 JVM, 10 unclassified **[computed]** | Manifest: median 35 KB, 90th percentile 162 KB (schemas included). Python: median 18 KB | An opaque JSON state blob, written and read only by the source ([protocol](https://docs.airbyte.com/platform/understanding-airbyte/airbyte-protocol)) |
| Pipedream | JavaScript components, 4,501 source files **[computed]** | Median 1.0 KB, 90th percentile 2.2 KB, sharing per-app modules | Not checked |
| Nango | TypeScript functions, run on a schedule or when a webhook arrives | Not measured | A typed checkpoint the function saves after each batch; records go to a cache, consumers read changes by cursor ([docs](https://nango.dev/docs/guides/syncs/checkpoints)) |
| Nylas | One hosted engine | Not public | About 100 accounts per Python process with gevent ([blog](https://www.nylas.com/blog/billions-of-emails-synced-with-python/), undated) |
| Composio | Hosted triggers, webhook where possible, otherwise polling every 2 min by default ([docs](https://docs.composio.dev/docs/triggers)) | Not public | Not described |
| Merge | Hosted, scheduled sync | Not checked | Not checked |

Airbyte and Pipedream counts are mine, from the GitHub tree API on 2026-12-22,
by file path and size.

What transfers: about three quarters of a large catalog need no code beyond a
description of requests, pagination, cursor and schema. The connector itself
never holds state between runs. The hard cases for wasm or native code are the
few with their own wire protocol.

## 3. Bridges at scale

Published figures are thin, and I found **no measured memory per account from
Beeper or the mautrix project**.

| Host | Figure | Quality |
|---|---|---|
| WAHA, browser engine | 10 sessions 2.5 GB; 50 sessions 20 GB (250 to 400 MB each **[computed]**) | Vendor table, "approximate" ([post](https://dev.to/waha/waha-scaling-how-to-handle-500-whatsapp-sessions-3fie)) |
| WAHA, Node protocol engine | 50 sessions 4 GB; 500 sessions 30 GB (60 to 80 MB each) | same |
| Waxum (Rust) | 500+ sessions in about 20 MB resident, so about 40 KB each | One author's claim, no method ([post](https://dev.to/abdulm/waxum-the-fastest-whatsapp-rest-api-gateway-500-sessions-in-20mb-ram-written-in-rust-2e43)) |
| whatsmeow in shared processes | 1,000+ sessions on 3 servers, "predictable and low" | One operator, no number |
| signal-cli, whatsmeow and gmessages in CFS | 73 to 85, 19 and 17 MB of footprint per process | Our own measurement, [importer operations](06-importer-operations.md) |

The mautrix project moved in the same direction we are considering. Bridges were
strictly one per process; the 2024 rewrite ("megabridge") lets one process run
many instances, and "megahungry" does the same for Beeper's homeserver ([Tulir
Asokan, 2024](https://mau.fi/blog/2024-h1-mautrix-updates/)).

Between a Node or Python client at 60 to 80 MB and a claimed 40 KB in Rust there
is a factor above 1,000. Even at 1 MB per account the process model is beaten by
20 to 80 times. The lower end is not needed for the design to work.

## 4. WebAssembly engines embedded in Rust

### Engines

| Engine | Execution | Source size, tests excluded by path **[computed]** | Notes |
|---|---|---|---|
| Wasmtime | Cranelift (optimizing), Winch (baseline), Pulley (interpreter) | Runtime crate 5,058 KiB (component model 1,237 of it), shared `environ` 1,593, Pulley 371, WASI crates 2,196. Compiler: Cranelift codegen 7,369, wasm translation 1,339, Winch 1,108 | Long-term releases every 12th version, 24 months |
| Wasmi | Interpreter, own register bytecode | All crates 2,085 KiB | Two public audits (2023, 2024). API resembles Wasmtime's |
| WAMR | Interpreter, AOT through LLVM, JIT | Interpreter 1,834 KiB, common 808, AOT runtime 559 | C. Binary 56 to 59 KB for the interpreter. Left the Bytecode Alliance in July 2026 |
| Wasmer | Singlepass, Cranelift, LLVM | `lib/*` 10,277 KiB | |
| wasm2c | Translate to C, compile with Clang | C writer 196 KiB, runtime 86 | Firefox ships graphite, expat, hunspell, ogg, woff2 and soundtouch this way through RLBox ([docs](https://searchfox.org/firefox-main/source/security/rlbox/docs/index.md)) |

Sizes are bytes in the GitHub trees on 2026-12-22 and exclude dependencies such
as `wasmparser` and `regalloc2`. A Wasmtime library built without a compiler was
2.1 MB, and 698 KB after size tuning (2024-12-12,
[docs](https://docs.wasmtime.dev/examples-minimal.html)).

### Costs

- **Instantiation:** 5 microseconds for SpiderMonkey.wasm, down from 2 ms, with
  copy-on-write memory and lazy setup ([Bytecode Alliance,
  2022-09-06](https://bytecodealliance.org/articles/wasmtime-10-performance)).
  Fastly's Lucet reported under 50 microseconds and "a few kilobytes" of
  overhead.
- **Compilation:** I found no primary figure per megabyte. Frank Denis reports
  about 50 ms per libsodium test module in Wasmtime 48, or about 10 ms using all
  cores, against about 2 s for wasm2c
  ([2026-12-15](https://www.00f.net/2026/12/15/clever-wasm-libsodium-benchmark/)).
  Compiled code is shared by all instances of a module, so it is a cost per
  importer type, not per account.
- **Memory of a live instance:** one 2020 user report of 125 KB per tiny
  instance
  ([Zulip](https://bytecodealliance.github.io/zulip-archive/stream/217126-wasmtime/topic/Limits.20on.20number.20of.20instances.20and.20modules.html)).
  In practice the guest's own heap dominates, and a Go or JavaScript guest
  brings its runtime with it. Async calls reserve a 2 MiB stack each by default
  (reserved, not resident).
- **A hard limit:** the default 4 GiB reservation per linear memory allows at
  most about 32,000 pooled memories in a 47-bit address space
  ([docs](https://docs.wasmtime.dev/api/wasmtime/struct.PoolingAllocationConfig.html)).
  Tens of thousands of permanently live instances run into this unless
  `max_memory_size` is lowered.
- **Speed:** Pulley is "~10x" slower than native or Cranelift, and compiling to
  its bytecode takes about as long as compiling to machine code
  ([docs](https://docs.wasmtime.dev/examples-pulley.html)). RippleX found Wasmi
  faster than both Pulley and Winch for short contracts under load, possibly
  because loading dominated
  ([2025-12-01](https://dev.to/ripplexdev/xrpl-programmability-wasm-runtime-revisit-2ak0)).
- **Interruption:** epochs cost about 10% and are not deterministic; fuel is
  deterministic and costs more
  ([docs](https://docs.wasmtime.dev/examples-interrupting-wasm.html)).
  Signal-based bounds checks need a process-wide SIGSEGV handler; without them
  code runs up to 2x slower (`Config::signals_based_traps`).
- **Async:** WASI 0.3 was ratified on 2026-06-11, and Wasmtime 46 enables
  component-model async by default
  ([post](https://bytecodealliance.org/articles/WASI-0.3)).

### Precompiled modules

`Module::deserialize` is `unsafe`. The artifact is "only lightly validated", and
arbitrary input can "trivially be used to execute arbitrary code"
([docs](https://docs.wasmtime.dev/api/wasmtime/struct.Module.html)). Compiling
elsewhere therefore moves the compiler out of the server binary, not out of the
trusted code: its output runs in the server's address space. The server also has
to authenticate artifacts (sign them, or compile and store them itself). Pulley
bytecode has the same property.

### Security history

From the GitHub advisory list of `bytecodealliance/wasmtime`: 118 published, by
year 4, 8, 4, 4, 4 and 94 (2021 to 2026) **[computed]**. The jump starts with a
three-week LLM-assisted search by the maintainers in spring 2026, which found 11
of the 12 advisories of 2026-04-09
([post](https://bytecodealliance.org/articles/wasmtime-security-advisories)). I
infer that later tooling explains most of the rest. Many of the defects were
there earlier; it does not show that Wasmtime is worse than engines that were
searched less.

Critical ones, seven of them from 2026:

| Date | CVE | Part |
|---|---|---|
| 2021-05 | CVE-2021-32629 | Cranelift |
| 2023-03 | CVE-2023-26489 (9.9) | Cranelift, x86-64 |
| 2026-04 | CVE-2026-34971 | Cranelift, aarch64 |
| 2026-04 | CVE-2026-34987 | Winch |
| 2026-10 | CVE-2026-115384 | Component model async: native stack overflow |
| 2026-10 | CVE-2026-115889 (9.9) | Cranelift, all targets |
| 2026-10 | CVE-2026-115893 (9.9) | Cranelift, aarch64, present since 2020 |
| 2026-12-04 | CVE-2026-147383 (9.8) | Cranelift, "all ISAs … including the Pulley interpreter" |
| 2026-12-04 | CVE-2026-147386 (9.8) | Cranelift |

A further high-severity Winch escape was published on 2026-12-17
(GHSA-pjcp-54pf-p75p). Roughly half of the 2026 advisories concern the component
model, its async support or the WASI host crates (my reading of the titles).

Others, same method: Wasmi has 3 in total: an out-of-bounds write in 2024
(critical), a use after free in 2025 (high), a SIMD decoding error in 2026-11
(high). WAMR has 17, two critical in 2026. Wasmer has 26, 24 of them from
October and November 2026, one critical in Singlepass.

Consequences:

- **Pulley does not shrink the trusted code much.** Cranelift still produces its
  bytecode, and a wrong translation gives raw memory access. It does remove
  native code generation at run time.
- **Wasmi removes the compiler** and has a much smaller codebase, but its bugs
  are of the same class, and it has had less scrutiny.
- **Core modules with our own narrow host interface** avoid the component model
  and WASI crates, where many of the 2026 problems are.
- **Who writes the module matters.** Most of the critical Cranelift bugs need a
  crafted or enormous function. If all modules are ours and built in CI, an
  attacker first has to take over a guest through hostile input and then finds
  only the code we shipped. That is my inference; the CVE-2026-147386 text warns
  that size limits "are not reliable" against malicious modules.

### Verification

- Cranelift's instruction-lowering rules were verified in Crocus (ASPLOS 2024)
  and its OOPSLA 2025 follow-up, which covers nearly all aarch64 rules reachable
  from core wasm
  ([paper](https://www.contrib.andrew.cmu.edu/~bparno/papers/arrival.pdf), from
  search results). The April 2026 aarch64 bug was in a rule changed after the
  model was last updated; the updated model finds it. The later critical bugs
  are index and offset overflows outside those rules (my reading).
- VeriWasm checks compiled x86-64 output for isolation, which is the idea that
  would remove a compiler from the trusted code. It was built for Lucet, which
  is retired; I found an open porting issue (#6090, 2023) and no evidence of a
  finished port.
- RLBox plus wasm2c trusts Clang, which is already trusted for any native
  library.

### Suspending an instance to disk

- **In the middle of a call: no.** Alex Crichton, 2026-02-07: "extremely
  difficult … At this time we don't have plans to support it"
  ([Zulip](https://bytecodealliance.github.io/zulip-archive/stream/206238-general/topic/WASM.20Snapshotting.20and.20Resumability.html)).
- **Between calls: possible but limited.** Save linear memory and globals. Wizer
  does this and writes a new module; tables and host references are not covered.
  A snapshot is tied to the exact module version, and it contains whatever
  secrets the guest had in memory.
- **Golem** (durable wasm) records an operation log and replays it. For
  long-lived agents, or incompatible updates, it asks the program for
  `saveSnapshot` and `loadSnapshot`; the default serializes fields as JSON
  ([docs](https://learn.golem.cloud/v1.5/how-to-guides/ts/golem-custom-snapshot-ts)).
  A system built on this idea ended up needing explicit application state.

## 5. Crypto

### Measurements

Receiving QUIC in Wasmtime 49, Ryzen 9 5900X, 1,500-byte MTU, crypto CPU only
([arXiv 2611.01989](https://arxiv.org/abs/2611.01989), 2026-11-01). Ratios
computed.

| Build | AES-128-GCM, ms/GiB | vs `ring` | ChaCha20-Poly1305, ms/GiB | vs `ring` |
|---|---|---|---|---|
| Wasm, no SIMD | 11,768 (91 MB/s) | **64x** | 3,403 (316 MB/s) | 6.9x |
| Wasm, hand-written SIMD | 6,423 | 35x | 2,004 | 4.0x |
| Same code, native, no AES instructions | 5,404 | 29x | 1,804 | 3.6x |
| Native Rust with AES-NI and AVX2 | 534 | 2.9x | 976 | 2.0x |
| Native `ring` | 184 (5.8 GB/s) | 1x | 495 | 1x |

Most of the AES gap is the missing CPU instruction. The same code outside wasm
is already 29x slower.

libsodium suite, native built for the host CPU:

| Configuration | Slowdown | Source |
|---|---|---|
| Wasmtime 46, plain wasm, geometric mean | 2.41x | [Denis, 2026-06-23](https://www.00f.net/2026/06/23/webassembly-runtimes-2026/) |
| Wasmtime 46 with SIMD and wide arithmetic | 1.46x | same |
| Wasmtime 48, another CPU, all features | just under 2x | [Denis, 2026-12-15](https://www.00f.net/2026/12/15/clever-wasm-libsodium-benchmark/) |
| Single tests in Wasmtime 48: ChaCha20-Poly1305 2.3x, Argon2id 2.5x, SLH-DSA with SHA-2 5.0x, AEGIS-128L (AES rounds) 9.9x | | same |
| **Interpreted** (clever-wasm 0.1.0): scrypt 151x, ChaCha20-Poly1305 188x, Argon2id 220x, SLH-DSA 508x, AEGIS-128L 831x | | same |

For 128-bit integer code such as X25519 and Ed25519, the wide-arithmetic
proposal gives 2 to 7 times slower than native without the new instructions
([overview](https://github.com/WebAssembly/wide-arithmetic/blob/main/proposals/wide-arithmetic/Overview.md)).
I found no separate published X25519, Ed25519 or SHA-256 table for Wasmtime
against native code with SHA instructions; SLH-DSA is the closest stand-in for
SHA-256.

### Where 100x is plausible

- AES-GCM in compiled wasm against AES instructions: 64x at packet size. Larger
  records and wider AES units would raise it to about 100x **[estimated]**.
- Any primitive in an interpreter: 150x to 830x. The interpreter measured is a
  new one, neither Wasmi nor Pulley. With Pulley's 10x, ChaCha20 would be about
  70x and AES-GCM about 640x behind `ring` **[estimated]**.
- Not plausible for curves, ChaCha20 or hashes compiled by Cranelift.

What this means for importers: at 91 MB/s, one megabyte costs 11 ms even in the
worst compiled case **[computed]**. Text messages do not need native crypto for
speed if modules are compiled. Media, backfills and any interpreted design do.
The stronger reasons for native are key custody and timing.

### Interfaces and timing safety

- **wasi-crypto** is still phase 1 in the [proposal
  list](https://github.com/WebAssembly/WASI/blob/main/docs/Proposals.md).
  Wasmtime removed its implementation in August 2023 ([PR
  6816](https://github.com/bytecodealliance/wasmtime/pull/6816)). The repository
  is active again (WIT version 0.12.0, 2026-12-15) and now lets a host support a
  subset. It is worth reading for its handle design, not for adoption.
- **WebCrypto** in Workers includes X25519, Ed25519 and a constant-time compare.
  Its shape costs speed: whole message in memory, a promise per call, always a
  new output buffer. Denis measured pure-wasm HiAE beating hardware AES-GCM
  through WebCrypto on Cloudflare for that reason
  ([2026-12-21](https://www.00f.net/2026/12/21/beating-hardware-accelerated-encryption-with-plain-old-webassembly/)).
  Our calls should work in place on guest memory and accept batches.
- **Timing.** The constant-time wasm proposal has not become part of the
  standard, and compilers may add branches. Research on a constant-time Wasmtime
  exists ([arXiv 2311.14246](https://arxiv.org/abs/2311.14246)). The QUIC
  authors say it is "unverified" whether their constant-time code survives
  compilation. Native calls with key handles avoid the issue, and the guest
  never sees the key.

## 6. Durable execution systems

| System | State of a sleeping flow | Timers and signals | Code changes while asleep |
|---|---|---|---|
| Temporal | Event history; at most 51,200 events or 50 MB, warning at 10,240 or 10 MB ([limits](https://docs.temporal.io/workflow-execution/limits)) | Server-side | Replay must produce the same commands; patch markers or versioned workers |
| Restate | Journal of steps | Server-side | Runs finish on the immutable deployment they started on. Docs: avoid handlers that last days; break the work into delayed calls ([versioning](https://docs.restate.dev/services/versioning)) |
| Inngest | Saved step results by step id | Server-side | Resumes in the **current** code; a changed id is a new step ([docs](https://www.inngest.com/docs/learn/versioning)) |
| DBOS | Postgres checkpoints; suspended sleeps use no resources (Enterprise Extensions) | In Postgres | Patch statements, or recover only on a compatible version ([docs](https://docs.dbos.dev/architecture)) |
| Golem | Operation log, optional snapshot | Host | Replay, or save and load functions for incompatible versions |

All of them pay a versioning cost for keeping a suspended program. The cheapest
answer is Restate's advice and Inngest's model: short handlers, explicit state,
current code on every wake. An importer fits this well, since its position is a
cursor and its session state is a small blob. For us that is rows plus an event
handler, with the schema migration the runtime already needs.

## 7. Memory per sleeping importer

| Design | Per importer | 10,000 | 50,000 | Basis |
|---|---|---|---|---|
| OS process | 17 to 85 MB; 250 to 400 MB with a browser | 170 to 850 GB | 0.9 to 4.3 TB | Our own measurement ([importer operations](06-importer-operations.md)); WAHA for the browser |
| Green thread with live client state | 15 KB for connection and loop alone (Centrifugo tuned plus kernel); 40 KB claimed for whole Rust sessions; 60 to 80 MB for Node sessions | Connection and loop, or a claimed whole Rust session: 0.15 to 0.4 GB. With library state: 1 to 20 GB. Node: 600 to 800 GB | 0.75 to 2 GB. With library state: 5 to 100 GB. Node: 3 to 4 TB | Weak in the middle. **[estimated]** 0.1 to 2 MB for a Rust or Go client with its library state |
| Live wasm instance per account | At least 125 KB (one 2020 report) plus the guest heap | above 1.25 GB | above 6 GB, and past the 32,000 default pool limit | One source |
| Socket held by the host, state in the database | 15 to 30 KB **[estimated]**, including kernel memory; add under 1 KB for an inner encrypted transport | 0.15 to 0.3 GB | 0.75 to 1.5 GB | Centrifugo, ISRG, rustls source; needs our own measurement |
| Webhook only | No memory; one row (cursor, subscription id, expiry) | 0 | 0 | Cost is renewal: 10,000 daily renewals are 0.12 per second **[computed]** |

Totals are **[computed]** from the per-importer column. IMAP compression would
add 300 KB per connection to any socket design, so it should be off.

## 8. How sure I am

**Robust** (several independent sources, or a specification or source code):

- Idle sockets cost kilobytes; a process per account costs tens of megabytes.
- Hibernation for inbound sockets works in production; Cloudflare says it does
  not offer it for outbound ones.
- Webhooks need a cursor, renewal and a fallback poll.
- Most connectors are declarative; the code-heavy minority is small.
- `Module::deserialize` requires trusted artifacts, and Pulley depends on
  Cranelift.
- Wasmtime had several critical compiler bugs in 2026, and more should be
  expected.
- A running wasm stack cannot be saved with today's engines.
- AES needs hardware instructions, whatever the sandbox; interpreted crypto is
  two to three orders of magnitude slower.
- Systems with long-sleeping flows either pay for versioned replay or keep
  explicit state.

**Resting on one source:**

- 4 KB of kernel memory per socket and 11.6 KB per connection at one million
  (Centrifugo).
- 64x for AES-GCM and 6.9x for ChaCha20 (one preprint, one CPU).
- The interpreter ratios (one blog post, one young engine).
- 5 microseconds for instantiation (the vendor's 2022 post).
- 125 KB per live instance (2020 chat message).
- 40 KB per WhatsApp session in Rust (self-published). Do not plan on it.
- 300 KB per compressed IMAP connection (EmailEngine).

**Not found or not checked:** idle memory of rustls with tokio; Beeper's memory
per account; any provider's rule about many accounts on one address; whether
WhatsApp web push can replace the socket; compile time per megabyte; host-call
cost for small crypto operations; Merge's internals; Nango's code sizes.

**Measurements worth making before a design is fixed:** (1) resident and kernel
memory for 10,000 idle rustls client connections; (2) AES-GCM,
ChaCha20-Poly1305, SHA-256 and X25519 as host calls, in Cranelift and in Wasmi,
at 256 bytes, 4 KB and 1 MB; (3) memory of one whatsmeow or Rust WhatsApp client
per account inside a shared process.
