---
status: historical
created: 2026-12-22
archived: 2026-12-22
reason: "Options for connector modules and crypto as of 2026-12-22."
---

# Connectors are third-party code, so messenger protocols have to be modules

Neither the server nor the connector host should contain anything written for
one service. For most connectors that is easy: they are a pattern plus a few
declared facts. The four messengers need a module that runs in a confined
process, with crypto and networking supplied by the host.

## Where connector code lives

| Place | Written by | Contents |
| --- | --- | --- |
| Server | The platform | General formats: MIME, HTML, dates. Nothing for one service. MIME and HTML are meant to become modules later. |
| Connector host | The platform | General networking: HTTPS, sockets, OAuth, webhook checks, pacing, crypto, a store for secrets. Nothing for one service. |
| Declaration | Connector's author | Data only: addresses, sign-in settings, kind of webhook signature, rate limits |
| Pattern | Connector's author | Paging, cursors, mapping of fields, views, writing back |
| Module, only where needed | Connector's author | The protocols of WhatsApp, Signal, Google Messages and Telegram, and unusual file formats |

```tsx
// Illustrative. NEW: the host reads this as data and runs none of it.
export const linear: Connector = {
  hosts: ["api.linear.app"],                       // the only addresses it can reach
  signIn: { kind: "oauth2", authorize: "https://linear.app/oauth/authorize",
            token: "https://api.linear.app/oauth/token", scopes: ["read"] },
  webhook: { check: "hmac-sha256", header: "Linear-Signature" },
};

export const whatsapp: Connector = {
  hosts: ["web.whatsapp.com"],
  socket: { kind: "websocket", module: "sha256:71c0…", keepAlive: "25s" },
};
```

25 of the 29 connectors should need no module. The eleven that fetch, the ten
that the person's device pushes, the three read in a web view and Lobby can be
patterns. The device sources need the same treatment as the host: one general
helper that reads what the person approved, with the connector supplying the
queries. That helper was not studied in detail.

## Keeping a socket alive without code for the service

Keepalives for WhatsApp and Telegram are encrypted, so a general socket cannot
send them. The module does it instead, which works if it has two parts:

```rust
// NEW: both parts belong to the connector's module and run in a confined process.

/// Runs for each frame and keepalive. Its state is a few KB in the host's memory.
/// It cannot reach the space, so the space stays parked.
fn wire(state: &mut WireState, input: Input) -> Action;   // Ignore, Reply(bytes) or Deliver(bytes)

/// Runs only for a delivered frame. Keys, rows and the answer commit together.
fn session(frame: &[u8]);
```

With 10,000 accounts each on WhatsApp and Telegram, that is about 570 short
calls a second. Starting a module instance takes microseconds in published
figures, so this should fit in one core. It has not been measured. After a
restart of the host the connection state is gone, and the account signs on again
with its stored keys.

## What changes when the author is not trusted

| Risk | Answer | What remains |
| --- | --- | --- |
| A module breaks out of the engine | One confined process per connector, without files or network. It reaches only accounts that already use this connector. | Faults in the operating system's confinement |
| It sends the person's data elsewhere | The host connects only to the declared addresses | Data can still go to other accounts on the same service |
| It acts as the person, for example sends a message | For HTTPS, the host sees each request, so writing can need the person's confirmation | **For encrypted messengers the host cannot tell an acknowledgment from a message.** The person has to trust the module with that account. |
| It invents or changes messages | Rows carry which connector and version decoded them | "From Ada" means "this connector says it is from Ada" |
| It leaks keys | Keys are handles, and the host does the crypto | The module still sees message text |

The third row is the important one. Installing a messenger connector is a
decision about the account, and it should be shown that way: who wrote it, which
addresses it reaches, and that it can send as the person.

## Crypto in a module is 100 times slower in two cases

| Operation, 64 KB | Native | Compiled module | Slower by |
| --- | --- | --- | --- |
| AES-256-GCM | 3,032 MB/s | 31 MB/s | 98x |
| AES-256-CTR | 4,218 MB/s | 60 MB/s | 70x |
| AES-256-CBC, decrypt | 987 MB/s | 50 MB/s | 20x |
| SHA-256 | 1,638 MB/s | 98 MB/s | 17x |
| X25519, one exchange | 59 µs | 422 µs | 7x |
| zlib, decompress | 1,100 MB/s | 506 MB/s | 2x |

These were measured on an Apple silicon Mac with Go's standard library in V8,
one run each. Rust may do better on hashes and curves. AES stays slow, because a
module cannot use the processor's AES instructions. The second case is an
interpreter: one published benchmark found crypto 150 to 830 times slower there.

For a short text message, compiled crypto costs tens of microseconds, plus about
a millisecond when a new key is needed. That is acceptable. For media, a first
history load and TLS it is not. Two other reasons to keep crypto native apply at
any size: the module never holds the keys, and native code protects better
against timing attacks.

## What each choice adds to the trusted code

| Choice | Trusted code | Speed | Notes |
| --- | --- | --- | --- |
| Wasmtime inside the server | Adds the engine and its compiler | Near native, except crypto | 94 of its 118 security advisories are from 2026, and seven of those were critical. Most came from much more intensive searching. |
| Pulley, Wasmtime's interpreter | Still includes the compiler | About 10x slower | One of the critical compiler faults affected it too |
| Wasmi inside the server | Adds an interpreter and no compiler | Slow | Smaller, with less scrutiny. Crypto must be native. |
| **Any engine in a confined process** | Adds nothing to the kernel | Near native, plus one copy each way | The pattern compiler already runs this way, without files or network and with limits on memory and time |
| Compiled in advance elsewhere | Still trusts the compiler's output | Fastest start | The output must be signed. A forged file can run any code in the process. |

## Option A: a module as a pure function behind a request

```tsx
// NEW: a module is named by its hash. It has no files, network, clock or randomness.
const statement = wasmModule<{ raw: Blob }, Statement>("sha256:9f2c…", { memoryMb: 64, ms: 2000 });

const parsed = statement({ raw: file.raw });   // same form as fetchJson: result, pending, error
return { total: parsed.result?.total, pending: parsed.pending };
```

Advantages:

- The runtime already has this form: a request whose answer is stored by the
  hash of its input. Caching, limits and labels come with it.
- The output's label is the label of the input, so a module can hold private
  data without being trusted

Limits:

- Not usable for keys that change with each message
- One request per item is too slow for thousands of rows, so inputs should be
  batches

## Option B: a module as a step of a session

```rust
// NEW: the functions the session part may call. All are synchronous.
extern "host" {
    fn state_get(key: &[u8]) -> Option<Vec<u8>>;
    fn state_put(key: &[u8], value: &[u8]);        // saved with the message, or not at all
    fn send(bytes: &[u8]);                         // leaves after the commit
    fn emit(verb: u32, bytes: &[u8]);              // becomes the event's rows

    // Keys are handles. The module never sees the bytes.
    fn x25519(secret: Key, public: &[u8; 32]) -> Key;
    fn hkdf(input: Key, salt: &[u8], info: &[u8]) -> Key;
    fn aes_gcm_open(key: Key, nonce: &[u8; 12], aad: &[u8], data: &mut [u8]) -> bool;
}
```

Advantages:

- Fits messengers: one frame in, then keys, message and acknowledgment in one
  commit
- A new instance per frame, so nothing stays in memory between messages
- Whoever maintains the connector ships a fix, without a release of the platform

Limits:

- The library has to be split into steps. Most expect to own their socket and
  database.
- Needs the [secret store](importers.md#session-keys-need-their-own-store) first
- The engine cannot check what the module writes beyond its types
- The crypto functions must stay general. A mode only one service uses, such as
  Telegram's AES-IGE, runs inside the module and is slower.

## Option C: existing programs in a confined process, only while awake

A connector could also bring a native program, such as one built on whatsmeow.
It would start when a push message arrives, catch up, and stop.

Advantages:

- Uses today's libraries almost unchanged
- Also allows third-party code, because the process is confined

Limits:

- Depends on push, which is documented for Telegram and untested for WhatsApp
  and Google Messages
- 17 to 85 MB for each awake account, so roughly 2 to 17 GB if 1 to 2% of 10,000
  accounts are awake at once
- A separate build for each processor and system, and whole programs to confine

**Recommendation: B for messengers, A for unusual formats, C only as a bridge if
the trial of B fails.**

Until a messenger has a module, it can stay in today's CFS process. No native
code for a single service goes into the host, not even at first, because it
would be hard to remove later.

## What each messenger would need

| Service | Candidate | What is known |
| --- | --- | --- |
| WhatsApp | wacore, from whatsapp-rust (Rust, MIT) | Its project tests a WebAssembly build. Best first trial. whatsmeow (Go) also builds, but takes 140 ms to start and 15.5 MB, too heavy for each message. |
| Google Messages | A Rust port of the Go client in CFS | About 4,200 lines of protocol and crypto to port, keeping the clean-room rules |
| Telegram | grammers (Rust, MIT or Apache-2.0) | Its repository does not mention WebAssembly. Not tried. With Telegram's push, no socket may be needed. |
| Signal | libsignal (Rust, AGPL-3.0) | **The largest risk.** One forum post reports a failing build, with no confirmed fix. signal-cli is Java and cannot become a module. |

msgvault does not become a module. A pattern with the general mail parser
replaces it. Image and PDF tools stay in a confined native process, as today.

## Suspending a module does not help

No engine studied can save a module in the middle of a call. Saving its memory
between calls ties the copy to one exact version and stores whatever secrets
were in it. Durable execution systems reach the same answer by another route:
keep explicit state, run short steps, and start with current code each time. In
this runtime that is rows and handlers.

## Test before building

This test now decides whether messengers can move at all, so it should run
early. Split `wacore` into the two parts, run it with crypto from the host on
recorded frames, and run the same code natively beside it. Measure time per
frame and per keepalive, memory for each idle account, and start time. Under 5
ms per frame and 0.5 ms per keepalive would be enough. In parallel, try to build
libsignal as a module.
