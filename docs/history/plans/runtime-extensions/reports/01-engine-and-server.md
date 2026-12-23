---
status: historical
created: 2026-12-22
archived: 2026-12-22
reason: "What the engine and server offered for timers, inbound events, idle instances and foreign code on 2026-12-22."
---

# Engine and server: long-lived, externally triggered and background work

Read at labs `c0eef4fdc2` (origin/main, 2026-12-22). Paths are relative to
`runtime/core/` unless they start with `docs/` or `base/`. Clause ids refer to
`docs/specs/compiled-row-runtime/`. Nothing was built or run for this report.
Each claim is marked **built**, **spec only** (a clause or IR form exists and
the server does not act on it), or **absent**.

## Conclusion

1. **Every event enters through an authenticated session or is a consequence of
   one.** There is no webhook route, no schedule, and no connector that can
   start an event. A connector only answers a request that a pattern made.
2. **Scheduled wake is the cheapest gap to close.** The plan IR has the trigger,
   the verifier accepts it, the catalog has a durable deadline table, and a
   server thread already wakes spaces from it. Three connections are missing:
   source syntax, a writer for the deadline, and firing a rule after the wake.
3. **Idle spaces are close to free, but only if nothing is subscribed to them
   and no request is in flight.** An external importer process that keeps a
   WebSocket subscription open prevents parking and costs about 1.3 MiB and 12
   file handles. So do not hold one subscription per importer. Hold the upstream
   socket in the host and enter an event only when data arrives.
4. **Rules are the wrong tool today for processing imported rows.** `once` is
   the only general rule an author can write. Any applied event on an instance
   that contains one makes the server re-evaluate that rule's whole query, and
   each firing is a separate commit, at most 64 per second per rule and label
   class. There is no cursor, batch, minimum interval or debounce.
5. **A rule's query that exceeds its fuel is skipped without an error.** The
   scan is then recorded as delivered. This matters before anyone puts `once`
   inside a `map` over a large collection.
6. **Author-supplied wasm has no place to run, and none should be added to the
   core.** The closest existing form is the compiler's confined child process. A
   wasm module behind the existing connector interface, run in such a process,
   would leave the trusted base as it is stated today.
7. **OAuth is absent, and a pattern cannot implement it.** Credentials are a
   static bearer token in a file read at startup, the destination must be a
   loopback address, and the result of a mutating request is not returned to the
   pattern.

## 1. Effects and connectors

### What exists

| Piece | State | Where |
| --- | --- | --- |
| Connector interface: in-process Rust trait, one request to one response, optionally in chunks | built | `server/src/connectors/mod.rs:45` (`Frame`), `:59` (`Reply`), `:66` (`Connector`), `:94` (`Registry`) |
| HTTP connector | built | `server/src/connectors/http.rs` |
| POST wrapper with a fixed path | built | `server/src/launch/sinks.rs:56` |
| Model connector (JSON POST, optional schema and stream) | built | `server/src/connectors/model.rs` |
| Harness connector (delivery is a row in a request instance, with leases) | built, but only tests bind it | `server/src/connectors/harness.rs:204`; callers `server/tests/support/harness_delivery.rs:301` and `harness/cf-harness/tests/worker/stock.rs:559` |
| File upload and fetch | built as HTTP routes, not as a connector | `server/src/http.rs:1214-1215` |
| Binding a sink as a row made by the installing principal (EFFECT-1) | spec only | bindings come from `server.json` |
| Payer for a demand-driven request (EFFECT-53) | partly built: always the installer | `server/src/directory/application/demand.rs:79` |
| OAuth connection or token refresh | absent | `24-surfaces.md:363`, `:400` ("Not served") |

`cf serve` builds its directory with the configured HTTP, POST and model sinks
only (`server/src/launch.rs:277`). I found no production call to
`register_harness`, so on this evidence `agent()` compiles but its sink cannot
be bound in a stock deployment. I did not check it against what the row-runtime
branch of CFS starts.

### Adding and binding one

A new connector is a Rust type that implements the trait, plus a variant of
`Protocol` in `launch/sinks.rs`. That is a server release. A *binding* is an
entry in the `sinks` array of `server.json`, naming the space, the plan hash,
the effect id, the site, an existing send grant and a lifetime
(`docs/development/cf.md:68-125`). It is read at startup. Two consequences for
importers:

- Each new plan hash needs a new entry, so updating a pattern unbinds its sinks.
- Adding an importer or rotating a credential needs a server restart.

### Limits

| Limit | Value | State |
| --- | --- | --- |
| Response size | `max_response_bytes` per sink, enforced while streaming | built |
| Deadline | the smaller of the sink's timeout and the request's expiry, covering DNS through body | built |
| Response head | 64 KiB (`connectors/http.rs:414`) | built |
| Connection reuse | none: HTTP/1.1 with `Connection: close` (`http.rs:395`) | built |
| Redirects | not followed | built |
| Request headers a pattern may set | five: accept, accept-language, content-type, if-none-match, if-modified-since | built |
| Destination | scheme `http` and a loopback address (`launch/sinks.rs:148-158`) | built |
| Retry | only for an idempotent sink, up to `max_retries` (`connectors/mod.rs:485-513`); I saw no backoff | built |
| Interrupted non-idempotent request | fenced, not repeated (EFFECT-12) | built |
| Budget per compiler-generated request rule | 1,000,000 fuel per 1-second interval (`compiler/src/lower/derived.rs:328-330`) | built, not adjustable by the author |

The loopback rule means that every external provider needs a local proxy that
adds TLS. The TLS client code exists (`http.rs:299`); the configuration refuses
to use it.

### What an author can call

From `base/pattern-language/src/authoring.ts:727-764`: `generateText`,
`generateObject`, `fetchText`, `fetchJson` and `fetch` with GET return a value
that is pending and then ready. `fetch` with POST, PUT, DELETE or PATCH can only
be called in a handler and returns `void`. So:

- A pattern cannot read the result of a POST. It cannot exchange an OAuth code
  for a token, and it cannot call an API whose reads are POST requests.
- A pattern cannot read response headers such as a next-page link or a rate
  limit. (I read only the declarations here, not the row layout behind them.)

## 2. Inbound events, clocks and timers

### Ways an event can start

| Path | State | Evidence |
| --- | --- | --- |
| Authenticated session sends an event | built | `/ws`, `server/src/http.rs:1213` |
| Response to an outbox request | built | `server/src/directory/application/event.rs`, `drive_connectors` |
| Rule caused by one of the above | built, limited | section 3 |
| Webhook or bearer-secret append | absent | route list `http.rs:1209-1236`; `24-surfaces.md:362` "Not served"; a design exists in `docs/plans/ingest-channels-journal-sink.md` |
| Connector-initiated event from a held upstream socket | absent | the trait has no such call |
| Schedule | spec only | below |

SERVER-57 states the intended route for bulk importers: an external connector
process with its own key and delegation sends ordinary events. The `sender` role
(SHARE-14 to SHARE-17) lets such a principal write without reading. It is built
and is off unless `sender_role` is set in the creation policy.

### Clocks

- The core has no clock (CORE-13). The host passes time in.
- A handler reads a coarse event time. A derived value may read a date or time
  bucket (LANG-47); the smallest bucket is an open question in module 02.
- `freshness_interval_ms` is **built** for `fetch*`, `generate*` and `embed`
  (`compiler/src/lower/effects.rs:375`, `lower/search.rs:654`). The request key
  includes time divided by the interval, and the server computes when the bucket
  ends (`server/src/directory/application/demand.rs:655-660`; test
  `directory/application/compose.rs:1943`). It repeats only while a viewer is
  consuming the value. It cannot poll for an unattended importer.

### Scheduled wake: how much exists

| Part | State | Where |
| --- | --- | --- |
| `RuleTrigger::Schedule` and `Freshness` in the plan | in the IR | `ir/src/plan/query.rs:506` |
| Verifier accepts both | built | `verify/src/plan/effects.rs:309-313` |
| Compiler emits them | absent: only `Change` and `Demand` | `compiler/src/lower/derived.rs:73,320-322`, `lower/issue.rs:319` |
| Source syntax | absent | module 02 lists timers as unsupported (line 1675) |
| Rule engine that fires them and exports the next due time | built, used only by tests | `exec/src/rules/scheduler.rs:499,575-605` |
| Durable deadline per space, indexed | built | table `next_due`, `server/src/directory/catalog.rs:80-82,391-423` |
| Thread that wakes due spaces | built | `server/src/directory/create.rs:568,1810` |
| Production code that sets a deadline | only the retry one second after a scheduled activation failed. Nothing derives a deadline from a rule | `runtime/mod.rs:837`, `create.rs:1216` |
| Rule firing after the wake | absent: the wake opens the space and nothing else | `create.rs:1820-1828` |

The smallest unit for "wake this at time T" is one row: instance, handler, due
time, principal, stored in the space and mirrored into `next_due` as the minimum
over the space. On waking, the host admits one event per due row, through the
same path that issue scans use. Two details need care:

- `wake_due` clears the deadline right after opening the space
  (`create.rs:1828`). Once rules depend on it, it must be cleared only after the
  event commits, or a crash in between loses the wake.
- `wake_due` opens spaces one after another on one thread. From the wake times
  in section 4, I estimate 20 to 100 wakes per second. That covers 10,000
  importers polled every ten minutes (17/s), not every minute (167/s).

## 3. Rules

### What an author can write

| Form | Fires on | Principal | State |
| --- | --- | --- | --- |
| `once(verb, event, key?)` (LANG-136) | an applied event on the instance; or, in user scope, that user's commit or first read | the writer (VIEW-90) | built, `server/src/directory/application/event/issues.rs` |
| `agent(request)` (LANG-137) | as `once` | the writer | built up to the sink, see section 1 |
| `onInsert(members(), handler)` | a new space member | the instance's creator | built, `application/event.rs:3818` |
| `fetch*`, `generate*`, `embed` | a consumer reads the value | the installer pays | built |
| A general rule with a trigger query, mode, budget or schedule | | | absent from the language |

### How `once` runs

1. The causing commit also writes a durable internal scan event, if the plan has
   any writer rule (`issues.rs:53-80`). There is no test of whether the event
   touched data that the rule reads.
2. `drain_issues` runs the scan (`:84`). After a restart it continues and skips
   keys that already have a marker row.
3. `evaluate_issues` (`:361`) evaluates each rule's complete trigger query, and
   repeats until nothing fires, up to 32 passes (`:379`).
4. Each candidate without a marker is admitted, run and committed on its own.

| Property | State | Detail |
| --- | --- | --- |
| At most once per key, across restarts | built | marker row per instance, site, owner row, user and key |
| Coalescing of several changes before a scan | partly built | a scan reads current state, but every applied event stages one |
| Budget (VIEW-69) | built, constant | 64 firings per second per rule and label class; the rest are deferred durably (`compiler/src/lower/issue.rs:329-331`, `issues.rs`) |
| Hop limit (VIEW-70) | built | 32 |
| Latest-state mode (VIEW-64) | spec only for authors | the server's member rule requires `EveryOccurrence` (`application/event.rs:3840`) |
| Coalescing interval for requests (EFFECT-26) | not in effect | the server passes `debounce_ms: 0` (`application/demand.rs:83`); module 10 says the interval "has no default yet" |
| Watermark or cursor over a relation | absent for authors | internal pieces: `change_index`, and `upstream_watermarks` (STORE-87, `directory/catchup.rs:657-688`) |
| One firing for N rows | absent | EFFECT-28 does this for derived *requests* only |
| Order | built | ingress order, and rule order within a pass |

### Consequences

- **Cost follows collection size, not change size.** One edit in a collection of
  50,000 rows evaluates the query over the collection. I did not measure this.
- **Throughput.** 10,000 imported rows that each cause one firing need at least
  156 seconds (10,000 / 64) and 10,000 commits.
- **Silent skip.** If the query fails, including by passing its 1,000,000 fuel,
  the code takes `else { continue; }` (`issues.rs:418-434`). The scan then
  completes as `delivered` (`drain_issue_scan`). I read this in the code and did
  not reproduce it. I did not determine how many rows 1,000,000 fuel covers.

This is the over-triggering problem in concrete form. A claims-maintenance
pipeline needs the opposite shape: a rule over *rows changed since a cursor*,
with a maximum batch and a minimum interval. The store already keeps a change
index per batch, so the missing part is a rule form that reads from it.

An author can approximate a minimum interval today by making the key of `once` a
time bucket. It fires only when some event arrives in the bucket, and it still
evaluates the full query for every event.

## 4. Scale

### Recorded measurements

| Quantity | Value | Source |
| --- | --- | --- |
| Memory per subscribed socket | about 176 KiB RSS | load test 2026-12-15 (a) |
| Memory per open space | about 1,145 KiB RSS | (a) |
| File handles per open space | 11, plus 1 per socket | (a) |
| Largest runs | 1,000 open spaces: 1,348 MiB. 28,229 sockets: 5,217 MiB | (a) |
| Cold open and subscribe | about 175 spaces/s | (a) |
| Small edits, whole host | about 120/s, limited by eight directory workers | (a) |
| Small edits, one room with 10 subscribers | 30/s | (a) |
| Bulk insert of mail headers, 40,000 rows | 489 rows/s, and 391 in the last tenth | mail run 2026-12-22 (b) |
| Bulk insert of mail with bodies, 215,000 rows | 149 rows/s (1.14 MB/s), and 119 in the last tenth | (b) |
| The same insert directly into SQLite | 15,610 and 2,229 rows/s | (b) |
| Open a parked space and read | 9.8 to 14.5 ms server median | (b) |
| Server memory with 215,000 messages, one subscriber | 149 MB | (b) |

(a)
`docs/history/development/performance/2026-12-15-watershed-load-test/README.md`,
on a 32-CPU, 62 GiB cloud machine. (b)
`docs/history/development/performance/2026-12-22-watershed/mail.jsonl`. The
target there is 400 messages/s and 3 MB/s, which the body case misses.

### Limits that matter to importers

| Limit | Value | Where |
| --- | --- | --- |
| Commit size | 12,288 WAL pages; a larger event is refused with `commit-pages` | STORE-83; in (b) a 2.1 MB event was refused in the 215,000-row store and accepted in the 40,000-row store |
| Event batch in one commit | 100 events | `server/src/queue.rs` `Limits::default` |
| Events per principal and instance | 100 per second, configurable | same; `launch.rs:223` |
| Sessions, and subscriptions per session | 64 and 64 | same; the serve configuration may differ, not checked |
| Handler fuel | 1,000,000 plus 2 per payload byte | `exec/src/runtime/mod.rs:51,56` |

A call of 400,000 bytes was the size used in (b) and is a safe default.

### Parking and threads

A space parks after 30 idle seconds when it has no active subscription, no
delivery in progress and no pending effect
(`server/src/directory/create.rs:297-310`). A parked space holds no memory slot
and no file handle. No thread belongs to a space: a pool of 8 to 32 workers
serves all of them, with an equal number of engine workers. A connector request
in flight keeps its space open, so a long poll made through the HTTP connector
defeats parking.

### Estimate for tens of thousands of importers

These are my calculations from (a), not measurements.

| Arrangement | 10,000 importers | 30,000 importers |
| --- | --- | --- |
| One parked space each | disk and one catalog row each | the same |
| One space each, with an external process subscribed | 12.6 GiB, 120,000 file handles | 38 GiB, 360,000 file handles |
| One space each, woken every 5 minutes | 33 wakes/s, about a fifth of the measured open rate | 100 wakes/s, over half of it |
| Instances in social spaces | rows only, but each space runs one commit at a time | the same |

A test starts a directory with 10,000 parked spaces and asserts a median under
50 ms (`server/tests/directory_scale.rs:1015-1075`). It is marked ignored, and I
found no recorded result. The per-socket figure is for a subscribed row session.
An outbound TLS socket held by the host needs far less state, but nobody has
measured it here.

## 5. Running foreign code

- **Handlers** run in a Rust interpreter over the plan's typed representation
  (`exec/src/eval`, `exec/src/runtime`). They are metered by fuel, memory
  (CORE-72) and call depth (CORE-73). They have no I/O: an effect is a row
  written at commit.
- **Compiled functions** (CORE-94 to CORE-98) are **spec only**. They are
  admitted only when a profile shows that interpretation misses a target, and a
  compiler that produces them counts toward the trusted base.
- **Wasm**: `Cargo.lock` has no wasmtime, cranelift, wasmi or wasmer. The crate
  `wasm/` (155 lines) exports the core to the browser and does not host modules.
  An author-supplied module has nowhere to run on the server. In the browser a
  guest iframe can run code, but only while a person has it open.
- **Native operations** (`oplib/`, 9,538 lines): collections, text and Unicode
  normalization, number parsing and formatting, `JSON.parse` into a declared
  type, a regular-expression engine, search tokenizing and scoring, and vector
  distance. **Absent**: hashing, HMAC, signatures, encryption, base64,
  compression, and parsing of MIME, HTML, XML or protobuf. A string is limited
  to 1,048,576 code units (`oplib/src/text.rs:8`), and local collection
  operations index at most 4,096 keys (`oplib/src/collections/order.rs:63`).
- **Adding an operation** needs a compiler lowering, a fuel charge, a defined
  result for every input, and test vectors in both the native and browser builds
  (CORE-92, CORE-93). It ships with a runtime release and is trusted code.

**The precedent for untrusted code** is the compiler. It runs in a child process
with an empty environment, no file or network access, a 256 MiB memory limit and
10-second limits on CPU and elapsed time (SERVER-50 to SERVER-52,
`server/src/compile.rs`). It starts one process per job, which suits occasional
large parses and not a call per row.

**Inference.** A pure wasm function already has a matching abstraction here: a
repeatable request. The payload is hashed, the response is stored once and
reused, and labels pass through the request and response rows. A module
registered as a sink would get caching, retries, size limits and label handling
with no change to the core. Crypto would be native functions imported by the
module; the server crate already links `aws-lc-rs`, `ring`, `sha2` and `hmac`.

## 6. Cross-space

- **Reads.** A view can read another space's exports. The consumer keeps a
  watermark per source and export (STORE-87) and catches up from the source's
  changes (`server/src/directory/catchup.rs`).
- **Rules: built.** The catalog records an edge from a source space to a
  consumer space (`EdgeKind::RuleTrigger`, `directory/catalog.rs:672`). A commit
  in the source queues a durable cause and starts a wave that opens the consumer
  and runs its space-scope `once` rules (`directory/routing.rs:2218-2375,2725`,
  `issues.rs:223`). Pending causes are replayed at startup (`routing.rs:2339`).
- **Wakes are not filtered by content.** `rule_wakes` selects consumers by
  source space alone (`catalog.rs:887-901`). Every source commit wakes every
  parked consumer that has a rule edge to it, and the consumer then evaluates
  all space-scope writer rules of all its instances (`issues.rs:251`). For a
  mail store feeding many consumers, a bulk import of 215,000 messages at 40 per
  call is about 5,400 commits, each able to wake each consumer.
- **Principal.** The rule runs as the writer in the source space, who must also
  be able to write in the consumer space. If not, the firing is refused with a
  policy reason (`issues.rs:231-247`). An importer's service principal therefore
  needs write access in every consumer space.
- **Writes to another space** are an event with a retry key (XSPACE-10), as two
  commits in sequence (XSPACE-15).
- **Cost targets**: 3 ms median and 8 ms p95 for a rule across two open spaces
  (module 01). A parked consumer adds an open, about 10 to 15 ms by (b).

## 7. Trusted computing base

Module 04 states it: "An installation trusts the core, the host's authentication
of sessions, and SQLite." It excludes the compiler, plans and clients. Unsafe
code is forbidden except in the SQLite binding and the browser shim (CORE-2). In
practice the server process also contains tokio, hyper, axum, rustls, quinn and
aws-lc-rs. A memory-safety defect in any of these could reach the kernel's
state, although the specification does not count them.

| Addition | Effect on the trusted base (inference) |
| --- | --- |
| Wasm engine with a JIT or AOT compiler inside the server process | Joins it. Generated machine code runs beside the kernel, against the intent of CORE-2 and CORE-97. |
| Wasm interpreter inside the server process | Joins it, with much less code and no generated machine code, but slowly. |
| Wasm engine in a confined child process | Stays outside. The host checks a byte response as it does for any connector. AOT compilation can also happen there. |
| Held upstream sockets in the server process | No kernel decision moves. More parsers of remote input run in the process that holds the kernel. |
| Held sockets in a separate connector-host process | Stays outside. It authenticates as a service principal and can write only what its grants allow. |
| Token store and refresh | Joins the host's credential handling, which is already trusted for sink credentials. |

In every case the adapter must assign provenance itself and must not accept it
from the payload. The ruling on external ingest (LABEL-102) is still pending.

## 8. Gaps

| Gap | What exists that is closest | Smallest extension that would close it | Spec module |
| --- | --- | --- | --- |
| **Scheduled wake** | `RuleTrigger::Schedule`, `next_due`, the parking thread | **Missing:** syntax, a writer of `next_due`, firing after the wake. **First version:** a one-shot `wakeAt(time, verb)` stored as a row per instance; the handler sets the next one. Minimum interval of a minute. Clear the deadline only after the event commits. | 02, 03, 07 (VIEW-71), 11 |
| **Held outbound socket** | `Reply::Deferred` streams one response; SERVER-57 allows an external process | **Missing:** connector-started events, and holding a socket for a parked space. **First version:** one connector-host process with a table from upstream connection to instance and verb. It holds all sockets, enters an event when data arrives, and does not subscribe. No core change, but it needs a service principal per grant and a way to learn its configuration. | 10, 11, 22 |
| **Webhook ingress** | `sender` role; upload route; the ingest-channel plan | **Missing:** route, channel record, secret, ruling LABEL-102. **First version:** `POST /ingest/{channel}` with a hashed secret, bound to one instance and verb, size and rate limits, and the raw body as the event argument. Signature checks for specific providers belong in host adapters, because patterns have no HMAC. | 10, 11, 23, 24 |
| **Streaming ingest with cursor** | Bulk events with retry keys; ordinary rows; chunked `Frame` | **Missing:** turning chunks into several events, and throughput. **First version:** a convention and no engine change: each event carries up to 400 KB of rows and the new cursor, and the handler writes both in one commit. Ingestion at 119 to 489 rows/s needs separate work before large imports. | 06, 10, 20 |
| **Wasm module execution** | The confined compile worker; the connector trait; repeatable requests | **Missing:** engine, module storage by hash, import list, metering. **First version:** a `wasm` sink. Module hash and bytes in, bytes out, no I/O, native crypto imports, run in a pool of confined worker processes with memory and time limits. | 10, 11, and a statement in 04 |
| **OAuth token lifecycle** | Static bearer file per sink | **Missing:** connect flow, token store, refresh, runtime binding. **First version:** a host-owned connection record with an opaque id that a binding names. The host runs the redirect, stores and refreshes tokens, and adds the header. The pattern sees only `connected` or `needs sign-in`. Requires bindings as rows (EFFECT-1) and direct TLS destinations. | 10 (EFFECT-1, EFFECT-3), 22, 24 |
| **Idle instance density** | Parking; `next_due`; durable rule edges | **Missing:** a way for outside parties to wait without a subscription. **First version:** the connector host above, plus a recorded run of the ignored 10,000-space test extended to 30,000, and concurrent wakes in `wake_due`. | 11 (SERVER-31, SERVER-35), 12 |
| **Watermark-batched rules** | `change_index`, `upstream_watermarks`, the durable issue scan, latest-state mode in the IR | **Missing:** a rule form over changed rows, cursor storage, author-set limits, and wake filtering. **First version:** `onChanged(collection, verb, { maxRows, minIntervalSeconds })`. One event carries up to `maxRows` references changed since a cursor, which commits with the handler's writes. It runs as a declared principal and uses the scheduled wake for the interval. | 02, 03, 07 (VIEW-63 to VIEW-72), 12 for other spaces |

**Order.** Scheduled wake comes first: batched rules and polling both need it.
Batched rules come second, because the intention engine and the claims pipeline
depend on them. The connector host is independent of both and can start now as
an external process. Wasm depends on nothing else, and should follow a measured
need.

Two smaller fixes are useful whichever design is chosen: record an error when a
rule's query fails, and skip the scan when the event touched nothing the rule
reads.

## Not checked

- Behavior on a running server: nothing was executed.
- What the row-runtime branch of cfs configures or adds to the server.
- Whether large responses are stored as blobs (EFFECT-50).
- Fuel cost per row of a `once` query, and so the collection size at which it
  exceeds its budget.
- Rule delivery between servers beyond the presence of its code
  (`server/src/peers/`, `RuleWatch`).
- Memory of an idle outbound TLS socket in this server.
