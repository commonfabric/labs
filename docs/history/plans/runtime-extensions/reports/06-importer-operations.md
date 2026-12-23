---
status: historical
created: 2026-12-22
archived: 2026-12-22
reason: "How importers ran in CFS on 2026-12-22, and what a host for them had to provide."
---

# How importers run in cfs, and what an importer host has to provide

Written 2026-12-22. Code: cfs `row-runtime` at `3171f5f593`, labs at
`c0eef4fdc2`. Paths are relative to the cfs repository unless they start with
"labs". Measurements come from one production instance, which ran cfs `main`
(2026-12-21), not `row-runtime`. Counts and store sizes from it are rounded.

Marks used below: **[code]** read in source, **[doc]** stated by a document,
**[measured]** measured by me on that production instance, **[inferred]** my
conclusion.

## 1. Conclusions

1. **Process overhead is what prevents tens of thousands of held sessions on one
   machine.** A held session costs 17 to 85 MB of memory because each account
   has its own process. The session's protocol state is 1 to 5 MB on disk, the
   CPU use is under 0.04 % of a core, and there is one TCP socket. Ten thousand
   WhatsApp accounts would need about 190 GB as processes. [measured,
   multiplied]
2. **Only 4 of 29 connectors need a held socket on the server**: WhatsApp,
   Signal, Google Messages, Telegram.
3. **11 of 29 (38 %) are request/response fetch plus a schedule.** They are 11
   of the 16 connectors (69 %) that can run on a server without the person's
   device or browser. None of the 11 can be a pure pattern today. The runtime
   has no authoring syntax for schedules, its HTTP sink reaches loopback
   addresses only, credentials come from an operator's file, and there is no
   OAuth, no webhook endpoint, and no `Link` or `Retry-After` header.
4. **13 of 29 need the person's own Mac, phone or browser.** For these the
   platform needs an authenticated way to push records in, which mostly exists
   (a verb call), plus a device-side helper. It does not need an importer host.
5. **Most scheduled work finds nothing.** About two thirds of Gmail syncs, 98 %
   of Drive runs and 99 % of Linear runs changed nothing. At 10,000 accounts,
   polling is a larger cost than message traffic. [measured]
6. **Text is stored at least twice** (connector store and space), and the space
   holds it several times over because of its event log. Media bytes stay in the
   connector store only.
7. **On `row-runtime`, sends that start in a pattern are written but not
   connected.** The drains exist and nothing starts them.
8. **The mirror publishes only to a server on the same machine**, uses one
   worker thread, and shares one ordered session with every other row request.

## 2. Operating model

### Who starts an importer

One Python daemon (`src/services/local-loom.py`, `src/services/cfs/`) owns all
of it. There are three forms of execution:

| Form | Lifetime | Connectors |
|---|---|---|
| Thread in the daemon | one run | GitHub, Linear, Epic, Discord, Plaid, Readwise, Airtable, Apple sources, local sources, lobby (registered as runner functions in `src/services/cfs/connector_heartbeat.py`, `_build_connector_heartbeat_registry`) |
| Child process per stage | one run | Gmail and Calendar refresh, msgvault, Google Calendar mirror, Drive, Contacts, Telegram sync (`src/lib/connectors/runner_subprocess.py`, described there as interim) |
| Held child process | as long as the daemon | `whatsapp-reader`, `gmessages-client`, Telegram listener. `signal-cli` is a separate launchd job that the daemon supervises |

I read the registry and the subprocess runner. I did not open every runner, so a
connector in the first row may start a child for part of its work.

### Schedule, concurrency, restart

- **Schedule.** A sweep about every 30 s computes which connectors are due, from
  append-only run ledgers and the manifest interval
  (`src/lib/connectors/heartbeat.py`). The decision is a pure function of the
  ledger. [code]
- **Concurrency.** Three workers by default, at most eight
  (`heartbeat_runtime.py:359`). One run per connector at a time. Requests that
  arrive during a run collapse into one further run (`ConnectorRunRequests`,
  `:911`).
- **Deadline.** A run past its limit is abandoned, not stopped, because Python
  cannot end a thread. It keeps running and keeps its lease
  (`_run_with_deadline`, `:401`).
- **Errors.** Retry after 5 minutes, doubling up to the interval
  (`heartbeat.py:98`). A connector waiting for sign-in is not retried on a
  timer.
- **Restart of held children.** The rules differ, for good reasons. Google
  Messages restarts once only, because every start takes the active session away
  from the person's own browser. Signal restarts when the network comes back,
  not on a timer. WhatsApp has a crash budget, and exit code 2 means "pair
  again".
- **Health.** Run ledgers, `heartbeat-liveness.json`, `change-signals.json`
  (listening, off with a reason, or not applicable), and `loom connector
  status`.

A cfs audit [doc: `resource-discipline/idle-load-audit-2026-09-17.md`] found an
idle machine using 2.2 to 2.4 cores and writing about 590 GB in 6.5 hours,
almost none of it caused by an external event. Causes it names: work
proportional to the whole history, writing "still alive" records, clocks used
where a change notification was possible, and failing steps retried without
memory. A new host should not reproduce these.

### Triggers

| Trigger | Connectors |
|---|---|
| Interval poll as the main trigger | Google Calendar, Drive, Google Contacts, GitHub, Linear, Readwise, Airtable (60 s), Plaid, Epic, Discord, local.devstate |
| Interval as a backstop | Gmail, Telegram, all Apple sources, local.folder, lobby |
| Interval as an audit only (fetches nothing) | Google Voice, Google Messages, Amazon, YouTube Music |
| Held socket | WhatsApp, Signal, Google Messages, Telegram listener |
| Cloud push | Gmail only |
| Fabric subscription | lobby |
| File or system change on the device | iMessage, Mail, Calendar, Contacts, Reminders, Notes, local.folder; also WhatsApp, where the daemon watches the reader's own `messages.db` |
| Push from a device or browser | location (phone), browser context (extension), Google Voice, Amazon, YouTube Music (web view in Weaver), store copies from the Mac runner |
| Pairing or sign-in by a person | WhatsApp, Signal, Google Messages, Telegram, all OAuth sources, hosted sources, Mac runner |
| Manual | sample directory; `sync_now` for every connector |

Gmail push works like this [doc: `gmail-push/design.md`]: `users.watch`
publishes to a Pub/Sub topic, which posts to a toolshed endpoint, which writes
one cell per mailbox; a sidecar on the person's machine watches the cell and
requests a sync. The watch lasts 7 days and is renewed daily. It has two
consequences:

- It uses the old runtime's ingest channel. The row runtime lists webhooks as
  "Not served" (labs `docs/specs/compiled-row-runtime/24-surfaces.md:362`), so
  Gmail push has no replacement there.
- The design forbids sending a `gmail.readonly` token to the shared server,
  because of Google's security assessment for that scope. **An importer host
  that holds Gmail tokens for many people falls under that assessment.** This is
  a policy decision for the owner, separate from the engineering.

On the production instance push was off, because it was not configured on the
deployment or because the auth record had no account id. [measured]

## 3. Cost on one production instance

Read from `ps`, `footprint`, `lsof`, `du`, and read-only SQLite on 2026-12-22,
with the daemon up about 98 minutes. The machine has 18 cores and 128 GB.

### Processes

| Process | Count | Resident memory | Footprint | CPU used |
|---|---|---|---|---|
| Messenger processes (Go and JVM) | 1 per account | 32 to 144 MB | 17 to 85 MB | under 2 s in 98 min, one at 9 s in 69 h |
| `msgvault serve` | 1 per mailbox | 74 to 75 MB | 33 to 38 MB | 3 to 31 s in 93 min |
| Python daemon (all scheduled runs and much else) | 1 | 2.4 GB | not taken | 43 min in 98 min |

I have no figures for Telegram and the Apple sources.

Child processes over the last 21.4 hours, from the instance's own child ledger
[measured]: 19,507 starts, about 910 per hour. About 6,600 were, by their script
names, retrieval index readers of connector stores. The Gmail and Calendar
refresh ran 101 times, with a median of 34 s and a median peak of 683 MB. The
msgvault child ran 404 times, median 2 s, 42 MB.

### Stores

Sizes are rounded and given by kind of store.

| Store | Size |
|---|---|
| One mailbox | 0.8 to 11 GB database, 0.1 to 1.2 GB derived store |
| One chat service | 4 to 50 MB messages, 0.5 to 1.1 GB media where media is kept, under 1 to 5 MB session |
| One work, document or contact service | 10 MB to 0.9 GB |

msgvault keeps raw MIME, HTML and text. In samples of each mailbox, plain text
was 7 to 8 % of the message bytes.

### How often there is real work

| Connector | Runs in 7 days | Found something | Median run |
|---|---|---|---|
| Gmail (msgvault) | about 3,000 | 38 % | 2 s child, 23.6 s whole Gmail tick |
| Drive | about 760 | 2.5 % | not taken |
| Linear | about 760 | 1.3 % | not taken |
| Readwise | about 160 | 1.2 % | not taken |
| GitHub | about 730 | 1.7 % of the records read were new, 5.2 % were changed | 127 s, p95 300 s |

GitHub runs took 20 % of the week. **A messaging account has something to do in
1 to 2 % of minutes, a busy mailbox in about 10 %.**

### What this implies for 10,000 accounts of one kind

All figures multiply what I measured on the one instance. Real accounts will
vary.

| Part | Estimate for 10,000 accounts | Comment |
|---|---|---|
| Process overhead | WhatsApp 190 GB, Google Messages 170 GB, `signal-cli` 730 to 850 GB, msgvault 330 to 380 GB | Does not fit. This is the part to remove |
| Sockets | 10,000 idle TLS connections | Ordinary for one event-loop process. I did not measure memory per connection |
| Idle CPU | 0.4 to 3 cores | Upper bound: the figures include process startup |
| Session state | 20 to 50 GB on disk | 2 to 5 MB each, mostly WhatsApp message secrets and Signal sessions. Load it only while decrypting |
| Messages | A chat service 3 to 5 per second, mail about 20 per second | Small on average. Bursts and reconnect storms decide the peak |
| Polling | 17 Gmail syncs per second at a 600 s interval, about 10 of them empty | Needs push, or adaptive intervals |
| GitHub as written | about 2,100 runs at once | 127 s of work every 600 s. Must use webhooks and incremental reads |
| Local store | 8 to 120 TB of raw mail | Raw mail and media need object storage, or must be fetched again when wanted |

## 4. State, and how it reaches the fabric

### What an importer keeps

| State | Size per account | Must be next to the socket or fetcher |
|---|---|---|
| Session keys and ratchets (WhatsApp, Signal), pairing record (Google Messages), session string (Telegram) | under 1 to 5 MB | Yes. A changed ratchet must be stored durably before the message is acknowledged |
| OAuth tokens, with a journal for rotating ones | a few KB (estimate) | In a credential broker |
| Cursors (Gmail history id, page cursors, high-water marks) | bytes | Can be a row, if it commits with the data it covers |
| Message and record store | 4 MB to 11 GB | No |
| Media | 0.5 to 1.1 GB for chat | No. The keys to fetch it again are in the message |
| Digests of what was mirrored | proportional to rows | Only because the space cannot be asked cheaply |

### The projection on `row-runtime`

`src/services/cfs/daemon_boot.py:1236-1237` starts two publishers. Both are
written for the local row server. The deployment switch that would use a hosted
one is off.

**Small stores** (`src/lib/row_store_projector.py`): Apple Calendar, Readwise,
GitHub pull requests. Each change signal rereads the whole store, compares a
SHA-256 digest per row, and makes one `publish` call with changed and removed
rows. Limit 2,000 rows (`:35`); above that the store is reported unavailable.

**Large stores** (`src/lib/row_large_store_mirror/`): Telegram, WhatsApp,
Signal, iMessage, Apple Mail, Gmail, and cfs' own messages. One pattern instance
per connection.

| Aspect | Behavior [code] |
|---|---|
| Finding changes | SQLite triggers in the connector's database record changed keys; Gmail uses msgvault's journal |
| Dedupe | Upsert by the connector's message id, with a local table of digests |
| Batch size | at most 1,000 rows, 8 MB, 1 MB per text, and 900,000 of the evaluator's 1,000,000 fuel units (`batches.py:10-17`) |
| Order | messages, media, remove media, remove messages, then `markReady`; the store reads as unavailable until then |
| Corrections, deletions | an upsert with a new digest; `removeBatch` |
| Expiry | Signal messages carry a deadline. Views omit them after it, and the worker deletes the rows on its next pass |
| Restart | event ids are written to disk before sending and settled before the next write |
| Back pressure | each call is synchronous; pending signals collapse per store |
| Media | name, type, size and digest only, no bytes |

Consequences [inferred]:

- **Fuel is the limit that applies, not bytes.** Text costs 2 fuel units per
  byte, so a batch carries at most about 450 KB of text, or about 60 messages at
  the trial's mean size. The trial's 1.6 GB store needs about 3,600 calls.
- **Backfill delays live messages.** One thread handles the stores in turn, and
  the mirror, the small-store projector and the agent worker share one
  connection. The row client runs requests one at a time, in order
  (`src/row-client/src/main.rs:12`). A first import of a large mailbox holds up
  a new WhatsApp message.

### Measured rates

The trial [doc: `watershed-runtime/data-path-trial/report.md`, 2026-12-14, labs
`69a9d4aa78`, synthetic 215,000 messages] recorded:

- Mirror write: 511 rows/s at 10,000 rows, about 90 rows/s past 70,000, 107
  rows/s with bodies at 2,000 rows.
- Cost of each read and commit proportional to the size of the space.
- List views refused beyond a few thousand rows; find by key refused at 40,000.
- A call that wrote more than 512 pages took the space offline until a restart,
  with no message.
- Storage of 4 to 5 times the text, 45 % of it event log.

The target given to labs is 400 messages/s and 3 MB/s, constant up to 1 million
messages, under 200 MB of memory per space. The large-store work landed on
2026-12-16. **I found no measurement after that change and did not run one.**
Whether the trial's six limits are gone is the first thing to verify before
planning on the mirror.

### Is the data stored twice?

Yes, at least. A Gmail body exists in msgvault, in the space's rows, in the
space's event log, and in the retrieval index. If the host wrote directly into
the space, the connector's message store could be dropped, provided the space
can (a) accept backfill at rate, (b) answer "have I seen this id" cheaply, and
(c) refer to raw bytes held elsewhere. Today a rebuild of the projection depends
on the connector store being the original.

## 5. Authentication

| Kind | Connectors | Where the secret is | What a person does again, and when |
|---|---|---|---|
| OAuth through the cfs broker | Gmail, Calendar, Drive, Contacts, Airtable, Discord, Linear | Held by the instance; the client secret stays in the broker | Consent, after revocation or a refused refresh |
| Rotating refresh tokens | Airtable, Discord, Linear | Same, with a journal written before each refresh | Same; a lost response can otherwise destroy the grant |
| GitHub | GitHub | Held by the instance | Device-flow sign-in |
| Plaid Link | Plaid | Long-lived token; the broker adds the app secret to every call | Log in at the bank again when the bank requires it |
| SMART on FHIR | Epic | Token about an hour; offline access by a per-device key signing RS384 assertions. About 1,275 separate authorization servers | Consent again when the period the patient chose ends. This is routine |
| API key | Readwise | Held by the instance | Paste a new key |
| Device pairing | WhatsApp, Signal (QR code), Google Messages (paired in Weaver) | Session database | Pair again with the phone in hand |
| User session | Telegram | Session string, plus an API id and hash | Phone number, code, optional password |
| Browser session | Google Voice, Amazon, YouTube Music | Cookies in Weaver's web view; never on the server | Sign in on the site |
| macOS permission | Apple sources | none | Grant access in System Settings |

Refresh discipline worth keeping (`src/lib/connectors/auth/broker_grant.py`,
`epic_smart.py`): one refresh at a time per grant, journaled before the request,
new pair stored atomically, and only an explicit refusal from the provider ends
the grant. A server error must not ask thousands of people to reconnect.

## 6. Outbound

**Two paths today.** Sends from Weaver's composer go over a service socket:
preview, then execute by the hash of the previewed envelope. They do not pass
through the fabric. Sends from patterns use the path below.

**On `row-runtime`** (`src/lib/row_outbox_drain.py`, with calendar, reminder and
inbox versions; patterns `cf-inbox-act`, `cf-calendar-act`, `cf-reminder-act`):

1. The person confirms in a reviewed view. The pattern writes one request row.
2. cfs follows the `/outbox` view and checks the pinned pattern lineage and
   plan.
3. It claims the request in a local ledger, checks conversation membership
   again, and calls the provider.
4. It calls `recordReceipt` with an event id derived from the request id.
5. An unclear outcome stays pending and is never repeated blindly.

The module says "No daemon hook or provider is enabled here" (`:6`), and I found
no caller outside tests. So this path is built and not connected.

**Relation to the runtime's outbox** (labs `10-effects-and-agents.md`, EFFECT-8
to EFFECT-18): the runtime already specifies the same steps (request committed
with the event, verify again, reserve, send, record, deliver) and an `unknown`
outcome for non-repeatable sends. The `Connector` trait in labs
`runtime/core/server/src/connectors/mod.rs:66` is the place to attach a
provider. The drain rebuilds these steps outside the engine. [inferred] **If
each provider were a sink, the four drains and their ledger could be removed.**
A provider would still need two things: the check for changed membership just
before sending, and access to the same live session that receives, because
WhatsApp, Signal and Google Messages send over the session that reads.

## 7. Server or device

| Place | Connectors |
|---|---|
| Server is enough | Gmail, Google Calendar, Drive, Google Contacts, GitHub, Linear, Readwise, Airtable, Plaid, Epic, Discord, lobby, WhatsApp, Signal, Google Messages, Telegram (16) |
| Person's Mac | iMessage, Apple Mail, Calendar, Contacts, Reminders, Notes, local.folder, local.devstate (8) |
| Person's browser or web view | Google Voice, Amazon, YouTube Music, browser context (4) |
| Phone | location (1) |

`docs/development/reference/connectors/cloud-parity.md` keeps this register for
cloud hosts. No provider publishes a rule on many accounts per address. Ask the
providers before the design of a shared importer host depends on it.

How a device helper connects today: the Mac runner is one Swift process with one
authenticated WebSocket. It sends copies of stores, then row changes for
iMessage, and takes jobs such as `imessage.send`. Sources read from a page in
the person's own web view use one connection each, at most 64, with record
frames up to 1 MB. Their code is served by cfs, pinned by hash, and replaced
without updating the app.

## 8. Requirements for an importer host

Built means present in the labs runtime. [Engine and
server](01-engine-and-server.md) covers the engine side in detail.

| # | Requirement | Evidence | Built today |
|---|---|---|---|
| 1 | One process holds many sockets. An account at rest is a small record, with no process, thread or loaded space | WhatsApp, Signal, Google Messages, Telegram | No |
| 2 | Private durable state per account, committed before a message is acknowledged | WhatsApp and Signal ratchets | No |
| 3 | A frame wakes the account's code; receipts and keepalives are handled without a wake; bursts collapse | A chat service is active for a small share of the day; Telegram busy chats cause back-to-back syncs | No |
| 4 | Webhook endpoint that verifies the sender and maps to an instance and a verb | Gmail push; needed for GitHub, Linear, Plaid at scale | No, "Not served" |
| 5 | Schedules for authors, with jitter, backoff, adaptive intervals and "not before" | 11 polling connectors; most runs are empty | Partly: in the plan and rule engine, no syntax or firing |
| 6 | Credential broker: sign-in, one refresh at a time, rotation journal, request signing, "needs sign-in" state | Google, Airtable, Linear, Discord, Epic, Plaid | No |
| 7 | External HTTPS fetch per connection, with `Link`, `Retry-After` and rate limit headers, paging, uploads | GitHub paging; six connectors share `shared/api_client.py` | Partly: loopback only, headers restricted (`launch/sinks.rs:145-159`, `connectors/http.rs:95-151`) |
| 8 | Bulk idempotent ingest by external key, with corrections and deletions | All message stores; 450 KB of text per batch now | Partly |
| 9 | Live messages go ahead of backfill, per account and across accounts | One mirror thread, one ordered session | No |
| 10 | Blob storage by reference, with fetch on demand | In both chat services measured with media, the media take more than 100 times the space of the messages; Gmail raw mail | Partly: blob references exist, no lazy fetch |
| 11 | Cursor and data commit together | Gmail history id, Linear page cursor, Plaid cursor | Yes, if the cursor is a row |
| 12 | Sinks for sending, attached to the live session, with claim and `unknown` | WhatsApp, Signal, Google Messages, Gmail, calendar | Partly: trait and outbox built, no providers |
| 13 | Exactly one owner per account, also across restart and between hosts | Google Messages takes the phone's active session; Telegram uses one session | No |
| 14 | Restart rules by cause, with attempt budgets, and spread-out reconnects | Google Messages, Signal, WhatsApp each have their own | No |
| 15 | Pairing and sign-in shown as state that a pattern can render | QR code, bank login, SMART consent | No |
| 16 | Device push with a pairing credential, and jobs back to the device | Mac runner, web view sources, phone | Partly: a session can call a verb |
| 17 | A timer that deletes at a time | Signal disappearing messages | No, same gap as 5 |
| 18 | Limits on time, CPU and memory that stop a run | cfs cannot stop an overrunning thread; 683 MB Gmail refresh | Partly: yes for handlers, not for long-running code |
| 19 | Protocol code that can be replaced quickly without a server release | The code for web view sources; WhatsApp and Google Messages protocols change | No. An argument for wasm modules, with cryptography native |
| 20 | Labels assigned at ingest, per row, from the conversation's participants | Shared conversations; the ingest label ruling (LABEL-102) is open | Partly |
| 21 | Health derived from the last event, not written on a tick | Idle load audit | Design rule |

Requirements 5, 6 and 7 together cover the 11 fetch connectors. Requirements 1,
2, 3, 13 and 14 are needed only for the 4 socket connectors, but those carry
most of the messages where a delay of minutes matters.

## 9. Classification

State size class: S under 50 MB, M 50 MB to 1 GB, L over 1 GB, including media.
"Est." means not measured here. "Sleep" asks whether the account's code can be
unloaded between events.

| Connector | Trigger | Held socket | Local device | State | Real work | Sleep | Target form |
|---|---|---|---|---|---|---|---|
| Gmail | push, poll | no | no | L | a small share of the day | yes | pattern, with 4, 9, 10 |
| Google Calendar | poll | no | no | S est. | few a day est. | yes | pattern |
| Google Drive | poll | no | no | S | 2.5 % of runs | yes | pattern, plus file conversion |
| Google Contacts | daily poll | no | no | S | rare | yes | pattern |
| GitHub | poll | no | no | M | daily, many records | yes | pattern, with webhooks |
| Linear | poll | no | no | S | 1.3 % of runs | yes | pattern |
| Readwise | poll | no | no | S | 1.2 % of runs | yes | pattern |
| Airtable | 60 s poll | no | no | S est. | unknown | yes | pattern |
| Plaid | hourly poll | no | no | S est. | daily est. | yes | pattern, through the broker |
| Epic | daily poll | no | no | S to M est. | rare est. | yes | pattern, with signed assertions |
| Discord | poll through broker | no | no | S est. | unknown | yes | pattern |
| WhatsApp | socket | **yes** | no | L (S without media) | a small share of the day | yes, socket stays | socket host |
| Signal | socket | **yes** | no | M | a small share of the day | yes, socket stays | socket host |
| Google Messages | socket | **yes** | no | M (S without media) | a few a day est. | yes, socket stays | socket host |
| Telegram | socket, poll | **yes** for prompt delivery | no | M est. | unknown | yes, socket stays | socket host |
| Lobby | fabric subscription | no | no | S | a small share of the day | yes | pattern today, in principle |
| iMessage | file change | no | **Mac** | L est. | many a day est. | server side yes | device push |
| Apple Mail | file change | no | **Mac** | L est. | as Gmail est. | server side yes | device push |
| Apple Calendar | file change | no | **Mac** | S est. | few a day est. | server side yes | device push |
| Apple Contacts | system change | no | **Mac** | S est. | rare | server side yes | device push |
| Apple Reminders | file change | no | **Mac** | S est. | few a day est. | server side yes | device push |
| Apple Notes | file change | no | **Mac** | S to M est. | few a day est. | server side yes | device push |
| local.folder | file change | no | **Mac** | depends | depends | server side yes | device push |
| local.devstate | 120 s poll | no | **Mac** | S | constant | server side yes | device push |
| Location | device push | no | **phone** | S | while moving | yes | device push |
| Browser context | device push | no | **browser** | S est. | while browsing | yes | device push |
| Google Voice | hosted page | no | **web view** | S est. | few a day est. | server side yes | read from the page |
| Amazon | hosted page | no | **web view** | S est. | daily | server side yes | read from the page |
| YouTube Music | hosted page | no | **web view** | S est. | daily | server side yes | read from the page |

The sample directory connector is left out.

**Shares of the 29:**

| Form | Count | Share |
|---|---|---|
| Fetch plus schedule, could be a pure pattern | 11 | 38 % |
| Held socket on the server | 4 | 14 % |
| Pushed by the person's device | 10 | 34 % |
| Read from the page in the person's own web view | 3 | 10 % |
| Fabric only | 1 | 3 % |

Of the 11, seven need only a schedule, external fetch and credentials: Calendar,
Google Contacts, Linear, Readwise, Airtable, Plaid, Discord. Four need more:
Gmail (push, bulk ingest, blobs), GitHub (webhooks to be affordable), Drive
(document conversion), Epic (request signing and one authorization server per
health system). On the server, the 10 device sources reduce to an ingest verb,
which patterns have.

## 10. What I did not check

- Rates of the large-store mirror after 2026-12-16.
- Cost of Telegram and the Apple sources, and memory per idle TLS connection.
- Whether providers allow many linked sessions per address.
- `connector-audit`, `connector-cfc-labels`, `load-hygiene` and most of
  `port-list.md` were not read. `daemon-concurrency` was read in part; it
  concerns the wish dispatcher more than importers.
- Runs in the "real work" table are counted from the run ledgers and msgvault's
  sync table. A run counts as empty when it recorded no created or updated item.
