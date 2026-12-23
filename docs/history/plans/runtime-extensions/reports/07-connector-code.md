---
status: historical
created: 2026-12-22
archived: 2026-12-22
reason: "What the connector code in CFS did on 2026-12-22, and which parts could become patterns or modules."
---

# Connector code and libraries

Scope: the code of each connector and the libraries it uses, and which target
each could be rewritten to. Processes, schedules and projection are covered in
[importer operations](06-importer-operations.md).

Sources. cfs is the `row-runtime` branch at `3171f5f5`; paths without a
repository name are in it. Line counts are non-test lines from `git ls-files`
and `wc -l`, measured by me; "code lines" exclude blanks, comments and
docstrings. Public library sources were downloaded, read, and deleted afterward.

## Conclusion

1. **About 10% of the connector code is transport and decoding.**
   `src/lib/connectors/` is 298,621 lines (184,082 code lines), three times the
   size assumed at the start of this work. By my file-level classification, 31k
   lines are transport or decoding, 33k normalize to the common schema, 23k are
   cursors, dedupe and sync, 25k are authentication, 25k are writes, and 17k
   derive evidence about people. 146k lines (49%) are storage, reading and
   search, and status, configuration and runner code, which is what the platform
   would supply.
2. **The irreducible protocol code is mostly not in cfs.** It is in whatsmeow,
   libsignal and signal-cli, Telethon, and msgvault. cfs has about 18,800 lines
   around msgvault; the parts of msgvault that do the Gmail sync are about 3,400
   lines.
3. **"The server holds the socket and wakes code per frame" works for all four
   messengers, with conditions.** I found no protocol that requires an answer
   within seconds of a message; for Google Messages the effect of a late answer
   is unconfirmed. The host must send or absorb keepalives itself (every 10 to
   60 seconds), and for WhatsApp and Telegram a keepalive is an encrypted
   protocol message, so the host needs a small native part per protocol.
4. **Three of the four have a push registration, so a held socket may not be
   needed at all.** Telegram documents a plain HTTPS push. WhatsApp and Google
   Messages accept a Web Push subscription. Whether they accept an endpoint we
   run is untested. This is the cheapest experiment with the largest effect on
   the design.
5. **Ratchet keys must not be ordinary rows.** The batch log keeps prior values
   and the seed for randomness (STORE-31, STORE-32). That would keep old message
   keys and make new private keys derivable from the log. Connector key material
   needs a store in the same transaction that is not logged, not undoable, and
   uses operating system randomness.
6. **Go compiled to WebAssembly fits poorly.** whatsmeow does build (one line
   patched), but each instance takes about 140 ms to start and 15.5 MB before it
   connects. Rust is the language for modules.
7. **The 100x crypto difference is real for AES-GCM and smaller elsewhere.**
   Measured: AES-GCM 98x, AES-CTR 70x, AES-CBC 20x, SHA-256 17x, X25519 7x,
   ML-KEM 2x, inflate 2x.
8. **Most connectors need no module.** Eleven REST or GraphQL connectors could
   be patterns, given an HTTP connector that refreshes OAuth grants and a few
   native decode operators (MIME, HTML, recurrence, dates).

## 1. Inventory

"Lines" is the connector's own directory. Shared code is listed after the table.
"Device" means the data exists only on the person's Mac.

| Connector | Service | Lines | Libraries and programs (license) | Protocol | Formats | Crypto done by the connector or its library |
| --- | --- | --- | --- | --- | --- | --- |
| `google_gmail_calendar` | Gmail, Google Calendar | 50,525 | msgvault 0.18.0 (MIT, Go); google-api-python-client (Apache-2.0); dkimpy (BSD-like); dnspython | REST+JSON; Pub/Sub push through a server channel | MIME, HTML, RRULE | RSA-SHA256 (ARC seals) |
| `apple_reminders` | Reminders | 14,713 | Swift EventKit helper (2,005 lines) | Device SQLite; EventKit for writes | Core Data, plist | HMAC |
| `signal_desktop` + `signal_user` | Signal | 12,124 + 5,992 | signal-cli (GPL-3.0, Java) on libsignal (AGPL-3.0, Rust); `sqlcipher` and `openssl` programs | JSON-RPC to signal-cli; one-time import from Signal Desktop's database | Protobuf (in signal-cli) | PBKDF2, AES-CBC for the import; the Signal protocol in libsignal |
| `apple_imessage` | iMessage | 9,155 | AppleScript for sending | Device SQLite | typedstream, NSKeyedArchiver | none |
| `google_drive` | Drive, Docs, Sheets, Slides | 7,551 + `gdrive` 13,107 | google-api-python-client; markdownify (MIT); Poppler `pdftotext` | REST+JSON | HTML to Markdown, PDF, CSV | none |
| `amazon` | Orders, Kindle | 7,496 (4,490 JavaScript) | none | Read from the page in the person's own web view | HTML | none |
| `meta_whatsapp` | WhatsApp | 7,483 + Go 4,874 | whatsmeow (MPL-2.0) on go.mau.fi/libsignal (GPL-3.0) | WebSocket, Noise, binary XML | Protobuf, media | X25519, AES-GCM, AES-CBC, HMAC, HKDF, Ed25519 (library) |
| `apple_calendar` | Apple Calendar | 6,659 | Swift EventKit helper (543 lines) | Device SQLite; EventKit | Core Data, RRULE | none |
| `discord_sketch` | Discord | 5,477 | none | REST+JSON through a broker | JSON | none |
| `apple_mail` | Apple Mail | 5,296 | AppleScript | Device files | `.emlx`, MIME, HTML | none |
| `epic_fhir` | Epic MyChart | 5,166 | rsa (pure Python) | FHIR R4 REST | FHIR JSON, attachments | RS384 assertions |
| `telegram` | Telegram | 4,748 | Telethon 1.45 (MIT; 33k lines plus 107k generated) | MTProto over TCP | TL binary | AES-IGE, RSA, DH, SHA (library) |
| `google_voice` | Google Voice | 4,292 (1,628 JavaScript) | none | Device web view | HTML | none |
| `airtable` | Airtable | 3,914 | none | REST+JSON; webhook pings through a broker | JSON | none |
| `mcp_bridge` | Any MCP server | 3,835 + 2 adapter files | none | Streamable HTTP, OAuth 2.1 | JSON-RPC, JSON Schema | SHA-256 |
| `google_messages` | Android texts | 3,503 + Go 20,360 (7,992 generated, 1,493 test fake) | own clean-room client; golang protobuf (BSD) | HTTPS long-poll stream | Protobuf as JSON arrays | P-256, HKDF, AES-CTR + HMAC, AES-GCM |
| `github_activity` | GitHub | 3,491 | none | REST+JSON | JSON | none |
| `apple_notes` | Notes | 2,968 | AppleScript | Device SQLite | gzip, protobuf, CRDT tables | none |
| `fabric_lobby` | Fabric lobby | 2,811 | labs runtime | Fabric | JSON | none |
| `plaid_finance` | Banks | 2,738 | none | REST+JSON through a broker | JSON | none |
| `youtube_music` | YouTube Music | 2,056 (1,202 JavaScript) | none | Device web view | HTML | none |
| `apple_contacts` | Contacts | 2,037 + Swift 819 | Contacts framework | Device API | vCard-like fields, photos | none |
| `google_contacts` | Google Contacts | 1,523 | google-api-python-client | REST+JSON | JSON | none |
| `linear_workspace` | Linear | 1,464 | none | GraphQL | JSON | none |
| `sample_plaintext_directory`, `local_folder`, `local_devstate` | Files, git worktrees | 3,281 | none | Device files | text | none |
| `readwise` | Readwise | 1,203 | none | REST+JSON | JSON | none |
| `google_calendar` | Google Calendar as its own connector | 463 | reuses the first row | | | |
| `loom_*`, `coding_sessions` | cfs's own stores (events, messages, people, location, suggestions) | 9,033 | none | none | none | none |
| `hosted` | Shared kit for the three web view connectors | 11,799 (6,039 are authoring tools) | deno-dom | Service socket | HTML | SHA-256 |

Shared: `shared/` 65,933; `auth/` 11,902; files at the top of `connectors/`
17,990. Outside the directory: `signal_bridge/` 11,624 (texting an agent over
Signal, a consumer more than an importer), `mac_runner/` 8,523 (device jobs and
store copies), and about 52,000 lines in `src/lib/loom_*` and
`src/services/cfs/` whose file names carry a connector's name (matched by name,
not read).

Not on the cfs branch that was read, and so not covered: the macOS Weaver
application that hosts the web views, and the auth broker service.

License notes. These are facts from the license files; what they imply for
distribution or hosting needs counsel.

- go.mau.fi/libsignal is GPL-3.0.
- libsignal and libsignal-service-rs are AGPL-3.0, which reaches network
  services.
- `whatsapp-rust` and its protocol crate `wacore` are MIT; its Signal crate
  declares "MIT AND BSD-3-Clause". I did not check where that code came from.

## 2. What the code does

Method: a script assigned each file to one category by its name; I checked the
rules against the docstrings and split about 40 large mixed files (importers,
runners, extractors) by their function lists. Expect errors of about 5 points
per cell. Directories with fewer than 4,500 lines are omitted.

Categories: **T** transport and session; **A** authentication and consent; **D**
decode; **N** normalize; **S** cursor, dedupe, sync; **ST** storage and labels;
**P** reading, search, projection; **E** evidence about people (claims, photos);
**W** sending and other writes; **U** status, configuration, runners, user
interface.

| Directory (percent of lines) | T | A | D | N | S | ST | P | E | W | U |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| google_gmail_calendar | 6 | 6 | 1 | 5 | 9 | 16 | 24 | 3 | 20 | 10 |
| apple_reminders | 5 | 0 | 18 | 9 | 2 | 19 | 5 | 1 | 25 | 15 |
| signal_desktop | 3 | 3 | 6 | 11 | 16 | 17 | 19 | 10 | 0 | 14 |
| signal_user | 12 | 15 | 6 | 19 | 18 | 3 | 0 | 3 | 13 | 12 |
| apple_imessage | 2 | 0 | 5 | 11 | 18 | 13 | 32 | 9 | 5 | 7 |
| google_drive | 11 | 0 | 5 | 21 | 23 | 9 | 24 | 0 | 0 | 7 |
| meta_whatsapp | 4 | 3 | 0 | 11 | 0 | 9 | 48 | 7 | 3 | 15 |
| apple_calendar | 1 | 0 | 7 | 20 | 13 | 10 | 20 | 0 | 15 | 14 |
| discord_sketch | 9 | 16 | 0 | 19 | 16 | 11 | 12 | 5 | 0 | 13 |
| epic_fhir | 17 | 21 | 0 | 16 | 23 | 6 | 1 | 0 | 0 | 16 |
| telegram | 4 | 0 | 1 | 19 | 5 | 18 | 35 | 6 | 0 | 11 |
| github_activity | 17 | 8 | 0 | 19 | 26 | 17 | 4 | 8 | 0 | 2 |
| shared | 4 | 5 | 3 | 5 | 2 | 12 | 4 | 13 | 8 | 44 |
| **All of `connectors/`** | **6** | **8** | **5** | **11** | **8** | **12** | **13** | **6** | **8** | **23** |
| Lines, thousands | 16.8 | 25.1 | 13.9 | 32.9 | 22.7 | 35.8 | 40.3 | 17.0 | 24.5 | 69.7 |

Reading:

- **Supplied by the platform: ST + P + U, 146k lines (49%).** Rows, labels,
  queries, search, views and subscriptions exist in the runtime. Evidence about
  people (17k) moves to the claims pipeline.
- **Irreducible: T + D, 31k (10%).** Some of T is repeated: six clients use
  `shared/api_client.py` for retry and pacing, while Airtable, the Google
  connectors and the MCP bridge have their own.
- **Remains as pattern code: N + S, 56k (19%).** This shrinks, because identity,
  versions, atomic replacement and "cursor saved with the page" are single
  commits instead of hand-written protocols.
- **Partly supplied: A (25k) and W (25k).** OAuth refresh is one host feature,
  not one implementation for each service. The largest write file,
  `calendar_write.py` (4,056 lines), is mostly budgets, authorization,
  confirmations, a journal and reconciliation. The outbox and CFC cover the
  general part. Provider-specific reconciliation stays: whether a write arrived,
  and series splits.

Of the Go code, whatsapp-reader is half storage and the handler that fills it.
gmessages-client has 10,900 lines that are neither generated nor test fake:
4,200 protocol and crypto, 900 read, send and media, 2,100 store, 1,200 sign-in
windows, 2,500 command line and state.

## 3. msgvault

**What it is.** A Go program (MIT, Wes McKinney) that archives mail, chat and
other sources in SQLite, with DuckDB for analytics. cfs pins v0.18.0 and
downloads release binaries verified by SHA-256 (`vendor/config/vendors.json`,
`vendor/config/msgvault/SHA256SUMS`). The README on its main branch refers to
0.28.0. At v0.18.0 it has 143,620 non-test lines. The macOS binary is 93 MB.

**What cfs uses.** The commands `sync`, `sync-full --after`, `remove-account`,
`rebuild-fts`, `export-attachment`, `embeddings` and `serve stop`, and direct
reads of its tables (`messages`, `message_recipients`, `participants`, `labels`,
`conversations`, `attachments`, `message_raw`, `messages_fts`). cfs does not use
its IMAP, WhatsApp, iMessage, Teams, mbox, PST or calendar importers, terminal
interface, MCP server or DuckDB analytics.

**Store.** Relational SQLite: raw MIME (zlib) in `message_raw`, parsed bodies in
`message_bodies`, an FTS5 table over subject, body and addresses, attachments as
content-addressed files, vectors in `vectors.db`. Measured on one production
instance, aggregate only and rounded: tens of thousands of messages, about 60%
of the size compressed raw MIME, or about 140 KB a message.

**Sync** (`internal/sync/incremental.go`, `sync.go`;
`internal/gmail/ratelimit.go`):

1. Full: list message identifiers with a date query, fetch raw messages in
   batches of 10, parse, persist, save a page checkpoint.
2. Incremental: read the profile's current history id; if it moved, sync labels,
   page through `history.list` from the saved id, fetch added messages, apply
   label changes, mark deletions, save the checkpoint for each page, then set
   the cursor.
3. A 404 means the history expired, and the caller runs a full sync. cfs does
   this from the day before the last success (`msgvault_sync.py`).
4. A token bucket of 250 units a second with adaptive backoff.
5. The cursor advances even when some messages failed; only a full sync recovers
   those.

This is about 3,400 lines (`gmail` 1,711, `sync` 1,325, `mime` 369) plus the
store.

**How cfs wraps it: about 18,800 lines** (files with `msgvault` in the name).
What they do:

- `msgvault_split.py` and `msgvault_rekey.py` (3,342 lines) split one shared
  archive into one per mailbox so that labels can differ by mailbox, and rename
  mailboxes. The split's docstring records one prune that ran 68 minutes.
- `msgvault_change_journal.py` installs cfs's own SQLite triggers in msgvault's
  database, because msgvault records neither deletions nor which rows changed.
  Before it, one arrival cost 2.3 GB of reads and 78 seconds of CPU on a store
  of about 250,000 messages (its docstring).
- Locks, daemon control, a background fill, progress files, token format
  conversion, an embedding contract, and a translator from Gmail query syntax to
  SQL.

Most of this exists because the store belongs to another program.

**What a replacement must provide:**

| Need | Platform status |
| --- | --- |
| History walk, page checkpoint, date-window backfill, fallback on 404 | Pattern code, about 1,000 to 1,500 lines |
| Raw message of tens of megabytes, from response to blob store without entering a row | Missing: HTTP response to blob, then an operator over the blob |
| MIME parse to typed parts, character sets, attachments by hash | Missing: native operator |
| Body search with sender, date and label filters | Specified in module 15; see [search](08-search.md) |
| Embedding of new mail, with priority and pause | Partly specified; the policy is pattern code |
| Exact list of changed messages | Comes with rows and the change index |
| Removing a mailbox | Delete an instance or space instead of a 68-minute transaction |

**Lost:** the other importers, SQL access with standard tools, a maintained
upstream, and the ability to hand a person their archive as one file. Raw MIME
should therefore stay exportable.

## 4. End-to-end encrypted and held-connection messengers

Telegram's cloud chats and Google Messages for web are not ratcheting protocols,
which makes them easier than Signal and WhatsApp.

| | Signal | WhatsApp | Telegram | Google Messages |
| --- | --- | --- | --- | --- |
| Library here | signal-cli, libsignal | whatsmeow | Telethon | own client |
| Alternatives | libsignal-service-rs (AGPL-3.0) | whatsapp-rust (MIT) | grammers (MIT or Apache-2.0, 29k lines); TDLib | mautrix's libgm; cfs avoided it with a clean-room rule |
| Connection | WebSocket over TLS, protobuf requests | WebSocket over TLS, then Noise (AES-GCM with counters) | TCP or WebSocket, MTProto encryption | HTTPS POST whose response streams for about 15 minutes |
| Keepalive | Client, about every 30 s (libsignal: ping after 31 s idle, dead after 45 s) | Client, every 20 to 30 s, answer within 10 s; an encrypted protocol request | Client, every 60 s, server closes at 75 s; an encrypted message | Server, every 10 s; the client sends nothing |
| Durable state | Identity, sessions, sender keys, signed, one-time and Kyber prekeys, group and profile keys | The same kinds, plus app-state keys and versions, message secrets, number-to-identifier map | Authorization key, salt, `pts`, `qts`, `seq`, `date`, one `pts` per channel | Fixed AES and HMAC keys, relay token (24 h), cookies, session id |
| Must be atomic with the received message | Yes | Yes | No: the server can replay by `pts` | No ratchet: dedupe by relay id |
| Size of state, measured on one production instance | Databases of 1 to 2 MB | Database of about 4 MB; mean session 1.1 KB | not measured | not measured |
| Must answer on receipt | Acknowledge each request; the server then forgets it | Acknowledge or send a receipt for each stanza; retry receipt if decryption fails | Acknowledge message ids | Acknowledge ids in batches of up to 50; answer a presence check |
| Also expected later | Refill prekeys (fewer than 10 left, batches of 100 in libsignal-service-rs) | Refill prekeys (fewer than 5 left, batches of 50); answer retry requests for sent messages | none | Renew the token at 90% of its life |
| Deadline | None found; unacknowledged messages are sent again | None found; same | None | Google's client sends acknowledgments after 0.5 s; the effect of being late is unconfirmed |
| Asleep for hours | Messages queue. I could not confirm for how long. Unlinked after 45 days of inactivity | Messages queue 14 days (whatsmeow comment). Logged out after 30 days of inactivity, or if the phone is unused for 14 days | Harmless. `getDifference` replays; the common box holds about 5 million events | The phone holds the data. The client starts a new session and reads what changed |

**One commit.** One commit that holds the ratchet step, the message row, the
dedupe key and the acknowledgment as an outbox entry would be safer than today's
two databases.

**What "wake code per frame" requires:**

1. The host owns TLS, reconnection with backoff, and framing.
2. The host answers and sends keepalives without waking code. At 10,000
   connections of each kind that is about 400 WhatsApp, 330 Signal and 170
   Telegram keepalives a second, and 1,000 incoming Google heartbeats a second
   to discard (computed from the intervals).
3. For WhatsApp the host therefore holds two AES-GCM keys and counters and a way
   to form the ping. For Telegram it holds the authorization key, salt and
   session. These are small native codecs, a few hundred lines each (estimate),
   and not something a generic socket can do.
4. Frames of one connection are handled strictly in order. A frame that is not
   committed is not acknowledged.
5. A frame handler may read and write several key records in one transaction, by
   synchronous host calls if it is a module.

**Precedent.** MollySocket (AGPL-3.0) holds the Signal connection as a linked
device with no encryption key and only tells the phone that something arrived.

**Without a socket:**

- *Telegram*: `account.registerDevice` type 4, "simple push", sends a PUT to an
  HTTPS endpoint whenever a relevant message arrives; the client then fetches
  updates. It must be repeated at least every 24 hours. The documentation also
  names Web Push (type 10).
- *WhatsApp*: whatsmeow has `RegisterForPushNotifications` with a
  `WebPushConfig` of endpoint and keys (`push.go`), marked "don't use this if
  you don't know what you're doing".
- *Google Messages*: the specification in the cfs repository records a Web Push
  subscription (`04-authentication.md`, `BrowserPushSubscription`).
- *Signal*: I found no such path for linked devices.

If these work, a message costs one webhook and one short connection. Untested:
whether WhatsApp and Google accept an endpoint outside the browser vendors' push
services, whether pushes are reliable, and how the services treat frequent short
connections.

**Key material and the batch log.** The specification says a batch record holds
prior values and "the seed for randomness", and that replay reproduces the rows
(module 06, STORE-31 and STORE-32; trimmed by age, STORE-64). If ratchet keys
were ordinary rows, this would have three effects (my inference):

- Deleted message keys would stay readable until the trim, which removes forward
  secrecy for that period.
- New ephemeral keys drawn from the seeded source could be recomputed from the
  log.
- Undo, a rehearsal branch or a restored backup could reuse a counter or a chain
  key. For AES-GCM a reused counter breaks confidentiality.

Connector secrets need a separate class of storage: written in the same
transaction, never logged or exported, no undo, operating system randomness, and
a generation check so that a restored copy cannot connect.

**Memory today**, measured with `ps` on one production instance: messenger
processes 32 to 143 MB each, `msgvault serve` 90 to 96 MB per mailbox. One
account of each kind, with the smaller Signal figure, is about 240 MB resident
before any Python, or 2.4 TB for 10,000 people (extrapolated, no sharing
assumed).

## 5. WebAssembly

### Measurements

Built offline from cached Go modules (Go 1.27.3, `GOOS=wasip1`), run in V8
through Deno 2.9.8 with a small WASI shim, on an Apple silicon Mac. V8 compiles
lazily, so ahead-of-time compilation would move cost from start to install.

| Program | Wasm size | gzip | Compile | Start | Linear memory |
| --- | --- | --- | --- | --- | --- |
| Go "hello" | 2.5 MB | 0.7 MB | 3–7 ms | 35–44 ms | 2.9 MB |
| whatsmeow, client created, not connected | 25.9 MB | 5.3 MB | 24–29 ms | 137–146 ms | 15.5 MB |

whatsmeow needed one line removed from a helper package (`syscall.EHOSTDOWN` is
not defined for wasip1). It then links but cannot open sockets, and its SQLite
store needs replacement by host calls.

| Primitive (Go standard library) | Native | Wasm | Ratio |
| --- | --- | --- | --- |
| AES-256-GCM, 64 KB | 3,032 MB/s | 31 MB/s | 98 |
| AES-256-CTR, 64 KB | 4,218 MB/s | 60 MB/s | 70 |
| AES-256-CBC decrypt, 64 KB | 987 MB/s | 50 MB/s | 20 |
| SHA-256, 64 KB | 1,638 MB/s | 98 MB/s | 17 |
| HMAC-SHA256, 512 B | 0.9 µs | 11.3 µs | 13 |
| X25519 | 59 µs | 422 µs | 7 |
| Ed25519 verify | 69 µs | 466 µs | 7 |
| ML-KEM-768 decapsulate | 70 µs | 136 µs | 2 |
| zlib inflate | 1,100 MB/s | 506 MB/s | 2 |

One run each. Rust wasm would differ, probably better for curves and hashes; AES
stays slow because wasm has no AES instruction.

What this means: for a 1 KB message, crypto in wasm costs tens of microseconds,
plus about 1 ms when a new ratchet key is needed. That is tolerable. For media,
TLS and history sync it is not. There are two further reasons to keep the
primitives native: software AES may leak keys through timing, and a host
function can take a key handle, so the module never holds the key.

### Libraries

| Library | Evidence that it builds to wasm | Verdict |
| --- | --- | --- |
| whatsmeow (Go) | My build above | Possible, too heavy for each account |
| whatsapp-rust / wacore | Its support matrix lists `wasm32-unknown-unknown` with a CI job; WASI is "unqualified". A related package publishes a 2.1 MB JavaScript bundle with protocol, Signal and media functions | Best candidate for a WhatsApp module or native connector |
| libsignal `protocol` crate | 17.6k lines; its direct dependencies are Rust crates. No mention of wasm in its Cargo or CI files. A forum post reports a failing build (randomness crate) with no confirmed fix | Plausible, needs work, AGPL |
| signal-cli | Java | No |
| TDLib | Official browser package; version 1.8.0 contains a 9.6 MB wasm file | Works, large, and brings its own database |
| grammers | No mention of wasm in the repository | Use natively |
| Telethon | Python | No |
| gmessages-client | Go; not built by me. Same runtime cost as other Go | Port to Rust |
| msgvault | SQLite and DuckDB through cgo | No, and not needed |
| Poppler | C++; not checked | Prefer a sandboxed native process |

### Which primitives must be host functions

- **Native, by measurement:** AES-GCM, AES-CTR, AES-CBC, SHA-256/512, HMAC,
  HKDF. Also AES-IGE for Telegram.
- **Native, for key handling and constant time:** X25519, Ed25519 (and Signal's
  XEdDSA variant), P-256, RSA, ML-KEM, PBKDF2 and scrypt.
- **Native, because the host has them:** TLS, HTTP, randomness, time.
- **Native because most connectors need them, not for speed:** inflate, gzip,
  zstd, brotli, JSON, regular expressions (the pattern library has a linear-time
  subset).
- **Native operators or a separate process:** MIME and HTML parsing. Image
  decoding and PDF extraction belong in a separate, sandboxed process. cfs
  already runs both as separate processes.
- **Can stay in the module:** protobuf decoding.

## 6. Rewriting

Sizes are my estimates. Basis: the connector's code lines in T, D, N, S and W,
reduced where one commit replaces a hand-written protocol. Treat them as
accurate within a factor of two. "TS" is pattern code.

| Connector | Now | Target | Estimate | What would be lost |
| --- | --- | --- | --- | --- |
| Gmail | about 37k of the 50.5k, plus msgvault | Pattern + native MIME, HTML and ARC operators | 2,500–3,500 TS; 1,200–2,000 Rust | msgvault's other importers; standard-tool SQL access; existing embeddings unless migrated |
| Google Calendar | 13.4k of the 50.5k, plus 4.9k in `shared/` | Pattern + recurrence operator | 2,500–4,000 TS; 600–900 Rust | The probe comparing local expansion with Google's, unless rewritten |
| Google Drive | 7.5k + 13.1k | Pattern to read; HTML and PDF operators. The document merge (`push/`, 7.9k) as a separate module or tool | 1,500–2,000 TS; 4,000–5,000 for push | Model-written slide descriptions, unless moved to an agent |
| WhatsApp | 7.5k + 4.9k Go | Native Rust connector on `wacore`, plus a pattern | 2,000–3,000 Rust; 800–1,200 TS | whatsmeow's record with Beeper's users; whatsapp-rust is younger |
| Signal | 18.1k | Separate Rust process on libsignal, plus a pattern | 3,000–4,000 Rust; 800–1,200 TS | signal-cli's completeness (groups, storage service, profiles). libsignal changes often and old clients stop working |
| Telegram | 4.7k | Native Rust with grammers, plus a pattern | 1,000–1,500 Rust; 700–1,000 TS | Telethon's maturity |
| Google Messages | 3.5k + 10.9k Go | Port the clean-room client to Rust | 5,000–6,500 Rust; 700–1,000 TS | Nothing, but the clean-room rules must hold during the port |
| Apple family (six connectors) | 40.8k + 3.4k Swift | Device helper that reads and writes, plus patterns | 5,000–7,000 on the device; 4,000–6,000 TS | Guards against schema changes and partial reads; they are a large share of `apple_reminders` and must be kept |
| Web view connectors (three) | 13.8k + kit | Extractors stay on the device; pattern receives records | 7,300 JavaScript kept; 300–600 TS each | Nothing in function |
| Epic | 5.2k + 1.3k auth | Pattern + RS384 with a key handle | 1,500–2,500 TS | Per-organization error handling must be ported carefully |
| Airtable, Discord, GitHub, Plaid | 15.6k | Pattern only | 600–1,300 TS each | Nothing |
| Linear, Readwise, Google Contacts | 4.2k | Pattern only | 300–600 TS each | Nothing |

**Sum of the table: about 19,000 to 31,000 lines of pattern code, 18,000 to
25,000 lines of Rust and device code, and 4,000 to 5,000 for the Drive document
merge; 7,300 lines of extractor JavaScript are kept.** Today it is about 300,000
lines in `connectors/`, 25,000 of Go and 13,000 in `gdrive`. The comparison is
not exact: the estimate leaves out tests, views, the claims pipeline, the host
features of section 7, `mcp_bridge`, and features nobody has listed.

**When a wasm module is the right choice.** None of the current connectors
requires one. Reasons to have them: a connector from someone who is not trusted
to extend the server; isolating a parser of hostile input; or shipping a
protocol change without a server release. WhatsApp, Signal and Google Messages
change on the provider's schedule, so the last reason is the strongest. `wacore`
as a module, against the same code natively, would be the most informative
trial.

**Things the pattern language lacks for this work** (from module 02's library
table; the operator library has only text, numeric, collection, search, tokenize
and vector operators):

- Operations on bytes: slicing, base64, hex, digests, inflate.
- Reading a response that partly fails to match. `JSON.parse` into a declared
  type faults, and there is no `try`. One malformed item would refuse a whole
  page. A decode that returns a result for each item is needed.
- Looking up a row by an outside identifier. "The system mints identity", so
  every connector needs a unique lookup from (connection, provider id) to row.
- Parsing dates in the RFC 3339 and RFC 2822 forms, with a time zone database.

The current HTTP connector (`runtime/core/server/src/connectors/http.rs`) is not
enough for the REST connectors:

- A response keeps six headers (`response_header`), and neither `Link` nor
  `Retry-After` is among them. GitHub's pagination uses the first and all pacing
  the second.
- A request may set five headers. Epic's required `Epic-Client-ID` would have to
  be a configured header.
- It connects to loopback only, so an external host needs a local proxy, and
  credentials are read at startup and rotate by restart
  (`docs/development/cf.md`). Refreshed OAuth tokens last about an hour.
- Responses go into rows, not blobs.

## 7. Host functions and operators, by coverage

Counts are of the 25 connectors that reach outside cfs: Gmail and Calendar
counted separately, the three web view connectors and six Apple connectors
individually, `mcp_bridge` included, and `fabric_lobby` and the local-file
connectors excluded.

| Rank | Capability | Connectors | Kind |
| --- | --- | --- | --- |
| 1 | Unique lookup by outside identifier; page of records and cursor in one commit | 25 | Engine |
| 2 | Tolerant decode of JSON into declared types, one result per item | 25 | Operator |
| 3 | Date parsing and time zones | 25 | Operator |
| 4 | Bytes, base64, SHA-256; blobs by hash with streaming in and out | about 20 | Operator and host |
| 5 | HTTP with credential handles, OAuth refresh with rotation, pacing by account, `Retry-After`, size limits, response to blob | 12, and media for 3 more | Host connector |
| 6 | Authenticated ingest from a device | 9 | Host |
| 7 | Webhook ingress: check HMAC or JWT, drop duplicates, wake one instance | 2 today (Gmail, Airtable, both through another server); GitHub, Linear, Drive, Calendar, Plaid and Telegram offer one | Host |
| 8 | HTML to safe text or Markdown | about 6 | Operator |
| 9 | Image decoding and thumbnails | about 6 | Separate process |
| 10 | Held connection with native keepalive, frame filter, ordered delivery, acknowledgment after commit | 4; IMAP later | Host connector |
| 11 | Protobuf decoding against a declared schema | 4 | Operator or module |
| 12 | Unlogged, transactional secret store with key handles; HKDF, HMAC, AES modes, X25519, Ed25519, P-256, ML-KEM, RSA | 4 messengers; Epic for RSA | Host |
| 13 | Recurrence expansion | 3 | Operator |
| 14 | MIME parsing and building | 2, but the largest volume | Operator |
| 15 | PDF text | 2–3 | Sandboxed process |

Ranks 1 to 5 make the eleven REST and GraphQL connectors possible as patterns.
Adding 8, 13 and 14 covers Gmail, Calendar and Drive, which hold most of the
data. Rank 6 covers the nine device connectors. Ranks 10 to 12 serve only the
messengers and are the hardest; test the push route of section 4 before building
rank 10.

## 8. Not checked

- The Weaver application, the auth broker, and how much of the 52,000
  connector-named lines outside `connectors/` would go.
- Whether the provider push routes work with our own endpoint; Signal's queue
  retention; how services treat short connections.
- Any Rust build, native or wasm. Startup and memory of Rust modules are
  therefore unknown here.
- A wasm engine other than V8, including ahead-of-time compilation and its
  effect on the trusted computing base.
- Whether the operators and clauses cited from the labs specification are fully
  built, beyond the operator library's directories and the HTTP connector's
  source.
- The category shares were not verified by a second reading.

## Public sources

- msgvault: https://github.com/wesm/msgvault (v0.18.0 source read)
- whatsmeow: https://github.com/tulir/whatsmeow (commit 8b41cfe6d9c4 read); its
  Signal library, tag v0.2.2: https://github.com/tulir/libsignal-protocol-go
- whatsapp-rust: https://github.com/oxidezap/whatsapp-rust; package:
  https://www.npmjs.com/package/whatsapp-rust-bridge
- libsignal: https://github.com/signalapp/libsignal; build report:
  https://users.rust-lang.org/t/getrandom-version-conflict-error-building-a-wasm/132355
- libsignal-service-rs: https://github.com/whisperfish/libsignal-service-rs;
  signal-cli: https://github.com/AsamK/signal-cli
- MollySocket: https://github.com/mollyim/mollysocket
- Signal linked devices:
  https://support.signal.org/hc/en-us/articles/360007320551
- WhatsApp linked devices: https://faq.whatsapp.com/647349420360876 and
  https://faq.whatsapp.com/378279804439436
- Telegram: https://core.telegram.org/api/updates,
  https://core.telegram.org/api/push-updates,
  https://core.telegram.org/mtproto/service_messages; grammers:
  https://github.com/Lonami/grammers; TDLib for browsers:
  https://www.npmjs.com/package/tdweb
