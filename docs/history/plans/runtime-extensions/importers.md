---
status: historical
created: 2026-12-22
archived: 2026-12-22
reason: "Options for importers on the compiled row runtime as of 2026-12-22."
---

# A sleeping importer should be a few rows, with a shared host holding the sockets

What prevents tens of thousands of importers on one machine is the process each
account has today. The session behind it is small and almost always idle. Only
four connectors hold a socket on the server, and even some of those may be able
to wake through a push message.

## What the 29 connectors need

| Form | Count | Connectors | What the platform lacks |
| --- | --- | --- | --- |
| Fetch on a schedule | 11 | Gmail, Google Calendar, Drive, Google Contacts, GitHub, Linear, Readwise, Airtable, Plaid, Epic, Discord | Schedule, external HTTPS, sign-in and token refresh |
| Hold a socket | 4 | WhatsApp, Signal, Google Messages, Telegram | A host for the sockets, and a store for session keys |
| Pushed by the person's device | 10 | Six Apple sources, two local sources, location, browser context | Little on the server. A verb call works today. Each source needs a helper on the device. |
| Read from a page in the person's web view | 3 | Google Voice, Amazon, YouTube Music | As above |
| Fabric only | 1 | Lobby | Nothing in principle |

## What 10,000 accounts would cost

| Arrangement | Memory | Basis |
| --- | --- | --- |
| One process per account, as today | 170 to 850 GB | Physical footprint of 17 to 85 MB each, measured on one production instance and multiplied. Resident memory was higher, 32 to 144 MB. |
| One open space per account with an outside process subscribed | 12.6 GiB and 120,000 file handles | Calculated from the 15 December load test |
| Socket in a shared host, state in a parked space | 0.15 to 0.3 GB | Estimated from published figures. It needs a measurement. |
| Webhook, no socket | None while idle | One row for the cursor and the subscription's expiry |

A messaging account had something to do for a very small share of the day, and a
busy mailbox for a small share.

## The proposed shape

```mermaid
flowchart LR
  S["Services: webhooks, HTTPS APIs, messenger sockets"]
  H["Connector host: sockets, keepalives, tokens, pacing, retries. Nothing for one service."]
  I["Importer instance, parked when idle: rows, cursor and session keys, all in one commit"]
  S -- "frames, replies" --> H
  H -- "requests, acknowledgments" --> S
  H -- "ordinary events" --> I
  I -- "outbox requests" --> H
```

Services send webhooks, answer fetches and hold sockets with a connector host
outside the server. The host holds sockets, signs requests and refreshes tokens.
It sends ordinary events to a parked importer instance on the server, which
stores rows, the cursor and session keys in one commit. Outgoing requests return
to the host through the outbox.

The host contains only general networking. What is specific to a service comes
from the [connector's author](wasm-and-crypto.md#where-connector-code-lives).
The host does not subscribe to anything, so an importer's space can park. It
writes as a sender that cannot read. An acknowledgment leaves only after the
commit that stored the message, because it is an outbox request of that commit.

## A fetching importer is an ordinary pattern

```tsx
// Illustrative, not compiled.
interface State {
  issues: PerSpace<Default<Issue[], []>>;
  cursor: PerSpace<Default<string, "">>;
}

const store = handler<{ page: Page<Issue> }, State>(({ page }, state) => {
  for (const item of page.items) {
    const id = item.id;                           // a local value, so the lookup uses an index
    const known = state.issues.find((r) => r.id === id);
    if (known === undefined) state.issues.push({ id, title: item.title, status: item.status });
    else {
      known.title = item.title;
      known.status = item.status;
    }
  }
  state.cursor = page.next;                       // same commit as the rows
});

const poll = handler<void, State>((_, state) => {
  // NEW: the reply arrives as an event for `store`. Tokens never reach the pattern.
  linear.get<Page<Issue>>(`/issues?after=${encodeURIComponent(state.cursor)}`, { reply: store });
});

every("10m", poll, { whenEmpty: "double", max: "6h" });   // NEW: schedule with backoff
onWebhook("linear", poll);                                // NEW: a webhook is only a hint
```

Webhooks can be lost, repeated or out of order, and Gmail's subscription lapses
after seven days. So each importer keeps a cursor and a slow poll, and the
webhook only makes the next poll happen sooner. Most polls find nothing today,
which is why the interval should grow while nothing arrives.

## Where to hold a socket

### Option A: no socket, wake by push

Telegram documents a plain HTTPS push for user accounts. whatsmeow contains a
web push registration for WhatsApp, and the specification in CFS records one for
Google Messages. The importer would connect only when something arrives.

Advantages:

- No memory while idle and no keepalives
- The same path as every other webhook

Limits:

- Untested whether WhatsApp and Google accept an endpoint that the operator runs
- How the services treat many short connections is not known
- No such path was found for Signal

### Option B: a connector host outside the server

```rust
// NEW, in the connector host.
struct Held { account: AccountId, instance: InstanceId, verb: VerbId, module: ModuleHash, wire: WireState }

/// Calls the connector's module in its confined process, without waking the pattern.
fn on_frame(held: &mut Held, bytes: &[u8]) -> Action;   // Ignore, Reply(bytes) or Deliver(bytes)
fn on_keepalive(held: &mut Held) -> Action;
```

Advantages:

- Should work for all four messengers. No rule was found that requires an answer
  within seconds of a message. For Google Messages the effect of a late answer
  is not known.
- A fault in a parser of remote input stays outside the server
- Needs no change to the engine for the parts that fetch and receive webhooks

Limits:

- WhatsApp and Telegram keepalives are encrypted, so the [connector's
  module](wasm-and-crypto.md) has to run for each one. For 10,000 accounts on
  each, that is about 570 a second.
- Depends on the module trial, most of all for Signal
- A restart reconnects every account of that protocol, so it has to be spread
  out

### Option C: sockets inside the server

Advantages:

- One process less, and no second identity to authorize

Limits:

- More code that reads remote input runs beside the kernel
- A server release drops every connection

**Recommendation: try A first, and build B for what A cannot cover.**

Build B in any case as the place for tokens, external HTTPS and webhooks. All 11
fetching connectors need those, and only four connectors need sockets.

## Session keys need their own store

WhatsApp and Signal change their keys with every message. The new keys must be
saved together with the message, before it is acknowledged. Ordinary rows give
that, but they are wrong for keys. The space's log keeps earlier values and the
seeds used for random numbers, until it is trimmed (STORE-31, STORE-32). Three
things would follow:

- Deleted message keys would stay readable until then.
- New private keys could be computed again from the log.
- A restored backup could reuse an encryption counter, which breaks the
  encryption.

The proposal is a small secret store that commits in the same transaction. It is
never logged, exported or undone, takes its randomness from the operating
system, and refuses to connect after a restore.

Keys and message are saved in two databases today. One commit for both, with the
acknowledgment, would be safer.

## Who registers with Google, Linear and the others?

Every OAuth service wants a registered client with a name, a secret and a
redirect address. The declaration names the service and the scopes. It should
not say whose registration is used, because the answer differs by service.

|  | The author's registration | The operator's registration |
| --- | --- | --- |
| The person sees | "Ada's Linear importer wants access" | "Your Fabric server wants access" |
| Redirect address | On the operator's domain. Linear and GitHub ask for no proof of ownership on the pages read for this study. **Google requires a domain that the registering party owns or is authorized to use.** | On the operator's own domain, so it fits every service |
| Client secret | The author must give it to every operator, or the service must accept PKCE without a secret. Linear does. For the others it was not checked. | Stays with the operator |
| Google's review and yearly assessment | Falls on the author, for servers the author does not run | Falls on the operator, whose server holds the data |
| A new connector | Works as soon as the author has registered | Waits until the operator has registered with that service |
| A misbehaving connector | The service blocks that author's client | The service may block the operator's client, and with it every connector for that service |

Zapier uses the first form: whoever owns the integration supplies the client,
and Zapier supplies the redirect address. n8n uses the second on its own cloud.
On a self-hosted n8n each person or operator registers a client.

```tsx
// Illustrative. The declaration is the same in every case.
signIn: { service: "linear", scopes: ["read"], client: { id: "a1b2…", pkce: true } },   // author's client, no secret

// NEW, in the operator's settings. Tried in this order; the connector never sees which was used.
clients: {
  google: { use: "operator", scopes: ["gmail.readonly"], connectors: "reviewed" },
  "*":    { use: ["author", "person"] },                  // the person can paste in a client of their own
}
```

**Suggestion: the author's registration by default, the operator's for Google,
and the person's own as an alternative.**

For Gmail, the author's registration does not work in practice. The redirect
would have to point at the author's domain, and the author would have to pass an
assessment of servers that other people run.

**This limits "the user decides" for Gmail.** With the operator's registration,
the operator answers to Google for every connector that uses it. So the operator
has to review connectors that ask for Google's restricted scopes. A person can
avoid that with their own client, which Google exempts from review for use by a
few people they know. One argument may shorten the review: a connector cannot
send data anywhere the person has not approved, because the server enforces it.
Whether Google's assessors accept that has not been asked.

Read on 22 December: Google's [OAuth
policies](https://developers.google.com/identity/protocols/oauth2/policies),
[verification requirements](https://support.google.com/cloud/answer/13464321)
and [restricted
scopes](https://developers.google.com/identity/protocols/oauth2/production-readiness/restricted-scope-verification);
[Zapier](https://docs.zapier.com/integrations/build/oauth.md);
[n8n](https://docs.n8n.io/integrations/builtin/credentials/google/oauth-single-service/);
[Linear](https://linear.app/developers/oauth-2-0-authentication);
[GitHub](https://docs.github.com/en/apps/oauth-apps/building-oauth-apps/creating-an-oauth-app).

## How much code goes away

| Part of the connector code | Share | After the move |
| --- | --- | --- |
| Storage, reading, search, status, runners | 49% | Supplied by the platform |
| Normalizing and syncing | 19% | Pattern code, and smaller |
| Sign-in, and writing back | 17% | Mostly one host feature and the outbox. Rules specific to a service stay. |
| Transport and decoding | 10% | Stays, as patterns with general native decoders, or as modules |
| Evidence about people | 6% | Moves to the [claims pipeline](claims-and-people.md) |

The connector directory holds about 299,000 lines without tests. The estimate
for a rewrite is 19,000 to 31,000 lines of patterns and 18,000 to 25,000 lines
of Rust and device code, including the modules, accurate within a factor of two.
It leaves out tests, views and the new host features.

**msgvault can be replaced.** CFS uses about 3,400 lines of its sync code, plus
its store, and wraps it in about 18,800. A replacement needs a response that
goes straight to blob storage, a native MIME parser and search in message
bodies. Its other importers would be lost and so would the archive as one file,
so the raw mail should stay exportable.

## What patterns lack for this work

| Capability | Connectors that need it |
| --- | --- |
| A dependable lookup by an outside id. It works, but written as `r.id === e.id` it silently reads every row in the version tested. Nothing enforces that an id is unique. | 25 |
| JSON decoding that reports one bad item and keeps the rest. Today one malformed item refuses the page. | 25 |
| Date parsing with time zones | 25 |
| Bytes, base64, SHA-256, and blobs by hash | about 20 |
| HTTPS with token refresh, pacing, `Link` and `Retry-After`. Today's connector drops both headers, and the documented setup reaches outside services only through a local proxy. | 12 |
| Records pushed by a device | 9 |
| HTML to Markdown and MIME, built in. Recurring dates in a pattern library, outside the runtime. | 2 to 6 each, but most of the data |

The first five rows are enough for the fetching connectors. Gmail, Calendar and
Drive need the last row too.

## Loading a mailbox is still too slow

The recorded rate for messages with bodies is 149 rows a second, and 119 toward
the end of 215,000 messages. The target is 400. One thread mirrors all stores in
order today, so loading an old mailbox also delays new messages. New messages
need a lane of their own, and the insert rate needs separate work before a large
mailbox moves.

## Questions that are not engineering

- **Google.** A shared host that holds Gmail tokens for many people needs a
  yearly outside security assessment.
- **Telegram.** Its API terms, section 1.5, restrict AI uses of API data. How
  they apply to a person's own messages is open.
- **One address for thousands of sessions.** No provider publishes a rule on
  many accounts per address. Ask the providers first.
- **Licenses.** libsignal is AGPL-3.0. signal-cli and the Signal library inside
  whatsmeow are GPL-3.0. What this means for shipping or hosting them is a legal
  question. A Rust WhatsApp library under the MIT license exists, and the origin
  of its Signal part was not checked.

## Order

1. Connector host with tokens, external HTTPS and webhooks, all from
   declarations. Move Linear and Readwise first, because they are small and
   rarely change. At the same time, run the [module trial](wasm-and-crypto.md)
   for WhatsApp.
2. Scheduled wake in the runtime.
3. Gmail, once insertion is fast enough and MIME and blobs exist.
4. Test push for WhatsApp, Telegram and Google Messages. Then build the socket
   host for what remains.
