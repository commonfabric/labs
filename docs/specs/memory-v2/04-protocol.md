# 4. Protocol

The protocol defines how clients communicate with the memory server. The
current implementation uses WebSocket transport, a lightweight JSON
request/response framing layer, and session-scoped catch-up sync frames for
data delivery.

The major protocol change in this revision is that live data updates are no
longer tied to the invocation id of an individual subscription. The server
tracks a session's active watch set and the client's integrated `seenSeq`, then
pushes whatever that session needs to catch up.

## Status Note

This chapter tracks the currently shipped wire behavior for the memory-v2
rewrite. In particular:

- the handshake is `hello` / `hello.ok`, not a bare `{ "protocol": ... }`
  declaration
- request messages are plain JSON envelopes; transport-level UCAN framing
  remains deferred for this pass
- the toolshed v2 websocket route requires a signed `session.open`
  invocation whose subject, challenge, audience, and session descriptor match
  the current request, or, where the server advertises `connectionAuth`, a
  `session.open` naming a principal a signed `connection.auth` authenticated
  on the same connection
- the server ACL policy gates session opens and commands when enabled
- fresh spaces require a space-identity- or service-authorized ACL genesis
  transaction before ordinary writes
- deleting a space (section 4.5.1, INV-15) is implemented: the server admits
  its sole member's deletion commit, revokes the space's sessions with the
  reason `deleted`, and refuses the space from then on
- the client in this repository handles the `deleted` marker and
  `session/revoked` reason, which the server sends once a space is deleted.
  Every client in use, those built outside this repository included, fails
  safely on both before any space is deleted: a deleted space crashes none of
  them and stops none from handling the spaces still live
  ([the order it lands in](../../plans/random-space-identities.md#deleting-a-space))
- instance-naming admission (sections 4.1.1 and 4.1.2, INV-16) is enforced
  by the server, which advertises `instanceNameMark`, records the mark and
  admits opens and commits by it. A client whose runtime names instances
  declares `instanceNames: true` in every open and requires
  `instanceNameMark`, and a client keeps the `session/revoked` reason
  `instance-names` as the refusal `clientUpdateRequired` marks. The runtime's
  `instanceNames` flag is off by default and no environment sets it, so no
  deployed runtime declares naming and no deployment's posture names
  instances
- route-level `Origin` enforcement remains deferred
- session resume remains keyed by caller-supplied `(space, sessionId)` rather
  than a server-issued, principal-bound identifier
- the public one-shot read surfaces are `graph.query`, `entity-id.list`,
  `entity-id.exists`, `history.list`, and `branch.list`
- watch-set mutations return inline `sync` payloads; a pushed frame retracts a
  document a write left no watch reaching, and a client shrinks its watch set
  explicitly
- delivering schema documents by reference (`syncCidReferencesV1`, sections
  4.1.1 and 4.2.3) is implemented as an experimental option that servers offer
  by default and clients take only when they opt in, so a client that has not
  receives each schema document with its body

## 4.1 Transport

### 4.1.1 WebSocket

The WebSocket transport provides a persistent, bidirectional channel for:

- commands from the client
- final receipts from the server
- session-scoped sync effects from the server

The client MUST declare its protocol version in the first WebSocket message:

```json
{
  "type": "hello",
  "protocol": "memory",
  "flags": {
    "modernCellRep": true,
    "stableExpressionResultIds": true,
    "messageCompressionV1": true,
    "syncSchemaTableV2": true,
    "syncLabelTableV1": true,
    "commitLabelTableV1": true,
    "groupedCommitReadsV1": true,
    "verdictCatchUpMarkers": true,
    "entityIdListing": true,
    "entityIdPagination": true,
    "entityIdLookup": true,
    "sessionHoldings": true,
    "sessionReadCeiling": true,
    "presenceV1": true,
    "sessionClose": true,
    "admissionNotice": true,
    "elidedVerdicts": true,
    "syncPartsV1": true
  }
}
```

If the server accepts the protocol, it returns:

```json
{
  "type": "hello.ok",
  "protocol": "memory",
  "flags": {
    "modernCellRep": true,
    "stableExpressionResultIds": true,
    "messageCompressionV1": true,
    "syncSchemaTableV2": true,
    "syncLabelTableV1": true,
    "commitLabelTableV1": true,
    "groupedCommitReadsV1": true,
    "verdictCatchUpMarkers": true,
    "entityIdListing": true,
    "entityIdPagination": true,
    "entityIdLookup": true,
    "sessionHoldings": true,
    "sessionReadCeiling": true,
    "presenceV1": true,
    "sessionClose": true,
    "admissionNotice": true,
    "sessionReportV1": true,
    "patternLifecycle": true,
    "patternLifecycleOrigins": true,
    "patternLifecycleScopes": true,
    "servedRequests": true,
    "spaceInvites": true,
    "spaceInvitesRevision": true,
    "branches": true,
    "syncCrossingsV1": true,
    "watchRemoveV1": true,
    "syncPartsV1": true,
    "watchSetPartsV1": true
  },
  "sessionOpen": {
    "audience": "did:key:z6Mk...",
    "challenge": {
      "value": "64 hex characters",
      "expiresAt": 1760000000
    }
  }
}
```

If the server does not support the requested version or the required data-model
flags do not match what it implements, it returns a typed error response and
does not mark the connection ready.

A server given a limit on client messages other than the default also sends
`messageSlots` in `hello.ok`: the most slots it reads in one message from this
connection's client. A slot is a place a value fills or leaves absent, an array
counting as its length and a record as its number of members, and the default
is 1,000,000. A direct client holds each request to the advertised limit in
place of the default: it stages a watch set in parts that fit it, and refuses,
unsent, a commit that does not. The client measures a request by the values it
writes out, and the server by the slots those values stand for, and the two
counts differ. The client counts values that fill no slot, the request's root
among them, so it can refuse a dense request at the limit that the server would
read. A sparse array's absent places count for the server alone, so a commit
whose array holds few values at indices past the limit passes the client and is
refused by the server on receipt. A client that does not read the field keeps
to the default, which a server's limit is never below. A `messageSlots` that is
not a safe integer at or above the default fails the handshake. A routed
connection takes its bounds from the router instead (`routerFrameSlots`,
[routed Mode A](routed-mode-a.md)).

`stableExpressionResultIds` declares the expression result identity contract:
`ifElse`, `when`, and `unless` key their result stores on the owning piece and
output spot. It is inherent to the build, and an absent marker means false.
The server accepts a wire-compatible `hello` without this marker, but refuses
every `session.open` on that connection with `SessionRevokedError` and
`clientUpdateRequired: true`, before
authorization, store opening, or session restoration. A reconnecting client
treats this verdict as terminal for the session, dropping its pending commits
and watches. Refusing at session admission uses that terminal path even in
clients that retry server-rejected handshakes.

A client requires the server to advertise the same marker in `hello.ok` and
otherwise fails the connection permanently. This prevents a runtime from
joining a server that admits incompatible expression writers. Browser tabs
must reload and CLI clients must update to a build carrying the marker.
Backend replacement must disconnect existing sockets so their next session
open passes through admission; publishing shell assets alone does not apply
the gate to workers already running in tabs. This changes admission, not the
stored document format, and requires no document migration.

`hello` and `hello.ok` are always ordinary memory text messages. When both
peers advertise `messageCompressionV1`, either peer may send later messages as
a versioned binary compression envelope. Its fixed header is followed directly
by one gzip member:

```text
bytes 0..3   ASCII "mcmp"
byte 4       envelope version 1
bytes 5..8   uncompressed UTF-8 byte length, unsigned 32-bit big-endian
bytes 9..    raw gzip bytes
```

A binary first frame violates the protocol because the connection has not yet
exchanged `hello`. Any binary frame on a connection that did not negotiate
`messageCompressionV1` is likewise a protocol violation. Memory WebSocket
hosts close the connection with WebSocket code 1003 in both cases.

A peer expands the binary frame before decoding the memory message inside it.
Messages below 1,024 UTF-8 bytes stay in their ordinary text form, as do
messages whose binary envelope would not be smaller. Receivers therefore accept
both ordinary text and compressed binary messages after negotiation. Expansion
is limited to 256 MiB per envelope and must produce exactly the declared byte
count. Compression work preserves WebSocket message order in both directions.

The capability defaults to `false` when absent. A new peer connected to an old
peer consequently keeps every message in the ordinary form. Each reconnect
starts again with an uncompressed `hello`; compression from the previous
connection does not carry across WebSocket boundaries.
The local `setMessageCompressionConfig(false)` rollback override suppresses
advertisement on clients and servers, keeping connections text-only even when
both builds support compression.

After compression negotiation, a client may change the send mode in both
directions without reconnecting by sending an ordinary text control frame:

```json
{
  "type": "memory.compression",
  "requestId": "debug-1",
  "enabled": false
}
```

The server applies the requested mode to its later sends and returns the same
control frame as an acknowledgement. It returns `enabled: false` when the
connection did not negotiate compression. Both peers continue accepting text
and binary frames after a negotiated connection disables sending compression,
so compressed work already in flight remains valid. Control frames share the
application-message queues and therefore cannot reorder the messages around
them.

The browser shell exposes this exchange as
`await commonfabric.setMemoryMessageCompression(false)`. Passing `true`
re-enables compression on connections which negotiated the capability.

Memory hosts include `sessionOpen.audience` and `sessionOpen.challenge` in
`hello.ok`. The audience is the server DID the client must sign for. Toolshed
uses its service identity DID. The standalone memory host uses a stable
deterministic DID. The public memory client rejects a server that omits either
field.

#### Server Audience Ownership

The audience value identifies the memory server or service that may accept the
signed `session.open`. It is part of the signed invocation, so changing it
invalidates signatures made for the old value.

Production toolshed deployments own this value through the toolshed service
identity. That DID must be stable across restarts and across horizontally scaled
instances that serve the same logical memory endpoint. All instances behind one
toolshed memory endpoint must advertise the same audience. Otherwise a client
can sign for one instance and fail when routing sends it to another instance.

Changing the toolshed service DID is an audience rotation. During rotation,
clients must discover the new value from `hello.ok` and sign new
`session.open` or `connection.auth` requests for it, according to the
negotiated authentication mode. Existing open sessions can continue only
while their connection remains alive and keeps using challenges issued by the
server that accepted them. Reconnects and new sessions must use the new
audience. Operators should coordinate rotation with deployment routing and
client reconnect behavior.

Standalone and test memory hosts may use a deterministic local DID, but they
still need to advertise an audience. The public client treats a missing audience
as a protocol error.

The challenge is scoped to this WebSocket connection. The current
implementation generates 32 cryptographically random bytes and encodes them as
64 hexadecimal characters. The challenge expires at `expiresAt`, in unix
seconds. A client using signed `session.open` signs the challenge and audience
into its next invocation. The server accepts that signed-open challenge only
once. After a successful `session.open`, the response includes a new
`sessionOpen.challenge`, which a signed-open client uses for its next open on
the same connection. With `connectionAuth`, the client keeps the audience and
initial challenge from `hello.ok` across session opens, and asks for a fresh
challenge with `connection.challenge` when a key must sign again.

`persistentSchedulerState` was RETIRED 2026-08-04 (server-execution v2
Phase 1 stage C: the persisted observation form was deleted and reduced
to the `scheduler_basis` index — see
[the archived spec](../../history/specs/persistent-scheduler-state.md)).
The server no longer advertises or reads it; an old client that still
advertises it connects normally (optional-capability flags tolerate
mismatch) and takes the flag-absent path it already handled.

`syncSchemaTableV2` advertises support for the hash-keyed schema table described
in [Session Sync Payload](#423-session-sync-payload). It defaults to `false`
when absent. The server sends compact sync payloads only when both peers
advertise the capability; otherwise it sends the historical fully expanded
shape.

`syncLabelTableV1` advertises per-sync label and label-path tables, independently
of schema tables and message compression. It is a build capability, always
advertised by this build, and defaults to `false` when absent. The server
compacts labels and paths only
when both peers advertise it. A client refuses a sync carrying either table
unless the connection negotiated the capability.

`syncCidReferencesV1` advertises that the peer delivers, or takes, schema
documents by reference
([content-addressed-schemas.md](../content-addressed-schemas.md#delivery-by-reference)).
It defaults to `false` when absent. The server sends an upsert marked
`byReference` (section 4.2.3) only on a connection where both peers advertised
it, and a client refuses a sync carrying one otherwise. A client connected to
an older server, and an older client connected to any server, receive every
schema document with its body, as without the flag. It is an experimental
option ([`EXPERIMENTAL_OPTIONS.md`](../../development/EXPERIMENTAL_OPTIONS.md))
with a switch on each side: a server advertises it unless its deployment turns
it off, and a client advertises it only when its runtime, or the host
embedding it, opts in. Since both must advertise it, a client that does not
opt in sees no change, and a deployment that turns it off delivers bodies to
every client.

`commitLabelTableV1` independently advertises label and label-path tables for
client `transact` requests and server transaction acknowledgments. This build
advertises `true`; omission means `false`. Both peers must advertise it before
either endpoint compacts transaction metadata.
`syncLabelTableV1` authorizes only server sync encoding and does not authorize
compact commits. See [commit metadata encoding](#negotiated-commit-metadata-encoding).

`groupedCommitReadsV1` independently advertises shared read headers and path
prefixes for client transact requests. See [commit metadata encoding](#negotiated-commit-metadata-encoding).

`syncCrossingsV1` is a server capability: its session sync payloads carry
`crossings`, the links its schema traversals followed out of the space, as
described in [Session Sync Payload](#423-session-sync-payload). It defaults to
`false` when absent. A serving runtime of a server that does not advertise it
finds those links by reading the documents it synced, and sends nothing on
account of the flag; a client that isn't serving looks for them in neither
form.

`watchRemoveV1` advertises support for `session.watch.remove` (section
4.3.9). It defaults to `false` when absent. A client must not send the request
unless the server advertises the capability; a client of an older server
removes a watch by replacing the session's watch set.

`syncPartsV1` advertises that a client handles a session sync sent in parts
(see [Syncs in parts](#syncs-in-parts)). It defaults to `false` when absent. A
server sends parts only to a client that advertised it, and a client that did
not refuses a sync carrying `more`. A server advertises it too, but splits a
sync only where its transport bounds what one message may carry.

`watchSetPartsV1` is a server capability: the server applies a
`session.watch.set` staged in parts as one set (section 4.3.5). It defaults to
`false` when absent. A client must not send `part` or `more` unless the server
advertises it; a client of an older server sends every set whole.

`entityIdListing` advertises support for `entity-id.list`. It defaults to
`false` when absent. A client must not send the request unless the server
advertises the capability.

`entityIdPagination` advertises support for the pagination fields on
`entity-id.list`. `entityIdLookup` advertises support for
`entity-id.exists`. Both default to `false` when absent. A client connected to
an older server may make the historical unpaginated list request, but must not
send continuation fields or an existence request.

`verdictCatchUpMarkers` advertises that the server stages a `caughtUpLocalSeq`
catch-up obligation for accepts and conflict rejections, delivered on the
batched fan-out (section 4.11.2). It is build-inherent (always advertised by
this build) and defaults to `false` when absent: against an older server that
stamps markers only for conflicts, the client applies verdicts immediately
instead of parking them.

`sessionHoldings` advertises that the server takes a reconnecting client's
DECLARED holdings — the `holdings` a resuming `session.open` and a
re-establishing `session.watch.set` may carry (sections 4.1.2 and 4.3.5) — as
the base of its delivery diff, in place of its own memory of the session. It is
build-inherent and defaults to `false` when absent. A client whose consumer
declares holdings treats the flag's absence as terminal at restore: the initial
connection proceeds normally (nothing is held yet, so nothing needs declaring),
but a reconnect MUST fail that session with an explicit error rather than
silently fall back to the delivery paths the declaration exists to replace — a
server-memory resume can elide a document the replica lost. A consumer that
declares no holdings is unaffected: its sessions restore on the
declaration-less paths (a resumed session diffed against the server's memory, a
fresh one delivered in full) on any server.

`sessionReadCeiling` advertises that the server records a session's declared
read ceiling — the `readCeiling` of the signed `session.open` descriptor
(section 4.1.2) — and that runs served as that session read their `db.query`
results under it (server-side execution `protocol.md` §1; sqlite-builtin
`06-cfc.md`, "Runtime read ceiling"). It is build-inherent and defaults to
`false` when absent. A client whose session declares a ceiling REQUIRES it: an
older server would accept the descriptor and serve every query unbounded, so
the client refuses to open the session against a server that does not
advertise it, before signing a `session.open`. A client declaring none is
unaffected on any server.

`presenceV1` advertises that the server relays presence rooms over this
connection — the `presence.join`, `presence.publish`, and `presence.leave`
commands and the `presence/upsert` and `presence/remove` pushes of section
4.13. It is build-inherent and defaults to `false` when absent: a client
connected to an older server does not send a presence message, and reports
presence as unavailable to whatever asked for it.

`sessionClose` advertises that the server ends one session on a
`session.close` request (section 4.3.7) and leaves the connection and its other
sessions open. It is build-inherent and defaults to `false` when absent: a
client connected to an older server closes a session locally, and the server
keeps the session attached until the connection closes, and as client demand
for its detach grace after that. A client closing a session sends
`session.close` where the server advertises `sessionClose`. One that closes
the session's connection too waits for the answer first: a request still
unsent when the connection closes is lost, and the server then holds the
session as one whose connection dropped, which stays client demand for its
detach grace.

`connectionAuth` advertises that the server verifies `connection.auth`, and
that a `session.open` may name an authenticated principal of its connection
in place of carrying a signature (section 4.5.1). A server advertises it when
its host verifies `connection.auth`; toolshed does under the
`sharedMemoryConnection` experimental flag. It defaults to `false` when
absent: a client then signs each `session.open`, one at a time, since each
uses the connection's current challenge and receives the next.

`admissionNotice` advertises that the peer takes part in `session/admissible`
(section 4.2.2). It is build-inherent and defaults to `false` when absent. A
server sends the notice only on a connection where both peers advertise it: a
client connected to an older server, or a server connected to an older client,
leaves a refused principal to learn of a later grant by opening the session
again.

`elidedVerdicts` advertises that the peer's replica promotes a pending layer
whose accept the verdict reports as elided (`elidedOpIndexes`, section
4.3.1) to the document its transaction computed, rather than folding the
layer's operations over its confirmed base.
It is build-inherent and defaults to `false` when absent. A server waives
the second condition of the identity proof (03-commit-model.md §3.6.1) only
for sessions opened on a connection where both peers advertise it: an older
client is held to both conditions, since its replica would fold a positional
write a second time.

`sessionReportV1` advertises that the server records the diagnostics a client
reports about its own session with `session.report` (section 4.14). It is
build-inherent and defaults to `false` when absent: a client connected to an
older server keeps its reports to itself rather than sending a message the
server would refuse. Only the server advertises it. A client's `hello` leaves
it out, since an older routed host refuses a `hello` carrying a flag it does
not know.

`patternLifecycle` advertises that the server runs `pattern.lifecycle`
requests (section 4.3.10). It is not build-inherent: a server advertises it
exactly while its host has installed a lifecycle handler, which toolshed does
while it runs the serving loop. It defaults to `false` when absent: a client
then sends no `pattern.lifecycle` request, and sends the verb some other way
or not at all. Only the server advertises it, and a client's `hello` leaves it
out.

`patternLifecycleOrigins` advertises that the lifecycle verbs take an origin:
the `follow` verb, and `origin` on `setsrc` (section 4.3.10). It is
build-inherent. It defaults to `false` when absent, from an older server that
refuses `follow` unread and drops a `setsrc` origin, detaching the piece; a
client then sends neither. Only the server advertises it, and a client's
`hello` leaves it out.

`patternLifecycleScopes` advertises that `setsrc` and `follow` take `scope`, the
scope a piece is addressed at, and change the requester's instance of a piece
held at a user or session scope (section 4.3.10). It is build-inherent. It
defaults to `false` when absent, from an older server that ignores `scope` and
changes the piece's space instance; a client then sends no scoped request. Only
the server advertises it, and a client's `hello` leaves it out.

`servedRequests` advertises that the server takes `served` requests (section
4.3.12), the crossings another process of its deployment sends it as the owner
of their target space. It is not build-inherent: a server advertises it
exactly while its host has installed a served-request handler, which toolshed
does while it runs the serving loop. It defaults to `false` when absent: a
client then sends no `served` request and keeps the crossing for a later
attempt. Only the server advertises it, and a client's `hello` leaves it out.

`spaceInvites` advertises that the server administers a space's invitations
through `space.invite` requests (section 4.3.11). It is not build-inherent: a
server advertises it exactly when its host gave it the public origin its
invitation links name, since an invitation's code verifier is bound to that
origin. It defaults to `false` when absent: a client then sends no
`space.invite` request, and administers invitations some other way or not at
all. Only the server advertises it, and a client's `hello` leaves it out.

`spaceInvitesRevision` advertises that the server's invitation service moves a
space's invitation ledger revision document, `of:space-invites-revision`, on
the space's default branch in the transaction that changes the ledger, and
tells the server's own sessions on the space of the move
([invitation service contract](../../../runtime/toolshed/README.md#space-invitations)).
It is build-inherent, whether or not the server also advertises
`spaceInvites`, since the ledger also changes through the host's HTTP routes.
A session on the default branch learns of each change to the ledger by
watching the document, on a deployment that runs a space's invitations in the
process that holds its sessions; a session on another branch sees the document
as it stood at the fork. A client reads the flag on the connection its session is on, and
again when that session is replaced on reconnect, since the server it reaches
then may not advertise it. It defaults to `false` when absent: such a server
writes no such document, and a client that wants to learn of a change to the
ledger it did not make reads the ledger again itself. Only the server
advertises it, and a client's `hello` leaves it out.

`spaceKind` advertises that the server seals the kind a space's genesis commit
declares, and reports it in the result of every `session.open` it admits
(sections 4.1.2 and 4.5.1). It is build-inherent and
defaults to `false` when absent. A client connected to an older server neither
declares a kind there, since that server would keep the field without holding
it to the genesis rules, nor reads one, since that server reports none.

`instanceNameMark` advertises that the server records the instance-naming mark
of a space and enforces INV-16: a marked space admits only sessions, and
commits, that declare `instanceNames: true`; the first commit from such a
session marks the space; and the server admits a declaring session to an
unmarked space only while its own posture names instances. It is
build-inherent, defaults to `false` when absent, and only the server advertises
it: a client's `hello` leaves it out, as it leaves out `sessionReportV1`. A
client whose runtime names instances REQUIRES it: an
older server would admit its commits and mark nothing, leaving positional
runtimes free to bind the parents it wrote to other documents. Such a client
fails the connection permanently against a server that does not advertise it,
before signing any `session.open`, as it does against a server that does not
advertise `stableExpressionResultIds`, with guidance to update the server. A
client whose runtime names none declares nothing and is unaffected on any
server. A client of a build that knows the capability treats the
`session/revoked` reason `instance-names` as the refusal
`clientUpdateRequired` marks, and keeps it the same way.

`branches` advertises that the server opens a session on a branch
(`SessionDescriptor.branch`, section 4.1.2) and serves the branch and history
commands (section 4.3.8). It is build-inherent, defaults to `false` when
absent, and only the server advertises it. A client refuses to open a session
on a branch against a server that does not advertise it, since that server
would open the session on the default branch and the session would write
there, and sends such a server none of the commands.

### 4.1.2 Logical Sessions and Resume

Pending-read resolution, idempotent replay, and live sync are scoped to a
logical session per space rather than to one TCP connection.

```typescript
// Shown at module scope.
type SessionId = string;
type SignatureBytes = Uint8Array;

interface MemoryClientInfo {
  application: string;
  gitSha: string | null;
  instanceId: string;
  generation?: number;
  startedAt: number;
}

interface SessionOpenRequest {
  type: "session.open";
  requestId: string;
  space: SpaceId;
  // An authenticated principal of the connection (section 4.5.1). A request
  // naming one carries neither `invocation` nor `authorization`.
  principal?: DID;
  session: {
    client?: MemoryClientInfo;
    sessionId?: SessionId;
    seenSeq?: number;
    sessionToken?: string;
    // A random key the client makes for one session and sends on every open
    // of it, and the number of the open among that session's opens, from 1
    // (see the rules). Both inside the signed descriptor.
    resumeKey?: string;
    resumeAttempt?: number;
    // The read ceiling every `db.query` served as this session reads
    // under (see the rules). Inside the signed descriptor: a bound on
    // what the session is served, declared by the session itself.
    readCeiling?: SessionReadCeiling;
    // The kind the space declares in its genesis commit (see the rules).
    // Inside the signed descriptor, like everything the session declares.
    spaceKind?: string;
    // An invitation the open redeems before its grant is checked (see the
    // rules). Bound to the open's principal with the rest of the descriptor:
    // signed into a signed open, covered by the connection's authentication
    // of an open that names its principal.
    invite?: { inviteId: string; code: string };
    // Present when the session's runtime names instances (see the rules and
    // INV-16). Absent means positional. Inside the signed descriptor.
    instanceNames?: true;
    // Present when no one waits on the session's results (see the rules).
    // Absent means the session is demand. Inside the signed descriptor.
    demand?: false;
    // The branch the session is of (see the rules). Absent means the default
    // branch. Inside the signed descriptor.
    branch?: BranchId;
    // Present when the server is to fork `branch` where the space has no
    // branch of that name (see the rules). Inside the signed descriptor.
    forkBranch?: true;
  };
  invocation?: SessionOpenInvocation;
  authorization?: {
    signature: SignatureBytes;
    // The delegations `invocation.prf` names, as their issuers encoded
    // them, in the same order (section 4.5.1, "Proof chains"). Outside the
    // signature: each is signed by its own issuer, and `prf` binds the set.
    proofs?: Uint8Array[];
  };
  // The client's declared holdings, sent when resuming (see the rules).
  // Outside the signed descriptor: it shapes only what this session is
  // re-sent, never what it may read.
  holdings?: SessionHolding[];
}

// One document the client declares it HOLDS: the id, the scope name (the
// instance resolves from the session, as for every frame), the branch
// (absent = the default branch; the diff keys by branch, so a same-id
// document on another branch is a different holding and never stands in
// for this one), the server seq of the covering commit it has confirmed,
// and whether that is a tombstone. A document the client does not list is
// one it does not hold, whatever the server remembers delivering.
interface SessionHolding {
  id: EntityId;
  scope?: CellScope;
  branch?: BranchId;
  seq: number;
  deleted?: true;
}

// A session's declared read ceiling: a non-empty conjunction of
// confidentiality clauses — an atom, or `{ anyOf: [atom, …] }` — and the
// mode a query without an `onExceed` of its own falls back to. The same
// shape, validated by the same rule, as the runtime option
// `cfcReadMaxConfidentiality`; a malformed one refuses the message.
type CfcAtom = string | { [key: string]: unknown };

interface SessionReadCeiling {
  maxConfidentiality: (CfcAtom | { anyOf: CfcAtom[] })[];
  onExceed?: "fail" | "skip";
}

interface SessionOpenInvocation {
  iss: DID;
  cmd: "session.open";
  sub: SpaceId;
  aud: DID;
  args: {
    protocol: "memory";
    // The request's `session` descriptor, field for field: the server refuses
    // an open whose descriptor differs from the signed one.
    session: {
      client?: MemoryClientInfo;
      sessionId?: SessionId;
      seenSeq?: number;
      sessionToken?: string;
      resumeKey?: string;
      resumeAttempt?: number;
    };
  };
  challenge: string;
  iat: number;
  exp: number;
  // The CIDs of `authorization.proofs`, in chain order, on an open that
  // presents a proof chain (section 4.5.1, "Proof chains"). Inside the
  // signed invocation, so the chain is bound to the signature.
  prf?: string[];
}

interface SessionOpenResult {
  // Baked commit of the serving Toolshed process; diagnostic only.
  serverBuild?: string;
  sessionId: SessionId;
  sessionToken: string;
  serverSeq: number;
  // Highest of the session's own localSeqs whose verdicts are decided and
  // reflected in delivered/served state (SESSION localSeq space, not server
  // seqs). Lets a resuming client re-anchor its catch-up point without
  // waiting for a frame. See section 4.11.2 for the stamping contract.
  caughtUpLocalSeq?: number;
  resumed?: boolean;
  sync?: SessionSync;
  // The kind the space's genesis commit declares; absent when it declares
  // none, or the space has no history yet.
  spaceKind?: string;
  // To a service or delegating principal only: "retired" when the space's
  // own key is retired (section 4.5.1), "person" when it is a person's for
  // good, and "active" otherwise, so that another server can ask the one
  // holding a key's space. A refusal of the open carries it too, and a
  // deleted space's refusal carries it for every opener.
  spaceKey?: "retired" | "person" | "active";
  // The redemption of the invitation the open carried.
  invite?: {
    outcome: "redeemed" | "already-redeemed";
    redemption: { inviteId: string; did: string };
    currentAccess: "READ" | "WRITE" | "OWNER" | null;
    // The profile the issuer suggested for the redeemer, while the
    // invitation service holds one (runtime/toolshed/README.md).
    suggestedProfile?: { name: string; picture?: string };
  };
  sessionOpen: {
    challenge: {
      value: string;
      expiresAt: number;
    };
    audience: string;
  };
}
```

`serverBuild` optionally identifies the serving Toolshed process by its baked
40-character lowercase Git commit. It does not identify the router answering
`hello` or a separately launched execution worker. A client compares it with its
loaded bundle for diagnostics and refreshes it on every successful session
reopen; an absent or malformed marker clears previously recorded provenance.
Missing or different builds do not refuse admission or imply incompatibility;
protocol capabilities determine which operations the peers support.

`session.client` is optional, bounded, self-reported runtime provenance. The
application is 1–64 printable ASCII characters; the SHA is a full lowercase
40-character hash or `null`; the instance ID is 1–128 ASCII letters, digits,
underscores or hyphens. Generation is optional and, when present, a positive safe
integer. Start time is a nonnegative safe integer in Unix milliseconds. Unknown
fields are ignored; malformed known fields make the optional report absent. A
signed open binds the recognized report fields in its descriptor; both signed
and received reports use the same normalization, so changing or stripping a valid
report fails authentication; a connection-authenticated open attributes it to the
named principal, without attesting the running code.

Client attribution does not control session admission. Producers emit the
reserved `generation` field as `1`; readers accept its absence or any positive
safe integer as diagnostic data. An absent generation stays absent in the
normalized report, so adding or removing it from a valid signed report fails
authentication. Client retirement is disabled, and nonzero startup cutoff
settings are rejected. See
[client attribution](../../../runtime/memory/README.md#client-attribution)
for host wiring and configuration constraints.

Rules:

- the client MUST open or resume a session before issuing any memory commands
  for that space on the current connection
- a connection may hold sessions for several spaces, and several sessions for
  one space, each opened as the principal its own `session.open` was
  authorized as
- the client supplies `sessionId` to resume an existing logical session; the
  server issues one to an open that names none. A resume by a principal other
  than the one the session is bound to is refused
- `sessionToken` is a server-issued opaque resume capability; clients MUST
  present the latest token when resuming an existing session
- `seenSeq` is the highest canonical seq the client has fully integrated into
  confirmed state
- `resumed: true` means the server found an existing logical session for the
  supplied `(space, sessionId)` pair
- a session's `readCeiling` is taken from the descriptor of its LAST open,
  never inherited: a resume that declares none reads unbounded, and one that
  re-declares reads under what it re-declared. The server records it on the
  session and the serving runtime reads it per run; a server may also assign
  a session a ceiling of its own, which lands in the same record
- a session that declares a `spaceKind` asserts the kind the space's genesis
  commit declares: the server refuses the open with a `ProtocolError` when the
  space has a genesis commit that declares a different kind or none. A space
  with no history admits the declaration, and its genesis commit must then
  carry the same kind. Every open of a space with history is told the kind its
  genesis declares, in `spaceKind`, whether the session declared one or not
- an open carrying an `invite` first redeems it as the open's authenticated
  principal, through the same invitation service as `space.invite` (section
  4.3.11) and checked against the server's invitation host, and then checks
  the open's grant, so a principal the access list did not name is admitted by
  the grant the invitation conferred. A refusal of the redemption refuses the
  open with an error named `SpaceInviteRefusal` carrying the service's code, a
  server knowing no invitation host refuses it with
  `invite-service-unsupported`, and an anonymous open, or one that also
  presents a proof chain or an `actingAs` binding, is refused with
  `invalid-request`. A client sends
  `invite` only to a server advertising `spaceInvites`, on the open that
  redeems and on none of the session's resumes: a server that does not know
  the field would open, or refuse, the session without redeeming anything
- a session that no one waits on declares `demand: false`: a server-side
  component that reads and writes a space as an ordinary client and keeps its
  sessions open for as long as it runs, such as a toolshed's webhook runtime,
  or a client that only copies a space's documents, such as a command-line
  tool's local mirror. A value other than `false` refuses the message. A
  client declares it on every open, a resume included. A server running the
  serving loop leaves such a session out of client demand, whichever identity
  signed it: it neither activates the space, nor keeps it from parking, nor
  adds to its demand (`server-side-execution/serving-loop.md` §1). The
  session still reads and writes as any other; what it gives up is the
  server deriving anything on its account. A server that does not know the
  field ignores it, and the session counts as it did before;
- a session whose runtime names instances declares `instanceNames: true`, and
  one that declares nothing is positional; a value other than `true` refuses
  the message. A client declares it on every open, a resume included, when
  its runtime names instances. A server
  that advertises `instanceNameMark` refuses, with a `SessionRevokedError`
  carrying `clientUpdateRequired: true`, an open or resume of a marked space by
  a positional session, and an open of an unmarked space by a naming session
  while its own posture names no instances. It checks both after
  authorization and before session restoration, so a principal the space
  would refuse learns nothing of its mark. It marks the space in the same
  store transaction as the first commit it admits from a naming session,
  refuses every later commit to the space from a positional session, and
  revokes the space's positional sessions with the reason `instance-names`.
  INV-16 states the rule
- a session is of the branch its `session.open` descriptor names in `branch`,
  and of the default branch when it names none: what the session sends
  without naming a branch reads and writes that one (`06-branching.md`
  section 6.16). A value that is not a string refuses the message. A client
  declares the branch on every open, a resume included, and only to a server
  advertising `branches`. The server refuses an open on a branch the space
  does not have, or has deleted, with a `ProtocolError`, after authorization,
  so a principal the space would refuse learns nothing of its branches; and it
  refuses a resume that declares another branch than the session's. A session
  of a branch other than the default is not client demand, as a session
  declaring `demand: false` is not
- an open that names a `branch` and carries `forkBranch: true` asks the server
  to make that branch where the space has none of the name (`06-branching.md`
  section 6.16). For a principal that may write to the space, the server
  forks the branch from the default branch's head and opens the session on
  it. For a principal that may not, it makes no branch and opens the session
  on the default branch. An open naming a branch a `branch.create` would
  refuse the name of (section 4.3.8) is refused. A branch that exists and is
  active is used as it is, and an open on a deleted branch is refused as it
  is without `forkBranch`. Any value other than `true` reads as absent. A
  client carries `forkBranch` on every open of the session, a resume
  included, so a session the server opened on the default branch resumes
  there
- the server rotates `sessionToken` on every successful `session.open`
- a client sends the same `resumeKey` on every open of one session, a random
  value it makes for that session alone, with a `resumeAttempt` that counts
  the session's opens from 1. The server keeps the key, the attempt and the
  presented `sessionToken` of a session's latest open, and resumes the session
  from that presented token, as well as from the latest one, when the resume
  carries the same key and a greater attempt: the connection can drop after
  the server handles a resume and before its response arrives, and the client
  then holds only the token it presented. The attempt orders resumes: one the
  client gave up on carries the same key and token as the one that replaced
  it, and is refused when it reaches the server after that one has restored
  the session. Only this fallback needs the key; the latest token resumes the
  session without one
- an open whose connection closes while the server admits it opens nothing
- a resume whose connection closes during catch-up fails; the connection
  detaches its session as it closes, so the session's grace period runs while
  catch-up is pending
- an open that fails after registering session ownership releases its
  connection's session handle and detaches the session; catch-up computed for
  that open is rolled back for redelivery, unless a newer open has already
  replaced it
- at most one connection may own a given `(space, sessionId)` at a time
- a successful resume transfers ownership to the new connection, invalidates the
  old owner for that session, and MAY emit `session/revoked` to the previous
  owner with reason `"taken-over"`
- a successful `session.open` result carries `accessListsEnforced: true` when
  the server refuses every write to the space that its access list does not
  grant, which it does when its access-list mode is `enforce`, and omits it
  otherwise. The deployment's service principals hold OWNER on every space
  whatever its list says, so the list names every other principal who may
  write. The answer is per space and describes the server's configuration, so
  it rides on each open rather than in `hello.ok`, and a routed connection
  passes it on unchanged. A client keeps the latest open's answer while its
  connection is down and replaces it on each reopen. A pattern
  reclassification, whose release requires that the piece's creator alone may
  write, is honored only in a session whose latest open carried it
- a successful `session.open` returns a new challenge in `sessionOpen` for
  signed-open clients; a connection-auth client does not replace its audience
  or held challenge from that response
- any other stale `sessionToken` MUST fail with `SessionRevokedError`
- when a resumed session already has watches installed, a non-routed connection
  may receive `session/effect` while catch-up is pending, before the
  `session.open` response; the response's `sync` carries only the remaining
  catch-up delta. Reconnecting clients route early frames to their existing
  session and apply them as they arrive
- a resuming client that advertises `sessionHoldings` (and whose server does)
  sends `holdings`: the documents its replica holds, each at the seq it holds
  it at, a schema document delivered by reference (section 4.2.3) at the seq
  its reference carried. The server replaces its memory of what the session
  was delivered with that statement before computing the catch-up, so the
  delta re-delivers every
  document the client does not hold — one it never absorbed, or lost with a
  replaced replica — and elides every one it does. A session with no watches
  covers nothing: the catch-up retracts as `removes` whatever the declaration
  (or, undeclared, the delivery memory) still lists, and clears the memory,
  so nothing outside the empty union lingers as demand. A resume without
  `holdings` is diffed against the server's memory
- after reconnect, the client resumes the session, replays retained commits,
  applies inline catch-up `sync` when present, and only re-establishes the
  watch set if the session was reopened fresh — declaring its holdings on that
  `session.watch.set` (section 4.3.5) so the re-establishment carries the
  difference rather than the whole union
- a retry after a failed handshake or session restoration discards the previous
  transport connection before sending `hello` again. A connection accepts
  `hello` only once; the fresh connection also supplies a new authentication
  challenge. Mounted sessions retain their watch intent and unconfirmed commits
  while they await restoration on that connection. A transport that cannot
  discard its failed connection stops recovery with the original failure,
  rejecting pending writes and restoration waiters instead of repeating `hello`
- a `session.open` denied with an `AuthorizationError` the server did NOT mark
  `retriable` is permanent: the client stops reopening that session and
  terminates it with the real error rather than retrying the identical handshake
  forever. A `retriable` authorization race (an expired, used, or mismatched
  challenge; a stale signed `exp`) or a transport-level disconnect can recover
  through retries on a transport that can discard its failed connection. A
  `retriable` denial of a session that authenticates through `connection.auth`,
  such as a router's while that space's toolshed is down, holds that session
  alone: it keeps its watch intent and unconfirmed commits and retries its open
  on the same connection with the reconnect backoff, while the connection's
  other sessions restore. If a retry fails for a reason only a new connection
  heals, the client discards the connection, after a backoff that grows with
  each such restart. A permanent protocol-flag mismatch at `hello` ends the
  whole connection. See
  [`../../features/authorization-failure-surfacing.md`](../../features/authorization-failure-surfacing.md)
  for how the client, the runner storage layer, and the CLI act on this
  classification end to end.

## 4.2 Message Format

### 4.2.1 Client → Server: JSON Request Envelope

The current wire protocol uses JSON message envelopes serialized at the wire
boundary with the shared flag-dispatched value codec. The `modernCellRep` flag
MUST match between peers; optional capabilities govern accepted operations,
and `stableExpressionResultIds` governs session admission as described above.
`session.open` currently carries the
only signed authorization material in this pass; `transact` carries just the
semantic commit body. Per-commit signed UCAN envelopes remain deferred.

```typescript
// Shown at module scope.
interface HelloMessage {
  type: "hello";
  protocol: "memory";
  flags: {
    modernCellRep: boolean;
    stableExpressionResultIds?: boolean;
    messageCompressionV1?: boolean;
    syncSchemaTableV2?: boolean;
    syncLabelTableV1?: boolean;
    commitLabelTableV1?: boolean;
    groupedCommitReadsV1?: boolean;
    syncCrossingsV1?: boolean;
    watchRemoveV1?: boolean;
    entityIdListing?: boolean;
    entityIdPagination?: boolean;
    entityIdLookup?: boolean;
    sessionHoldings?: boolean;
    sessionReadCeiling?: boolean;
    presenceV1?: boolean;
    sessionClose?: boolean;
    connectionAuth?: boolean;
    sessionOpenProofs?: boolean;
    admissionNotice?: boolean;
    elidedVerdicts?: boolean;
    sessionReportV1?: boolean;
    patternLifecycle?: boolean;
    patternLifecycleOrigins?: boolean;
    patternLifecycleScopes?: boolean;
    servedRequests?: boolean;
    spaceInvites?: boolean;
    spaceInvitesRevision?: boolean;
    spaceKind?: boolean;
    // INV-16.
    instanceNameMark?: boolean;
    branches?: boolean;
  };
}

interface RequestMessage {
  type:
    | "session.open"
    | "transact"
    | "graph.query"
    | "entity-id.list"
    | "entity-id.exists"
    | "branch.create"
    | "branch.delete"
    | "branch.list"
    | "history.list"
    | "branch.restore"
    | "session.watch.set"
    | "session.watch.add"
    | "session.watch.remove"
    | "session.ack"
    | "session.close"
    | "event.attention.resolve"
    | "pattern.lifecycle"
    | "served"
    | "space.invite"
    | "presence.join"
    | "presence.publish"
    | "presence.leave";
  requestId: string;
  space: SpaceId;
  sessionId?: SessionId;
}

/** Requests about the connection itself, which name no space. */
interface ConnectionRequestMessage {
  type: "connection.auth" | "connection.challenge" | "connection.release";
  requestId: string;
}
```

The server-owned attention resolver addresses one immutable event-stream entry
by its stream sidecar, event ID, and stamped sequence. Retry and Dismiss are
same-space atomic decisions. A replay returns the first recorded resolution,
including after ordinary event compaction removes the resolved source entry.

```typescript
// Shown at module scope.
interface EventAttentionResolveRequest {
  type: "event.attention.resolve";
  requestId: string;
  space: SpaceId;
  sessionId: SessionId;
  sidecarId: string;
  eventId: string;
  seq: number;
  action: "retry" | "dismiss";
}
```

Per-commit invocation / authorization persistence is deferred in this pass.

#### Record positions in an envelope

Every position where a message names fields holds a plain object. Those
positions are the message itself, and within it `session`, `invocation`,
`commit`, `query`, `db`, `db.tables`, each entry of `holdings`, a
`hello` message's `flags`, a `presence.publish` message's `facets`
together with each value in it, a `pattern.lifecycle` message's `body`,
a `space.invite` message's `invite` and `invite.body`, and a `session.open`
descriptor's `invite`. Both sides refuse anything else there, and the refusal
is the one a string or a number in that position gets.

The value codec that decodes a frame builds class instances as well as
records: a `FabricBytes`, a `FabricLink`, a `FabricHash`, a
`FabricError`. None of those carries properties, so reading named fields
off one reads nothing at all. The shape check at the position is what
settles whether a value belongs there; the field checks that follow it
cannot.

An instance is a value, and what a record position *contains* may be one.
The `signature` of a `session.open` authorization is a `FabricBytes`, and
a `transact` commit carries links inside the documents it writes. The
requirement is on the container, not on what the container holds.

#### Slots in a message

A server bounds the work one client message can cost it by the number of
slots the message stands for, as well as by its size. A slot is an array
element or a record member written in the message, and a run of holes adds
one slot for each hole past the first that it stands for. The count is what
bounds the work of a small message that stands for a great deal: a run of
holes is written as a count, so a few bytes can stand for billions of slots,
and a compressed envelope can expand a small frame into millions of elements.
The size of the text itself, including one long string, is bounded separately
by the 256 MiB limit on an expanded envelope.

A message standing for more than the server's slot limit is refused before it
is parsed: its elements and members are counted by scanning its text, and its
holes before any of the parsed message is walked. The limit is 1,000,000 slots
unless the deployment raises it, which it may do for a bounded operation that
needs more but never below that default, since a client sizes the parts it
stages a watch set in by the default. When the message's root
record names a string `requestId`, the refusal is a `response` on that
request, with error name `MessageTooLargeError`, so the request fails rather
than waiting forever. Otherwise the refusal is the one any unreadable message
gets: a `response` with `requestId: "invalid"` and error name
`InvalidMessageError`.

The limit applies to every message a client sends. A `session.open` declaring
holdings costs three slots or more per holding, so under the default limit a
replica declaring more than about 330,000 holdings in one space cannot
resume. The limit does not
apply to what a server reads from its own storage, or to what a client reads
from a server, since a stored document may stand for more slots than one
message may.

### 4.2.2 Server → Client: Response and Session Effect

The server sends:

- `response` for command results
- `session/effect` for catch-up sync on an open logical session
- `session/revoked` when a session loses ownership to a newer connection, when
  an access-list change deauthorizes it, when its space is deleted, or, once
  specified behavior is built, when a naming commit marks its space and it
  declares no naming (INV-16)
- `session/admissible` when an access-list change admits a principal this
  connection was refused a space for
- `presence/upsert` and `presence/remove` for the presence rooms the
  session has joined (section 4.13)

```typescript
// Shown at module scope.
interface ResponseMessage<Result> {
  type: "response";
  requestId: string;
  ok?: Result;
  error?: {
    name: string;
    message: string;
    // Stable name of the refusal's reason, on an error whose kind classifies
    // its refusals: a `PatternLifecycleRefusal` (section 4.3.10), a
    // `SpaceInviteRefusal` (section 4.3.11), or an `UnencodableValueError`
    // (section 4.7). A client branches on it, never on `message`.
    code?: string;
    // On an AuthorizationError, present and `true` when the denial is an
    // anti-replay handshake race a fresh reconnect heals (an expired, used, or
    // mismatched connection challenge; a stale signed `exp`). Absent marks a
    // permanent denial — an audience or protocol mismatch, or an ACL capability
    // shortfall — that no retry changes. The client uses it to decide whether to
    // keep reopening a denied session or to terminate it. An older server sends
    // no marker, so its AuthorizationError is read as permanent.
    retriable?: boolean;
    // Runtime incompatibility: retain the server's reason and stop mounting
    // until the runtime is replaced. Independent of the error name; access
    // retries and ACL changes cannot heal it.
    clientUpdateRequired?: true;
    // Positive, versioned evidence that the server reached a durable no-commit
    // verdict. Delivery recovery may use this to distinguish a permanent
    // protocol failure from an ambiguous transport or storage outcome.
    permanentEvidence?: true;
    // The `seq` at which the space's ACL document is stored, on a refusal its
    // state decided (section 4.5.1): the document's revision, not the server's
    // current sequence.
    aclRevision?: number;
    // On an AuthorizationError, present and `true` when the space is deleted
    // (section 4.5.1): every principal is refused it for good. An older client
    // ignores the marker and reads the denial as permanent, which it is.
    deleted?: true;
  };
}

interface SessionEffect<Effect> {
  type: "session/effect";
  space: SpaceId;
  sessionId: SessionId;
  effect: Effect;
}

interface SessionRevoked {
  type: "session/revoked";
  space: SpaceId;
  sessionId: SessionId;
  // `taken-over`: a newer connection resumed the session. `unauthorized`: an
  // access-list change left its principal without access. `deleted`: its
  // space was deleted (section 4.5.1), so no principal will be admitted again.
  // `instance-names`: a naming commit marked the space and the session
  // declares no naming (INV-16); a client treats it as
  // `clientUpdateRequired`.
  reason: "taken-over" | "unauthorized" | "deleted" | "instance-names";
}

interface SessionAdmissible {
  type: "session/admissible";
  space: SpaceId;
  principal: string;
}
```

`session/admissible` names a space and a principal that the server refused that
space, on this connection or on a closed one whose refusal it holds (below), and
that the space's access list now grants `READ`. The server records a refusal
when it denies a `session.open` for want of `READ`, and when an access-list
change revokes a session for the same reason. An access-list commit that gives a
recorded principal `READ` sends the notice to the connection the refusal was
recorded on, and removes the record, so each refusal is told at most once. A
grant written to the space's store by another process sends it at the space's
next refresh turn after the server finds the change (see the capability cache
under the ACL policy below), or sooner, when the principal's own admitted
`session.open` of the space finds it and so ends a held record (below). A change
that leaves the principal without `READ` sends nothing. While the connection the
refusal was recorded on is open, the notice reaches no other connection.

A refusal outlives the connection it was recorded on. With one connection per
space, a refused `session.open` closes the connection it was refused on while
the principal's sessions on other spaces stay open on theirs, so when that
connection closes the server holds the record for the principal instead. A grant
then sends the notice to every connection serving the principal: each that holds
a session opened as it, in any space, under a lease that has not run out, and
each whose `connection.auth` holds it. A connection is told once however many of
its principal's refusals the grant answers. The principal is told on whichever
connection its client still has, and learns nothing it could not learn there by
opening the session again.

The notice is a hint and grants nothing. A client that acts on it opens the
session again through ordinary admission, which decides on the access list as
it then stands. It tells the principal only that its own access changed, and
when, which opening the session again would also tell it.

A record ends with an admitted `session.open` of the same space and principal on
its connection, or with a `connection.release` of the principal there. A held
record ends with an admitted `session.open` of its space and principal on any
connection, which first sends the notice to every other connection serving the
principal, since one runtime's admission says nothing of another's, and ends
each of those connections' own record of the space and principal, which that
notice answers; or once no connection serves its principal, which the server
checks when a connection closes, a session closes or is revoked, and a
`connection.release` ends an authentication. A lease running out is not checked
when it happens, so a held record whose principal only an expired lease serves
stays until the next of those, and its notice reaches no connection meanwhile. A
connection holds at most 1024 records, and so do a principal's held records; the
oldest is dropped past that, and its principal then learns of a grant only by
opening the session again. A connection whose peer did not advertise
`admissionNotice` records nothing, and neither does a routed connection
([`routed-mode-a.md`](routed-mode-a.md)), whatever its peers advertise. Nor does
a session opened `actingAs: "space-owner"`, which only a serving runtime opens.
An access-list change that gives the session's space an owner the binding can
stand for, such as the genesis ACL of a home space created after the session
opened, binds the session to that owner in place rather than revoking it (a
profile's own DID is not one), because a serving runtime in
another process hears of no access-list commit on this server. A co-hosted
serving runtime whose session a change does revoke hears of the commit in
process, after which its next read of the space opens the session again.

Live data delivery is not routed through the initiating request id.

Attention resolution returns this result through the response envelope:

```typescript
// Shown at module scope.
interface EventAttentionResolveResult {
  serverSeq: number;
  resolution:
    | { kind: "dismissed" }
    | { kind: "retried"; eventId: string };
}
```

### 4.2.3 Session Sync Payload

```typescript
// Shown at module scope.
interface SessionSync {
  type: "sync";
  fromSeq: number;
  toSeq: number;
  // Outcome marker (SESSION localSeq space): every verdict of the receiving
  // session's commits through this localSeq is decided, and this frame
  // reflects those outcomes for the docs it covers (section 4.11.2).
  // Releases the client's read-repair gate and applies parked accepts —
  // the promotion of accepted-but-unpromoted commits from pending overlay
  // to confirmed mirror.
  caughtUpLocalSeq?: number;
  upserts: Array<{
    branch: BranchId;
    id: EntityId;
    seq: number;
    doc?: EntityDocument;
    deleted?: true;
    // A schema document named without its `doc` (connections negotiating
    // `syncCidReferencesV1`; see below).
    byReference?: true;
  }>;
  removes: Array<{
    branch: BranchId;
    id: EntityId;
  }>;
  // Links the walks behind this frame's watches followed out of the space
  // (servers advertising `syncCrossingsV1`; see below).
  crossings?: Array<{
    space: SpaceId;
    id: EntityId;
    scope?: CellScope;
    path: string[];
    schema?: JSONSchema;
  }>;
  // On every part of a sync sent in parts but the last (see below).
  more?: true;
}
```

Semantics:

- `upserts` carry the latest state each watched entity should have after
  integrating `toSeq`
- `deleted: true` means the entity is currently tombstoned
- `byReference: true` marks a `cid:` schema document the server names without
  its `doc`: its space's store holds the document at `seq`, verified as the
  schema document its id names, and the client takes the content from its own
  verified store, fetching with `graph.query` (section 4.3.3) any body it
  lacks. Only a schema document the server's realm registry holds travels
  this way, never with `deleted`. The frame applies once every body it lacks
  has arrived
  ([content-addressed-schemas.md](../content-addressed-schemas.md#delivery-by-reference)
  states the client's rules)
- `removes` are not deletions in storage; they mean the entity is no longer in
  the session's relevant watch-set result
- `crossings` are the value links a watch's schema traversal followed into
  another space. The server walks one space, so it stops at such a link and
  reports it instead: the target document by space, scope name, and id, and
  the path within the document's value and the schema the read needed there,
  which is what a walk rooted at the target would deliver. A serving runtime
  loads each from the target space under that selector, so the documents a
  read through the link reaches are local before anything reads them. A
  client that isn't serving loads none of them: it loads a document in
  another space when one of its reads reaches the link, so what a piece's
  derivations declare of another space costs it nothing until it runs one
  that reads there. A session
  is told of each crossing once, on the first frame whose watches reach it,
  and of all of them again on a `session.watch.set` that declares no
  `holdings`. A crossing is a hint about what to load, never a holding: a
  frame carrying only crossings is not empty, and a client that cannot load
  a crossing's target, for want of access say, carries on without it. Only
  servers advertising `syncCrossingsV1` send the field; a client of an
  older server finds the links by reading what it synced.

#### Syncs in parts

A server may send a sync too large for one message as several, to a client
that advertised `syncPartsV1`. A split divides the sync's lists (`upserts`,
`removes`, `crossings`, `operationFields` and `viewPlans`), never an entry of
one, and the concatenation of each list over the parts, in order, is the list
the sync carried. Every part repeats the sync's other fields, and every part
but the last carries `more: true`. A receiver requires the parts to repeat those
fields alike, so a list added to `SessionSync` can be divided only behind a
capability of its own.

The first part goes where the whole sync would have gone, as `response.ok.sync`
or `session/effect.effect`; each later part is a `session/effect` for the same
space and session. The server sends a sync's parts one after another, with no
other message carrying a sync for that session between them. Messages for other
sessions may come between them on the way to the client, and so may a message
for the session that carries no sync: a router's own answer to another request
of the session (a refusal), or the server's. Each
part is a message of its own: it carries its own schema and label tables, and
each bound on a message applies to each part. An entry larger than those
bounds goes alone, in a part of its own.

The client holds the parts and handles their concatenation, once the last
arrives, as the sync it would have received whole: a response completes only
then. It handles a message for the session that carries no sync as it arrives,
and takes the next sync for the session as the next part. A sync for the
session other than an effect before the last part, a part whose repeated fields
differ from the first's, and a `more` other than `true` are protocol
violations, which discard the connection, as a frame the client cannot decode
does. A connection that closes before the last part arrives loses the parts
with it, as it loses any frame in flight.

The routed host splits a sync that one message could not carry, past the
routed frame cap or the bytes a message may take, into parts of at most 1 MiB
([`routed-mode-a.md`](routed-mode-a.md)): splitting costs the server more than
sending whole. The toolshed's direct memory socket splits a sync larger than
the largest message it still sends compressed (256 MiB), or one too long for
the server to encode whole, into parts of at most 32 MiB
(`MEMORY_SOCKET_SYNC_PARTS`); an entry larger than that goes alone, in a part
of its own, as above. A direct connection given no part bounds sends every
sync whole. A server that gives up the thread between the parts of a watch
request's response cuts those parts to 1 MiB (section 4.11.2).

#### Negotiated schema-table encoding

When both peers advertise `syncSchemaTableV2`, the server MAY compact a
server-to-client `SessionSync` carried by `response.ok.sync` or
`session/effect.effect`. For each JSON Schema attached to a modern `link@1`
payload, it:

1. computes the canonical tagged schema hash
2. replaces the inline schema with `schema-ref@2:<tagged-hash>`
3. adds the interned schema to a frame-local `schemaTable` keyed by that
   hash (structurally equal to the inline schema; its serialized key order is
   not guaranteed canonical — only the hash is)

For example, the compact wire form can contain:

```json
{
  "type": "sync",
  "fromSeq": 10,
  "toSeq": 11,
  "upserts": [{
    "branch": "",
    "id": "of:example",
    "seq": 11,
    "doc": {
      "value": {
        "contact": {
          "/": {
            "link@1": {
              "id": "of:contact",
              "path": [],
              "schema": "schema-ref@2:fid1:..."
            }
          }
        }
      }
    }
  }],
  "removes": [],
  "schemaTable": {
    "fid1:...": {
      "type": "object",
      "properties": { "name": { "type": "string" } }
    }
  }
}
```

The table is scoped to one sync payload, not to a connection or logical
session. A client MUST resolve every `schema-ref@2:` before exposing the sync to
the session cache. It MUST reject a reference when the table is missing the key
or when hashing the referenced table value does not reproduce the key. It MUST
also reject a sync whose documents still carry a reserved reference at a
recognized schema position after expansion — a reference the client does not
interpret must fail the frame rather than reach the session cache as data.
After expansion, downstream consumers observe the historical `SessionSync`
shape with inline schemas and no `schemaTable` field.

Earlier revisions of this encoding also interned the `schema` field of
`$alias` records. Those records are Pattern-binding vocabulary, not links —
their `schema` field is binding metadata — and saved patterns continue to
carry them, so current servers leave alias schemas inline. Clients deployed
against the earlier revision continue to expand references at alias schema
positions, so those positions remain covered by the reservation rule below.

The compaction interns the `schema` of each entry in `crossings` the same way,
and the client expands it with the same table.

The `schema-ref@2:` prefix is reserved in the `schema` field of `link@1` and
`$alias` payloads, and of `crossings` entries. Link recognition follows the canonical cell-rep form — in
the legacy representation, the single-key `{ "/": { "link@1": … } }`
envelope — so an envelope carrying sibling keys is not a link and its contents
are ordinary data. Memory servers MUST reject set or patch operations
whose resulting stored document uses that prefix as an opaque schema string in
a recognized schema position; ordinary strings in other document positions are
unaffected.

#### Negotiated label-table encoding

The label tables were motivated by a rehearsal sync they reduced from 3,930,754
to 669,274 bytes and from 211,817 to 58,476 values. Since labs #8767, #8788 and
#8790 changed how link labels are carried, documents written carry few labels:
measured again on 2026-10-23, the tables changed under 1% of the Memory messages
in a Topics run and in a lunch-poll run, and saved at most 0.1% of those
messages' gzipped bytes. Documents written by the labs builds of 2026-10-01 to
10-15, before those changes, keep their labels until rewritten; in the heaviest
such space on the rehearsal copy, the tables reduce syncs of its label-bearing
documents from 17.6 MB to 3.8 MB, and the largest of those syncs from 190,663 to
56,201 values, under the routed default of 150,000 values per frame. The tables
change neither stored documents nor CFC decisions: they are a wire
representation that every receiver expands before reading.

When both peers advertise `syncLabelTableV1`, a `SessionSync` in
`response.ok.sync` or `session/effect.effect` may carry dense `labelTable` and
`labelPathTable` arrays. Only `upserts[].doc.cfc.labelMap.entries[]` uses these
tables: a `.label` object or `.path` array may be replaced with its nonnegative
integer index into the corresponding table. Each table is selected independently
when it saves bytes. Canonical content hashes deduplicate equal labels and paths
internally; the wire carries only indices and one copy of each selected value.

A version-3 envelope holds its label map as a tree inside the document
([the tree form](../cfc-stored-envelope.md#the-tree-form)). That tree has no
`entries`: its rows are members of nested records, each holding the name of a
label in the document's own `labels`, so it holds no reference position. These
tables replace nothing in a version-3 label map and deliver it as stored.

Inline, nonindexed CFC metadata is preserved unchanged for semantic readers,
including malformed metadata and `cfc: null` (no stored policy). The codec
validates dictionary contents and indexed references, not inline CFC semantics.
A number in a whole entry's `label` or `path` field is a dictionary reference
exactly when the sync carries that field's table, even when the sibling field is
missing, an envelope version is unsupported, or the entry sits at a numeric key
in a malformed `entries` record. Invalid indices are rejected. Without the table
the number is stored data and passes through inline on negotiated and
unnegotiated connections alike; the server emits no table beside such a number,
and commit admission refuses to store one (see the commit section below).
Numeric values inside labels, path components, or application data are not
whole-field references.

For example, these two entries refer to the same label and path:

```json
{
  "type": "sync",
  "fromSeq": 10,
  "toSeq": 11,
  "upserts": [{
    "branch": "",
    "id": "of:donuts",
    "seq": 11,
    "doc": {
      "value": { "flavor": "chocolate" },
      "cfc": {
        "version": 1,
        "schemaHash": "fid1:...",
        "labelMap": {
          "version": 1,
          "entries": [
            { "path": 0, "label": 0 },
            { "path": 0, "origin": "derived", "label": 0 }
          ]
        }
      }
    }
  }],
  "removes": [],
  "labelTable": [{ "confidentiality": [], "integrity": [] }],
  "labelPathTable": [["flavor"]]
}
```

Both tables belong to this sync alone. The server compacts labels and paths
before schemas. The client expands schemas first, then labels and paths, before
delivering the sync to session consumers. It removes both metadata tables and
restores exact labels, paths, and ordering. Invalid table contents and invalid or
out-of-range indices reject the frame. One shared 16 MiB expansion budget counts
the cumulative canonical encoded label and path bytes referenced by the sync,
including the codec tag at each occurrence. Schemas nested inside label links
are complete before this accounting. This encoding changes neither stored
documents nor CFC policy decisions.

A client that cannot decode or expand a server frame discards that connection:
skipping an effect would let a later sequence acknowledge state the client never
received. The failed frame reaches no session consumer and receives no
acknowledgment. A reconnectable transport resets its connection, fences queued
frames from it, and restores sessions from their last applied state. A transport
that cannot reset terminates its sessions with the receive error. Recovery
declares the replica provider's holdings, or the local watch view's holdings when
there is no provider. The server's delivery cache is not a valid baseline for a
frame the client could not apply. A server without `sessionHoldings`, or a view
of explicit scope instances without a provider, terminates the affected session
instead. An invalid handshake fails the connection attempt before sessions are
admitted.

### 4.2.4 Batching

The current JSON wire format does not define a separate batch envelope. Clients
issue one request per message in this pass.

## 4.3 Commands

### 4.3.1 `transact` — Write Operations

```typescript
// Shown at module scope.
interface TransactRequest {
  type: "transact";
  requestId: string;
  space: SpaceId;
  sessionId: SessionId;
  commit: ClientCommit;
}

interface Commit {
  seq: number;
  branch: BranchId;
  sessionId: SessionId;
  localSeq: number;
  original: ClientCommit | BranchLifecycleWrite;
  resolution: {
    seq: number;
    resolvedPendingReads?: Array<{ localSeq: number; seq: number }>;
  };
  invocationRef: Reference | null;
  authorizationRef: Reference | null;
  revisions: StoredRevision[];
  // The operations the server elided: a `cid:` set of the stored content,
  // or every operation of an identity commit (03-commit-model.md §3.6.1).
  // An elided operation produced no revision and advanced no head.
  elidedOpIndexes?: number[];
  createdAt: string;
}

type TransactResult =
  | { ok: Commit }
  | { error: ConflictError }
  | { error: TransactionError }
  | { error: AuthorizationError };
```

Path conventions on the wire:

- `ClientCommit` reads and writes use full document paths.
- `readValue` / `writeValue` style helpers are client-side conveniences that
  prepend `"value"` before constructing those commit paths.
- Immutable `snapshot:` and Fabric `data:` document reads are local-only. Clients may read them during
  traversal, but must not serialize them into `ClientCommit.reads` because they
  have no server sequence and do not participate in conflict validation.
- query selectors remain value-relative and are re-rooted by the shared
  traversal layer.

#### Negotiated commit metadata encoding

When both peers advertise `groupedCommitReadsV1`, a transact request can
carry `groupedReads: true`. In each of its confirmed and pending read lists,
a run of 2–16 consecutive reads with identical basis metadata can be sent
as `[header, prefix, ...suffixes]`. The header holds the shared read fields
other than `path` and `nonRecursive`. Each suffix is `[mode, ...segments]`:
0 omits `nonRecursive`, 1 sets it true, and 2 sets it false. All path
components are literal strings. Other reads stay inline and in order.
The receiver reconstructs the original commit before admission and replay.
The expanded request must fit its slot limit, and repeated encoded headers
and prefixes together may account for at most 16 MiB per request.
Before a first send, the client checks the grouped frame against its transport
bounds and the expanded read list against the endpoint slot limit when known.
A routed hello that carries only the router's frame limit leaves the expanded
read check to the endpoint. Replays are encoded for the current connection.

When both peers advertise `commitLabelTableV1`, a `transact` may carry dense
`commit.labelTable` and `commit.labelPathTable` arrays. Each table is local to
that commit and selected independently when interning saves bytes. Nonnegative
integer references replace only labels and paths in actual CFC metadata carried
by set operations or supported patch payloads at their document-relative metadata
positions. Patch payloads include newly supplied and compared values; patch
pointers, order and indices retain their meaning.
Application values, reads, preconditions and unrelated operation payloads retain
their original representation. Metadata-looking application objects do not
become reference positions merely because they have `label` or `path` keys.

As with sync tables, nonindexed inline metadata, including malformed CFC
subtrees and `cfc: null`, reaches semantic CFC readers unchanged. Such a subtree
does not prevent compression of eligible metadata elsewhere in the commit.
Dictionary contents, including unused slots, and indexed references remain
codec-validated. A numeric whole entry `label` or `path` is a reference exactly
when the commit carries the corresponding dictionary, even under an unsupported
version, with a missing sibling field, or at a numeric key in a malformed
`entries` record; it must then resolve through that dictionary. This rule also
applies at document-rooted patch positions. Without the dictionary the number is
not transport metadata: the request parses, and commit admission refuses a
resulting document whose whole entry `label` or `path` is a number, including
one a `move` or `increment` patch produces from application data, because no
dictionary is stored with a document and a stored number could never be
resolved. The one exception keeps a document stored with such a number before
this rule existed writable: admission accepts a resulting document whose
`cfc.labelMap` equals the one the write replaces, so only a write that changes
the label map must leave no number in it.

A version-3 label map holds no number at a label or a path: each row holds the
name of a label in the document's own `labels`. Admission holds such a map to a
different rule: it refuses a resulting document whose version-3 label map no
reader can produce labels from, and a commit that changes which label a name of
the stored map stands for
([What the store refuses of a handed envelope](../cfc-stored-envelope.md#what-the-store-refuses-of-a-handed-envelope)).
The same exception applies to the first of the two: a version-3 document whose
label map equals the one the write replaces is accepted.

The client compacts a temporary outgoing message before Fabric encoding and
transport byte/node validation. It retains the original inline commit for
pending requests, conflict handling and reconnect replay. Each send uses the
current connection's negotiation; a replacement connection without the
capability receives the inline representation even for a retained commit.

The server performs bounded wire decoding, then expands negotiated metadata
before validating the request's commit shape or running CFC and storage checks.
Unnegotiated tables, malformed table contents, out-of-range references, and
expansion beyond the codec's shared 16 MiB referenced-label/path byte budget
reject the request before commit application.
That budget counts cumulative canonical encoded label and path bytes at every
reference, including the codec tag. Expansion removes the tables and restores
exact metadata; internal and stored commits use the inline representation.

The same capability permits tables at `response.ok.labelTable` and
`response.ok.labelPathTable` in transaction acknowledgments. These dictionaries
replace only metadata labels and paths in set revisions' `.document.cfc` and
patch revisions' `.patches` operands at document-rooted metadata positions. Delete
revisions carry no metadata payload. Revision identifiers, sequence numbers,
operation indices, patch order and pointers, and application values retain their
meaning. Each acknowledgment has its own 16 MiB cumulative
referenced-label/path expansion budget, independent of the request's budget.
Dictionary labels are self-contained: the sender never interns a label that
carries a reserved schema reference at a schema position, leaving that label
inline where schema expansion handles it, and a receiver rejects a dictionary
that carries one, even in an unused slot. Sync schema tables do not supply
schemas to acknowledgment label tables. Nonindexed inline CFC metadata is preserved for semantic readers,
including malformed subtrees and `cfc: null`; the numeric-reference rules above
apply independently of sibling fields and envelope versions.

The server compacts a temporary response in the connection's send path before
wire encoding and byte/node validation. Normal accepts and exact replay results,
including commits resent after session resumption, use the current connection's
capability. Stored results and original commits remain inline; a replacement
connection without the capability receives inline acknowledgments.

The client expands acknowledgment metadata before resolving the request or
delivering revisions to commit consumers and replica caches. It rejects
unnegotiated tables or references and malformed or over-budget encodings through
the same connection-discard and recovery path as invalid sync metadata. Send
preparation runs sync and acknowledgment label transforms before schema
compression; receive preparation expands schemas before either label transform.
Sync and acknowledgment dictionaries have separate contexts, and
`syncLabelTableV1` does not authorize acknowledgment tables.

Routed transport validates the compact frame's structural bounds and routing
fields and forwards its original payload to the Memory endpoint. It neither
expands commit metadata nor re-encodes an expanded body through the transport's
node limit. The generic signed effective-capability descriptor includes this
boolean under the same client/public-offer intersection as other encodings;
original client flags retain their existing authentication bindings.

### 4.3.2 `query` — Deferred In This Pass

The older simple `/memory/query` surface is not currently exposed on the v2
wire. One-shot reads in this pass use `graph.query` directly.

### 4.3.3 `graph.query` — One-Shot Schema Traversal

`graph.query` performs one-shot schema-guided traversal.

```typescript
// Shown at module scope.
type ValuePath = readonly string[];

type ValueSchemaPathSelector = Omit<SchemaPathSelector, "path"> & {
  path: ValuePath;
};

interface GraphQueryRoot {
  id: EntityId;
  selector: ValueSchemaPathSelector;
}

interface GraphQueryRequest {
  type: "graph.query";
  requestId: string;
  space: SpaceId;
  sessionId: SessionId;
  query: {
    roots: GraphQueryRoot[];
    branch?: BranchId;
    atSeq?: number;
    includeAuthoredSeq?: boolean;
  };
}

interface GraphQueryResult {
  serverSeq: number;
  entities: EntitySnapshot[];
  authoredSeq?: number;
}
```

The selector path is relative to `document.value`, not the full stored document
root. The server converts it to a document path by prepending `"value"` before
running shared traversal.

A `graph.query` result carries every entity with its document, whatever the
connection negotiated: delivery by reference (section 4.2.3) applies to
session sync frames only. A query whose roots are `cid:` schema documents is
how a client fetches the bodies a frame named by reference, and it adds
nothing to the session's watch set.

When `includeAuthoredSeq` is true, `authoredSeq` is the highest authored commit
sequence in the query's branch at or below `atSeq` (or `serverSeq` when omitted),
and is zero when none exists. This metadata requires the same authenticated READ
authority as the query and does not load document values. A client waiting for
serving coverage through a captured head can request it with empty roots and
wait for W to cover that authored sequence. A watermark document's revision
alone is not evidence that intervening authored commits have been covered.

### 4.3.4 Entity Identifier Discovery and Lookup

#### `entity-id.list` — List Live Entity Identifiers

`entity-id.list` returns the identifiers of live entities in the default branch
and space scope. The server reads the current entity index and does not select
or return stored entity values. The result is sorted by identifier.

```typescript
// Shown at module scope.
interface EntityIdListRequest {
  type: "entity-id.list";
  requestId: string;
  space: SpaceId;
  sessionId: SessionId;
  after?: EntityId;
  limit?: number;
  expectedServerSeq?: number;
}

interface EntityIdListResult {
  serverSeq: number;
  ids: EntityId[];
  nextAfter?: EntityId;
}
```

The command requires `READ` access to the space. Deleted entities, user-scoped
entities, and session-scoped entities do not appear in the result.

The server caps `limit` at 1,000 identifiers. `nextAfter` is present when
another page exists. The client sends that value as `after` and sends the first
page's `serverSeq` as `expectedServerSeq` on every continuation. If the space
changes between pages, the server returns `SnapshotChangedError`. It does not
silently restart the enumeration or combine pages from different snapshots.

A request without pagination fields retains the original protocol behavior and
returns the complete list. This compatibility path is for clients connected to
servers that advertise `entityIdListing` without `entityIdPagination`.

#### `entity-id.exists` — Test One Live Entity Identifier

`entity-id.exists` tests the same live, default-branch, space-scoped identifier
index without selecting an entity value.

```typescript
// Shown at module scope.
interface EntityIdLookupRequest {
  type: "entity-id.exists";
  requestId: string;
  space: SpaceId;
  sessionId: SessionId;
  id: EntityId;
}

interface EntityIdLookupResult {
  serverSeq: number;
  exists: boolean;
}
```

The command requires `READ` access to the space. It does not reveal user- or
session-scoped instances of the same identifier.

### 4.3.5 `session.watch.set` — Replace the Session Watch Set

The watch set defines the union of queries whose results the session wants kept
up to date.

```typescript
// Shown at module scope.
interface WatchSpec {
  id: string;
  kind: "query" | "graph";
  query: GraphQuery;
}

// As defined in section 4.1.2.
type SessionHolding = {
  id: EntityId;
  scope?: CellScope;
  seq: number;
  deleted?: true;
};

interface WatchSetRequest {
  type: "session.watch.set";
  requestId: string;
  space: SpaceId;
  sessionId: SessionId;
  watches: WatchSpec[];
  // The client's declared holdings (section 4.1.2): when present, the
  // response's `sync` is the difference between the new union and these.
  holdings?: SessionHolding[];
  // On every part of a set staged in parts: the set's name, the number of
  // parts before this one, and on every part but the last, `more` (servers
  // advertising `watchSetPartsV1`; see below).
  stage?: string;
  part?: number;
  more?: true;
}

// The answer to a staged part that more parts follow.
interface WatchSetStagedResult {
  staged: true;
}

interface WatchSetResult {
  serverSeq: number;
  sync: SessionSync;
}
```

Semantics:

- the provided watch list replaces the entire prior watch set for the session
- the server recomputes the union of watched entities
- the response carries the initial `sync` needed to bring the session cache in
  line with the new interest set: the whole union when the request declares no
  `holdings`, and otherwise the difference between the union and the declared
  holdings — a held document at its current seq is elided, a changed or
  unlisted one is delivered, and a held document the union no longer covers is
  removed. This is how a client whose server session lapsed (an expired
  resume, a restarted server) re-establishes its watches without downloading
  again every document it still holds
- later committed changes continue to arrive via `session/effect`

A client may stage a set too large for one message in parts, to a server that
advertises `watchSetPartsV1`. Each part is a `session.watch.set` with a request
ID of its own, the set's name in `stage` (an identifier every part of the set
carries), a `part` counting the parts before it, and a share of the set's
`watches`, `holdings` and `views`; every part but the last carries `more: true`.
The server holds a part that more parts follow and answers it with
`{ staged: true }`, changing nothing the session holds, and the last part
replaces the watch set with the concatenation of every part's lists, as the one
set they divide would: its response carries the sync. A part may leave out a
list it has no entries for; the set names `holdings` or `views` when any part
does. The joined set is checked as one set: a view named in two parts is
refused as one named twice in one set is.

A part numbered 0 starts a staged set, ending any set the session staged
before. The server refuses, as a `ProtocolError`, a later part that does not
follow the parts of its set the server holds, and with it the set: the parts
after it are refused too, as none follows the parts held, so a set staged in
parts is applied whole or not at all. A set without `part` is whole, and it and
any other watch mutation of the session end a set the session was staging, and
are applied as ever; a router or a routed host can have refused the set's last
part itself, leaving the server parts no part follows. A watch mutation the
server refuses unread, or for a session whose lease has run out, ends nothing. A staged set also ends
when its connection closes, and when the session closes, is revoked or is
opened again. A server holds at most 64 parts of one set before the last part,
and at most 64 Mi characters of the parts of every set a connection's sessions
are staging; a part past either is refused, and with it its set.

A client sends a set's parts back to back on one connection, before any later
watch mutation of the session, and takes the first refusal among their answers
as the set's.

### 4.3.6 `session.watch.add` — Extend the Session Watch Set

`session.watch.add` incrementally adds new watch specs into the existing
session watch set by `id`.

```typescript
// Shown at module scope.
interface WatchAddRequest {
  type: "session.watch.add";
  requestId: string;
  space: SpaceId;
  sessionId: SessionId;
  watches: WatchSpec[];
}

interface WatchAddResult {
  serverSeq: number;
  sync: SessionSync;
}
```

Semantics:

- each provided watch with a new `id` is added to the existing watch set
- if a provided watch reuses an existing `id` with the same definition, it is a
  no-op
- if a provided watch reuses an existing `id` with a different definition, the
  server rejects the request; clients must use `session.watch.set` to replace
  the full watch set
- new graph watches are evaluated from their new roots only
- traversal stops immediately when it reaches an already tracked
  entity-plus-selector pair
- the server returns the inline `sync` needed for the mutation; pure additive
  growth does not emit `removes`
- a later write that leaves a document reached by no watch, because the link
  that reached it changed, is pushed as a `remove` by the refresh that re-walks
  the changed document (section 4.6.3)
- watch mutations are applied in order per session; clients must serialize
  `session.watch.set`, `session.watch.add` and `session.watch.remove`
- a session's frames reach the wire in the order the server records their
  documents as delivered: a response to a watch mutation or a resume and a
  `session/effect` each go out in the step that records them, or, for a
  response sent in parts across turns (section 4.11.2), begin to, with every
  later effect held behind its last part, so a frame that
  leaves out a `cid:` document because the session holds it never precedes the
  frame carrying that document, with its body or by reference. A session's
  own accepted write is the one document no frame carries, and the marker
  covering it can follow a frame that
  leaves it out, so a client resolves such a frame's references through its own
  pending writes

### 4.3.7 `session.close` — End One Session

`session.close` ends a session and leaves the connection open. A client that
holds sessions for several spaces on one connection uses it to release one of
them.

```typescript
// Shown at module scope.
type SpaceId = string;
type SessionId = string;

interface SessionCloseRequest {
  type: "session.close";
  requestId: string;
  space: SpaceId;
  sessionId: SessionId;
}

/** `ok` of the response. */
type SessionCloseResult = Record<string, never>;
```

Semantics:

- the session leaves the connection: a later request naming it gets a
  `SessionError`, and the server sends it no further `session/effect`
- the session's presence memberships end, and the rooms' other members are
  told (section 4.13.1)
- the session is no longer client demand: under server execution no serving
  loop derives values for it, and it no longer counts as a live client
  session of its space (`docs/specs/server-side-execution/serving-loop.md`
  §1). A session whose connection closes with no `session.close` stays client
  demand for its detach grace, since its client may come back. A server that
  advertises `sessionClose` but predates this rule keeps a closed session as
  client demand for the grace as well; the handshake does not tell the two
  apart, and a client sends the same request to either
- the session stays resumable for the detach grace a session keeps after its
  connection closes, so a client that opens it again soon after, presenting
  its latest `sessionToken`, resumes it. Its read ceiling stays recorded
  meanwhile, and the open that resumes it decides again, from what that open
  declares, whether it is demand
- the connection's other sessions are unaffected
- a `session.close` naming a session the connection does not hold gets a
  `SessionError`

### 4.3.8 Branch and History Commands

A server advertising the `branches` capability serves five session commands
about a space's branches and its history. `06-branching.md` holds the
semantics of each; this section holds the wire shape and what each requires
of the session. Every one carries `requestId`, `space` and `sessionId`, and
its result carries `serverSeq`.

| Command          | Further fields                       | Result                | Requires |
| ---------------- | ------------------------------------ | --------------------- | -------- |
| `branch.create`  | `name`, `parentBranch?`, `forkSeq?`  | `branch: BranchInfo`  | WRITE    |
| `branch.delete`  | `name`                               |                       | WRITE    |
| `branch.list`    |                                      | `branches`            | READ     |
| `history.list`   | `branch?`, `before?`, `limit?`       | `commits`             | READ     |
| `branch.restore` | `source?`, `sourceSeq?`              | `seq?`                | OWNER    |

- A request the engine refuses, for a name that is taken, a fork point outside
  the parent's history or below the store's compaction floor, or a branch
  that does not exist, gets a `QueryError` carrying the reason.
- `branch.create` refuses, the same way, a name that holds a control character
  or that begins with `view-demand:` or `view-support:`.
- `history.list` reports a commit as a restore (`restored`) only when it is a
  `system` commit.
- `branch.restore` restores the default branch only, and only from its own
  history: the server refuses a `source` other than the default branch with a
  `QueryError`, after the OWNER check (`06-branching.md` section 6.15). It is
  serialized with the space's commits, and the documents it writes reach the
  space's sessions as any commit's do.
- A client sends none of these to a server that does not advertise `branches`.

Merge commands remain deferred (`06-branching.md` section 6.7).

### 4.3.9 `session.watch.remove` — Shrink the Session Watch Set

`session.watch.remove` removes watch specs from the existing session watch set
by `id`. A server advertises it with the `watchRemoveV1` capability flag; a
client talking to a server that does not removes a watch by sending the
remaining set with `session.watch.set`.

```typescript
// Shown at module scope.
interface WatchRemoveRequest {
  type: "session.watch.remove";
  requestId: string;
  space: SpaceId;
  sessionId: SessionId;
  watchIds: string[];
}

interface WatchRemoveResult {
  serverSeq: number;
  sync: SessionSync;
}
```

Semantics:

- each listed watch is removed from the session watch set; an id the set does
  not hold is ignored
- the server releases what the removed watches alone reached (section 4.6.3):
  the union of watched entities is what the watches that remain reach
- the response carries the difference between what the session has been
  delivered and the new union: an entity the union no longer covers is sent
  in `removes`, and an entity it still covers is not resent unless it changed
- the cursors of operation watches that remain are kept

### 4.3.10 `pattern.lifecycle` — Run a Pattern-Lifecycle Verb

`pattern.lifecycle` runs one of the pattern-lifecycle verbs — `upload`,
`instantiate`, `setsrc`, `follow` — in the session's space, as the session's
principal.
A server advertises it with the `patternLifecycle` capability flag. The verbs,
their arguments, and their receipts are defined in
[`server-pattern-lifecycle.md`](../../features/server-pattern-lifecycle.md).
A request on the session reaches the process that serves the space, since the
space's memory connection is routed to that process.

```typescript
// Shown at module scope.
type SpaceId = string;
type SessionId = string;

interface PatternLifecycleRequest {
  type: "pattern.lifecycle";
  requestId: string;
  space: SpaceId;
  sessionId: SessionId;
  verb: "upload" | "instantiate" | "setsrc" | "follow";
  /** The verb's arguments; the session supplies the space. */
  body: Record<string, unknown>;
}

/** `ok` of the response: the verb's receipt. */
type PatternLifecycleResult = Record<string, unknown>;
```

Semantics:

- a request naming a session the connection does not hold gets a
  `SessionError`
- the server refuses a message of more than 8 MiB in UTF-8
  (`PATTERN_LIFECYCLE_MAX_BYTES`) with `payload-too-large`. A client refuses
  before sending a request whose encoding takes more than that, or more than
  its connection takes in one request: 4 MiB on a routed connection
  (`ROUTED_QUEUE_LIMIT`), which the router would otherwise refuse by closing
  the connection
- the DID the session was opened as must itself hold WRITE on the space; a
  grant reached only through a proof chain's root issuer (section 4.5.1) does
  not count, since the verb commits with the requester's own trust. An
  anonymous session, or a principal without WRITE, is refused with `forbidden`
- the server hands the verb, its `body` unread, the principal and the session to
  the handler its host installed; a server with no handler refuses with
  `server-execution-off`, and a handler that throws is refused with `internal`.
  The handler validates `body` and refuses one that does not match the verb's
  schema with `invalid-request`
- the server finishes handling the frame once the verb has started, and sends
  the response when the verb settles. Frames after it for the same space are
  not held behind the verb (section 4.11.2), and on a routed connection the
  request's credit returns to the router when the frame's handling ends
- a refusal is an error named `PatternLifecycleRefusal` whose `code` names the
  reason (section 4.7); `server-pattern-lifecycle.md` lists the handler's
  codes
- a client raises `lifecycle-unsupported` without sending when the server does
  not advertise `patternLifecycle`. A connection lost before the response
  leaves the verb's outcome unknown

### 4.3.11 `space.invite` — Administer a Space's Invitations

`space.invite` runs one operation of the space's invitation service as the
session's principal. A server advertises it with the `spaceInvites` capability
flag. The service, its operations, their bodies and results, and its refusal
codes are defined in the
[invitation service contract](../../../runtime/toolshed/README.md#space-invitations),
which also exposes them as HTTP routes.

```typescript
// Shown at module scope.
type SpaceId = string;
type SessionId = string;

interface SpaceInviteRequest {
  type: "space.invite";
  requestId: string;
  space: SpaceId;
  sessionId: SessionId;
  invite: {
    operation: "create" | "list" | "revoke" | "receipts";
    /** The operation's body, as the HTTP route takes it. */
    body: Record<string, unknown>;
  };
}
```

Semantics:

- `redeem` and `preview` are not among the operations. The identity redeeming
  holds no grant on the space yet, and opening a session needs READ, so
  redemption travels as the `invite` of a `session.open` (section 4.1.2). A
  preview always travels as its signed HTTP route, whoever sends it, including
  a principal that has a session or has already redeemed, so one transport
  serves the client deciding whether to redeem. A `space.invite` naming
  `redeem` or `preview`, an unknown operation, or a body that is not exactly
  the operation's fields gets the refusal any unreadable message gets
  (section 4.2.1)
- a request naming a session the connection does not hold gets a
  `SessionError`
- the service runs the operation as the DID the session was opened as, with
  the public origin the server's host configured as the invitation host; it
  decides what that DID may do, and every operation here takes an explicit
  OWNER grant. An anonymous session is refused with `not-owner`
- the response's `ok` is the service's result for the operation, the body the
  HTTP route returns
- a refusal is an error named `SpaceInviteRefusal` whose `code` is the
  service's code (section 4.7). A server given no invitation host refuses
  every request with `invite-service-unsupported`, and a client raises the same
  code without sending when the server does not advertise `spaceInvites`

### 4.3.12 `served` — Deliver a Crossing to a Space's Owner

`served` carries one crossing from the serving host of one space into the
session's space, for the process that owns that space to admit: the host's
side of
[owner routing](../server-side-execution/serving-loop.md#2-the-lease-single-deriver-operationally), where a crossing
was a call on the host's own co-hosted memory server. A server advertises it
with the `servedRequests` capability flag. The session is the host's routed
session to the owner, open as the identity of the host's process.

```typescript
// Shown at module scope.
type SpaceId = string;
type SessionId = string;

interface ServedRequest {
  type: "served";
  requestId: string;
  space: SpaceId;
  sessionId: SessionId;
  kind: "append" | "commit" | "acl";
  /** The crossing, in the kind's shape, which the server hands on unread. */
  body: Record<string, unknown>;
}

/** `ok` of an `append`: the admitted entry's position, or that the target's
 * `eventId` horizon already held it. */
interface ServedAppendResult {
  seq?: number;
  deduped: boolean;
}

/** The body of a `commit`: a foreign wave batch in the memory boundary's
 * encoding, and the sender's number for the commit it makes. */
interface ServedCommitBody {
  batch: string;
  localSeq: number;
}

/** `ok` of a `commit`: the position the batch committed at. */
interface ServedCommitResult {
  seq: number;
}

/** The body of an `acl`: a served access-list change as the list of changes
 * it applies, and the sender's number for the commit it makes. */
interface ServedAclBody {
  change: {
    space: SpaceId;
    actingPrincipal: string;
    actingSession?: string;
    capabilityRef: string;
    sourceEvent: { space: SpaceId; sidecarId: string; eventId: string };
    changes: Array<{ principal: string; level?: string; actor: string }>;
  };
  localSeq: number;
}

/** `ok` of an `acl`: the position the list's commit landed at, or nothing
 * where the change left the list as it was. */
interface ServedAclResult {
  seq?: number;
}
```

The kinds are the serving loop's three crossings, and each body carries the
sender's `localSeq`, the number the crossing's commit is keyed by on the
session together with the session's id. An `append` is one delegated event
append (`serving-loop.md` §5): its body is the entry the owner's
`commitDelegatedAppend` takes, without the target space, which the session
names, and without the session, which is the one the request came on. A
`commit` is a foreign wave batch (`protocol.md` §2b), which the owner commits
as the sender's own sink would have, under the same delegated admission and
the same refusals, and reports to its own server as the warm authored commit
that activates the space there. An `acl` is a served run's change to the
session's space's access list, as the list of changes rather than the
function that applies them; the owner rebuilds the function and commits the
change as its own loop's would be (`Server.commitServedAclChange()`), under
the carried actor. A batch or change for a space other than the session's is
refused.

Semantics:

- a request naming a session the connection does not hold gets a
  `SessionError`
- the server refuses a message of more than 8 MiB in UTF-8
  (`SERVED_REQUEST_MAX_BYTES`, the `pattern.lifecycle` bound) with
  `payload-too-large`. A client refuses before sending a request whose
  encoding takes more than that, or more than its connection takes in one
  request
- the session's principal must be of the access list's delegating class,
  and not a peer that only reads; any other session is refused with
  `forbidden`. The class is the server's own process identity
  (`acl.delegatingDids`), which is the whole class where every process of a
  deployment shares one identity, and its peers (`acl.isDelegatingPeer`).
  Behind the memory router, where each toolshed has an identity of its own,
  the peers are every toolshed identity the deployment's directory lists,
  except one it lists `delegating: false` (`routed-mode-a.md`, "Toolshed
  deployment inputs"). The directory is read on each decision, so a toolshed
  removed from it is refused from the next request. A person's own toolshed
  names its peers itself, and they only read there, so it refuses them every
  `served` request (section 4.3.13). The crossing then runs under the actor
  its body carries, as the delegated carriage does on the host's own server
  (`protocol.md` §2): the deployment's processes trust each other's carried
  actor claims, and admissibility comes from the validated grant
- the server hands the kind, the `body` unread, the space, the principal and
  the session id to the handler its host installed; a server with no handler
  refuses with `unavailable`, and a handler that throws is refused with
  `internal`. The handler answers with the kind's result, or refuses with
  `refused` for a crossing the owner's admission rejects deterministically.
  What a refusal means to the sender is the crossing's own rule: the outbox
  retires an `append` refused as `refused` and keeps one refused as
  `unavailable` or `internal`, and a wave fails foreign on every refusal of a
  `commit` or an `acl` alike, withholds its home commit, and replays the
  event (`protocol.md` §2b)
- for an `acl`, the owner resolves the carried grant against the entry the
  run delivers, which lives in the stream of the source event's space, a
  space the owner need not own: it reads that space's store, which the
  deployment's one shared store gives every process. A deployment whose
  owners hold stores of their own carries the entry in the request or has the
  source's owner verify it; neither is specified here
- the server finishes handling the frame once the crossing has started, and
  sends the response when it settles. Frames after it for the same space are
  not held behind it (section 4.11.2)
- a refusal is an error named `ServedRequestRefusal` whose `code` names the
  reason (section 4.7)
- a client raises `served-unsupported` without sending when the server does
  not advertise `servedRequests`. A connection lost before the response
  leaves the crossing's outcome unknown, and the sender's own rule says what
  it does then: the outbox keeps its row and sends it again, and the owner's
  `eventId` horizon dedupes the repeat; a wave fails foreign, withholds its
  home commit, and replays the event, whose next run reads what the lost
  reply applied (`protocol.md` §2b)

### 4.3.13 Peers That Only Read

A person's own toolshed holds that person's spaces for a deployment it is not
part of. It takes its delegating peers from its own configuration
(`MEMORY_DELEGATING_DIDS`) and none from any directory: the serving identities
of the provider the person chose. The footing is that choice, with the
provider's runtime assumed attested; attesting it is an open problem, and
nothing here checks it. The deployment in turn lists such a toolshed
`delegating: false` (`routed-mode-a.md`, "Toolshed deployment inputs"), so it
is in no other server's class.

Its peers only read there: the server's `acl.isDelegatingPeer` answers
`"reads"` for each. Such a peer may:

- open a session bound to a space's owner (`actingAs: "space-owner"`), whose
  READ-class decisions run as that owner, or a session as itself
- read and watch
- run a SQLite query carrying a reader, which the server admits only for a
  reader the space's access list grants READ
  (`sqlite-builtin/04-server-execution-and-transactions.md`, "Referenced
  databases and reader authorization")

It does nothing else:

- a `served` request from it is refused with `forbidden` (section 4.3.12)
- its open of a space with no store on the server is refused, and creates none
- its open may neither present a proof chain nor redeem an invitation, and
  its `space.invite` requests are refused. Nor is anyone's open admitted
  with a chain that passes through it
- every request needing WRITE or OWNER, and a removal of its own access-list
  entry, is refused with `AuthorizationError`, whatever the list grants it,
  `ANYONE` included. A list that grants `ANYONE` WRITE still admits any other
  principal's write as that principal

The server asks `acl.isDelegatingPeer` on each decision, so a peer it stops
naming is refused from its next request, its owner-bound sessions with
`SessionRevokedError`. The toolshed reads `MEMORY_DELEGATING_DIDS` when it
starts, so removing a peer from that list takes effect at the restart, which
ends every session.

These rules rest on the toolshed enforcing access lists (`acl.mode` `enforce`)
over a store per space, with server execution on and no peer among its service
DIDs. The toolshed refuses to start otherwise. It does not set
`requireExplicitAcl`: a space without an access list stays readable and
writable by its authenticated principals, as on any toolshed outside Mode A,
and the holder's own identity, which under server execution is no service DID,
keeps the OWNER rights each space's list grants it, disk-source registration
among them. A peer still writes nothing there.

## 4.4 Selectors

Selectors still describe sets of entities or schema-guided traversals. The
protocol change in this revision is not selector syntax; it is the transport
model for delivering live updates.

## 4.5 Authentication

### 4.5.1 Current Pass

Transport-level authentication is only partially implemented in this pass.
Write-class requests may carry `invocation` / `authorization` payloads so they
can be persisted alongside accepted commits, but the current wire protocol
still uses plain JSON envelopes rather than full UCAN message framing.

On memory WebSocket routes, `session.open` itself is authenticated, in one of
two ways. A signed `session.open` carries its own authorization:

- the request must carry `invocation` and `authorization`
- `invocation.cmd` must be `"session.open"`
- `invocation.iss` must be a DID whose signature verifies
- `invocation.sub` must match the requested `space`
- `invocation.args.session` must match the requested session descriptor
- `invocation.args.protocol` must be the memory protocol
- `invocation.challenge` must match the current connection challenge
- the challenge must still be live
- the challenge must not have been used already on this connection
- `invocation.aud` must match the server audience from `hello.ok`
- `invocation.iat` and `invocation.exp` are signed into the invocation
- `invocation.exp` must not be expired beyond the server clock-skew grace
- the signature must verify against `invocation.iss` for the hash of
  `invocation`

A `session.open` naming a `principal` rests on the connection's
authentication of that principal, where the server advertises
`connectionAuth`. A key authenticates at connection level and renews before
its lease expires:

```typescript
// Shown at module scope.
type DID = string;

interface ConnectionAuthInvocation {
  iss: DID;
  cmd: "connection.auth";
  aud: DID;
  args: { protocol: "memory" };
  challenge: string;
  iat: number;
  exp: number;
}

interface ConnectionAuthRequest {
  type: "connection.auth";
  requestId: string;
  invocation: ConnectionAuthInvocation;
  authorization: { signature: Uint8Array };
}

/** `ok` of the response. */
interface ConnectionAuthResult {
  principal: string;
  /** Unix second the authentication runs out at. */
  expiresAt: number;
}

interface ConnectionChallengeRequest {
  type: "connection.challenge";
  requestId: string;
}

/** `ok` of the response. */
interface ConnectionChallengeResult {
  challenge: { value: string; expiresAt: number };
}

interface ConnectionReleaseRequest {
  type: "connection.release";
  requestId: string;
  principal: string;
}
```

- `invocation.cmd` must be `"connection.auth"` and `invocation.args.protocol`
  the memory protocol
- `invocation.aud` must match the server audience from `hello.ok`
- `invocation.challenge` must be a challenge the server issued on this
  connection — in `hello.ok`, in a `session.open` response, or in response to
  `connection.challenge` — that has not expired and that `invocation.iss` has
  not already signed
- `invocation.exp` must not be expired beyond the server clock-skew grace
- the signature must verify against `invocation.iss` for the hash of
  `invocation`

A challenge that is unknown to the connection, expired, or already signed by
the same key is refused with a `retriable` `AuthorizationError`; every other
refusal is permanent. One challenge accepts several keys, once each, so
authenticating two keys needs no ordering between them. A client holding no
usable challenge asks for one with `connection.challenge`.

On direct connections the SDK shares a lease renewal's complete outcome with
mounts for that key, including mounts arriving during the renewal's backoff.
A retriable refusal keeps those mounts pending while the renewal retries with
a fresh challenge. Its retry rate is independent of the number of waiting
mounts. Permanent refusal, connection loss, client closure or failure, and a
mount's cancellation end its wait. Canceling a mount leaves the renewal and
other mounts running. Session restoration has its own retry policy.

An authentication is a lease. It runs out at the invocation's `exp`, or an
hour after it was accepted, whichever is sooner, and the response says
which. From then on a `session.open` naming the principal is refused, a
request on a session opened as it is refused with a `retriable`
`AuthorizationError`, and such a session is sent no `session/effect`. A new
`connection.auth` for the same key, over a challenge of its own, renews the
lease: the sessions are served again, each evaluated in full so nothing it
missed is lost. A client renews ahead of the end. A `connection.release`
ends the authentication early and leaves the sessions the principal opened
under the lease they had. A connection holds at most 64 principals, and a
`connection.auth` for a new one past that is refused, permanently, until one
is released.

A `session.open` naming a principal the connection has not authenticated is
refused with a permanent `AuthorizationError`. One naming an authenticated
principal is admitted as that principal exactly as a signed open is admitted
as its verified issuer: the space's ACL decides what the session may do, and
a resume by a principal other than the one the session is bound to is
refused. It uses no challenge, so such opens are handled concurrently across
spaces. Its session descriptor is not signed; the connection is what
authenticates the sender.

A signed `connection.auth` authorizes more than a signed `session.open`
does: every space its key can reach through this server while its lease and
connection remain valid, where a signed open is good for one space. The
challenge binds it to one connection.

Opening a previously unused space may initialize empty backing storage, but
`session.open` is not itself a logical write or claim.

When ACL policy is active, the authenticated principal is evaluated against
the space ACL document (wire entity id `of:<space DID>`) for every command. The
row for a deleted space applies whether or not the policy is active:

| Stored ACL state | Effective access |
| --- | --- |
| valid ACL with a concrete OWNER | Explicit principal grant, then `"*"`; normal READ < WRITE < OWNER ordering |
| never-created ACL, server sequence 0 | Authenticated READ only, except that the space DID itself holds OWNER; the first write must be a valid ACL-only genesis by the space identity or a service DID |
| never-created ACL, server sequence greater than 0 | Temporary pre-launch compatibility: authenticated READ and WRITE, never OWNER |
| malformed, ownerless, or retracted ACL | No ordinary access (fail closed) |
| a deleted space's deletion tombstone | No access for any principal, service DIDs included, for good |

Configured service DIDs hold implicit OWNER on every space, so they can
initialize or repair ACL state, except a deleted space's. The exact space DID
holds OWNER only while the space has no ACL document and no history, which is
what genesis needs and all it needs; after that it holds what the ACL grants it,
like any other principal, except where that key is not a person's identity.
The key is a person's in a space that declares no kind, whose store records no
root delegation, and whose current ACL or genesis ACL makes the space itself
OWNER (a Home space) or that has no ACL. In every other space,
outside `off`, the server refuses a `session.open` the space DID signs once the
space has history, in that space or any other this server holds, and refuses
every request of the session that DID opened to commit the genesis once the
genesis has landed. It admits a delegation the space DID issued only in its own space and
only as the space's root delegation ("Proof chains" below), so a kept, leaked
or recovered space key grants nothing. A space DID therefore cannot repair a
malformed or retracted ACL, and cannot claim a populated space that has none.
A valid ACL
mutation is a whole-document, space-scoped replacement on the default branch and
must retain at least one concrete (non-`"*"`) OWNER, unless it deletes the
space, as below. A patch, a document `delete`, a mixed ACL/data commit, and
last-owner removal are rejected. These shape and genesis rules are hard storage
invariants in both `observe` and `enforce`; `observe` relaxes only READ and
WRITE shortfalls on an already valid ACL, and refuses a principal lacking OWNER,
so no principal can write a space's ACL while a deployment stages its access
control. The one ACL mutation a principal without OWNER may make, in both modes,
is removing its own entry: a replacement whose document is the stored one less
that principal's entry, and nothing else, from a list with no `"*"` entry.

A refusal that a space's ACL state decided, and that carries
`permanentEvidence`, carries `aclRevision` too: the `seq` at which the space's
ACL document is stored, the revision of the document whose state decided the
refusal, not the server's current sequence. It names the same revision for as
long as the document stands, and a new one once the document changes. A refusal
for a space whose store holds no ACL document carries `aclRevision` 0, since no
revision of the document exists.

A space's sole member deletes it, which ends it for everyone and for good.
Deleting a space writes its ACL document and never removes it: the deletion
commit is an ACL-only commit, shaped as any other, whose document is a
deletion tombstone rather than an access list:

```json
{ "deleted": { "by": "did:key:z6Mk..." } }
```

`by` names the committing principal, and the deletion tombstone holds nothing
else. The server admits it only when the stored ACL is valid and its one entry
is at OWNER, naming either the committing principal or the principal the
session's capability resolves to through a verified proof chain, the chain's
root issuer ("Proof chains" below). For an ordinary space that entry is the
deleting principal's own, so another member has to be removed, visibly and
through the ordinary check, before the space can be deleted. That asks no
authority an OWNER does not already hold. A self-owned space, whose list names
the space's own DID and whose owner acts through a delegation from it, is
deleted through the chain, as every other OWNER act on it is. A server whose
access-list policy admits no delegations, and so advertises no
`sessionOpenProofs`, refuses every chain, and there only an entry naming the
committing principal admits a deletion. A delegation is not an entry in the
list, so another holder of one loses access with no commit of its own first, as
it does when an owner replaces the list; and since `by` still names the
committing principal, the deletion tombstone is the one place such a space
records the identity that acted for it. A self-owned profile's space, whose list
also grants `"*"` WRITE, has that entry removed by an ordinary list replacement
through the chain before it is deleted. A Home space, while its list has a
Home's shape, is deleted only by its own DID acting as itself, never through a
chain: a space whose list grants its own DID OWNER and that declares no kind,
which is how the server already tells a home when it resolves the `actingAs`
binding. INV-15 says what that test guarantees, and that an OWNER who first
replaces the list is no longer held to it.
"Nothing else" binds the document's `value`, the deletion tombstone itself; the
fields beside it are held to what any ACL write holds them to.

From the deletion commit on, the server refuses every command any principal
sends the space, a service DID's included, with a permanent `AuthorizationError`
carrying `deleted: true` and, as `aclRevision`, the deletion commit's `seq`. The
server checks for deletion once it has routed the command and, for a command
that names a session, found that session open, and before every other check, so
a command to a deleted space reports the deletion and never a shape, capability
or genesis failure. The server revokes the sessions open on the space with the
`session/revoked` reason `deleted`. Every command on one of those sessions, on
the connection that held it and while that connection is routed to the space,
reports the deletion too, whether it was in flight at the revocation or arrived
after it, as a command its client sent before the revocation reached it does.
Any other connection naming the session is told only that it holds no such
session. The session that committed the deletion receives its transact response
first and its revocation after, as a member's
session does when it removes its own entry. The server admits no further commit
to the space on any write path, engine-direct writes from the serving plane
included, so no principal can undo the deletion. These checks run before a
commit's write transaction starts, so the engine repeats the deletion tombstone
check inside that transaction for every fresh commit, and checks a deletion
tombstone commit's own clauses there too, against the ACL as stored: a deletion
committed through another connection in between still refuses the commit, with
the same refusal (INV-15). All of this holds in every ACL mode, `off` included,
as do the admission rules above for a commit that writes a deletion tombstone: a
deleted space is refused whatever the policy, since a mode that admitted commits
to one could undo it. A deletion tombstone is not an access list, so a server
rolled back to a release that does not know deletion tombstones finds the ACL
malformed, and refuses the space to every principal but a service DID.

The server sends the `deleted` marker and the `deleted` reason to every client,
whatever the client advertises. A client that predates the marker reads the
refusal as the permanent `AuthorizationError` it is. One that predates the
reason discards the `session/revoked` frame, whose reason it does not
recognize.

The shape and genesis rules are catalogued as **INV-12** (ACL mutation commit
shape) and **INV-13** (ACL genesis precedence and authority), and deleting a
space as **INV-15** (space deletion), in
[`09-invariants.md`](09-invariants.md#inv-12--acl-mutation-commit-shape) —
go there for the exact admission predicate, what each rejection message means,
and what is and is not known about why the whole-document rule exists. A client
that writes the ACL through an ordinary value-surface `set` emits `op: "patch"`
and is refused with "ACL mutations must replace the space-scoped ACL document";
it must address the whole document instead.

Genesis remains an explicit transaction, and creating a space is the only
thing that writes one. A create action generates a fresh key pair from random
data, opens one session authenticated as that key through the same route every
later session for the DID takes, and commits the genesis document against a
confirmed absent ACL: the creator as OWNER, together with any grants the
creator chose (`StorageManager.createSpace(acl, { root?, spaceKind? })`,
reached as `Runtime.createSpace()`). The key is used for nothing else, and is
dropped once the commit is confirmed. The creator is the concrete owner, and
can later grant access to other principals or to `"*"`. Opening a DID that has
no history writes nothing: it is not a space, and stays that way.

The genesis commit may also declare the space's kind, in the commit's
`spaceKind` field: a string of lowercase words joined by hyphens, at most 32
characters. The server admits it only on the space's genesis commit, made by
the space identity itself, on the default branch, holding nothing but the
ACL-only `set`, and only when it equals the `spaceKind` the committing session
declared. It refuses `spaceKind` on every other commit, in every ACL mode,
whoever makes it, and so the kind never changes once sealed. A custom root
reservation is held to the same rules
([`custom-space-roots.md`](../../features/custom-space-roots.md));
[`space-kinds.md`](../../features/space-kinds.md) describes the kind.

A space that owns itself also declares its root delegation in its genesis
commit, in the commit's `rootDelegation` field: the bytes of the one delegation
its key issues (`StorageManager.createSelfOwnedSpace`). The server admits the
field only on the space-key ACL genesis, in every ACL mode, and refuses, with a
`ProtocolError`, a value that is not a delegation the space's own key issued
over the space, covering a session open, never expiring, and whose signature
verifies. No session declares it, since the genesis is the key's own statement.

The one space born on open is a Home space, whose DID is its user's own. When
the active identity is the space DID and the space has no ACL document and no
history, the storage manager's first mount writes `{ [space]: "OWNER" }` in a
temporary bootstrap session and then mounts the durable session. A populated
Home space with no ACL document is left as it stands. Populated spaces with no
ACL remain public under the compatibility row above.

The server's unauthenticated `writeDocument` operator path cannot create a
fresh space or mutate the ACL document while ACL policy is active. Its access
to ordinary documents in an already-created space remains a known deferred
blob-authorization issue.

The server caches, per space and principal, the capability the space's ACL
resolves to. The cache is valid only for the store as it was when the entry
was made: each space's entry records the store's SQLite `data_version`, read
on the space's connection just before the ACL, and a cached decision is served
only while a fresh reading matches. Otherwise the space's entries are dropped
and the ACL is read again, on the current snapshot, before the operation is
authorized. A commit the server makes to the ACL drops the entries itself. So
a grant written to the space's store through another connection, by another
process on the same host, admits its principal at that principal's next
`session.open`, and a revocation written there refuses the principal's next
command, without a restart. A change that lands while a request is being
authorized is seen by the next request. When the dropped entries show the ACL
document itself at a new revision, the space's next refresh turn also runs
what follows an ACL commit the server makes: it revokes the sessions the
change deauthorized, before any frame of that turn, and sends
`session/admissible` for the principals it admits; the request that found the
change schedules that turn. Each capability check costs one prepared pragma
read.

The challenge protects against replay of a captured signed `session.open` after
the original WebSocket handshake has moved on.
It also limits a captured open to the connection that received the challenge.
Audience binding protects against replaying an open signed for one memory host
to another memory host.

This does not prevent every relay attack.
A fully interactive relay can still forward the server challenge to a signer
and forward the signed result back to the same server.
The user or calling code still needs to intend the operation it signs.
Transport security, origin checks, and product-level signing prompts remain
part of the complete security boundary.

The memory protocol does not add encryption above WebSocket.
The `messageCompressionV1` envelope changes representation only and provides
no confidentiality or integrity protection. Compressed frame sizes reveal
plaintext-length and repeated-substring correlations, so callers must not treat
wire length as confidential.
Remote deployments must expose the route over `wss` or another TLS-protected
transport.
Plain `ws` is only appropriate for local development or a trusted private
transport.

Broader ACL-based read opens and non-owner session opens are implemented by the
server ACL policy when enabled.
Route-level `Origin` checks remain future work on the v2 websocket route.

#### Proof chains

A `session.open` may present a UCAN proof chain: delegations by which a
principal the access list grants hands its authority over the space down to
the principal opening the session. The server verifies the chain and resolves
the session's capability, READ, WRITE and OWNER alike, from the access list's
grant to the chain's **root issuer**, while the session's principal stays the
key that opened it: scope partitions, commit attribution, presence, and
`session/admissible` are unchanged. [`profile-delegation.md`](../profile-delegation.md)
is the design this serves, and the delegation's encoding is specified there.

A server advertises `sessionOpenProofs` when its access-list policy admits
delegations, and refuses every chain when it does not; a client holding a
chain for the space refuses such a server before opening, rather than open
under its key's own grant and be refused there. The chain is
`authorization.proofs`, the delegations' bytes as their issuers encoded them,
in order from the root. A signed open also names their CIDs in
`invocation.prf`, in the same order; the invocation is signed, so a relay
cannot add, drop, or reorder proofs without invalidating the open. An open
naming a connection-authenticated `principal` carries the proofs alone, since
proofs are per space and connection authentication is per key.

The server, after authenticating the open's principal, checks that:

- `proofs` is a non-empty array of bytes, and on a signed open `prf` names
  exactly one CID per proof
- each proof decodes as a delegation of the shape the design specifies, and
  its CID, computed over the bytes as received, is the one `prf` names
- each proof's signature verifies against its own `iss`
- each proof's `sub` is the requested space
- each proof's `cmd` covers `/memory/session.open`: it is `/`, `/memory`, or
  `/memory/session.open`
- each proof is within its `nbf` and `exp`, to the second: valid from the
  `nbf` second through the `exp` second, with no clock-skew grace
- the proofs link, each `aud` being the next proof's `iss`, and the last `aud`
  is the open's principal
- the open does not also carry the `actingAs` binding
- outside `off`, no proof's `iss` is the retired key of a space this server
  holds (a populated space whose key is not a person's identity), except, in
  that key's own space, the space's root delegation, which
  only a space whose ACL makes its own DID OWNER has: the one the genesis
  commit declares, or, where it declares none, the first such proof an
  admitted open presented, which the server records in the space's store
  when it first checks one
  ([`profile-delegation.md`](../profile-delegation.md#the-root-delegation-is-recorded))

The structural checks run over the whole chain before any signature is
verified, and a chain holds at most eight proofs, so a chain that fails them
costs the server no signature verification. A chain failing any check is
refused with a permanent `AuthorizationError` naming the step: no fresh
handshake heals it, and an expired proof is not retriable. The capability is
then resolved for the root issuer, and an open whose root issuer the access
list does not grant READ is refused as any ungranted principal is. Such a
refusal records no admission wait: as with the `actingAs` binding, the grant
the open would need is not the connection's principal's. The chain is fresh
per open: a resume presenting none leaves the session to its principal's own
grant.

The chain is held to after admission as it is at admission. A session opened
with a chain carries the chain's earliest `exp`; from the second after it,
the session is refused every request with a permanent
`AuthorizationError`, is ended with `session/revoked` at the first such
request, and is sent no `session/effect`, `presence/upsert`, or
`presence/remove`. That refusal comes before the
lease's, so a session whose chain and lease have both run out is ended rather
than told to renew. Nothing renews the chain: a client whose delegation has a
later expiry opens the session again with a current chain, and every open,
a reopen on the same connection included, replaces the deadline with the
chain it presents, or clears it when it presents none.

### 4.5.2 Future Target

The longer-term target is still UCAN-authorized memory commands. When that
cutover lands, the invocation object will define the command and the
authorization object will prove that
the issuer was allowed to submit it. Successful write-class commands persist
both references for later audit.

### 4.5.3 Space Authorization

When transport-level authorization lands, read commands will require read
access and write-class commands will require write access.

## 4.6 Session Sync Delivery

When a successful commit or watch-set change affects the entities relevant to a
session, the server pushes a `session/effect`.

### 4.6.1 Delivery Model

The server maintains, per session:

- the active watch set
- the highest integrated `seenSeq`
- the current session cache or enough metadata to compute deltas

The live-sync contract is:

1. determine which entities are relevant to the session's current watch union
2. compare that relevant set with what the session has already integrated
3. send one or more `SessionSync` frames to bring the session up to date

### 4.6.2 Overlap and Deduplication

Because the watch set is a union, overlapping watches dedupe naturally:

- one entity appears once in the session cache even if many watches include it
- one sync frame can satisfy many overlapping watches
- the client derives per-watch views locally from the session cache

### 4.6.3 Watch Changes

When the client replaces the watch set, or removes watches from it:

- newly relevant entities are sent as `upserts`
- entities no longer relevant are sent as `removes`
- entities still relevant but unchanged are not resent when the replacement
  declares `holdings` (section 4.3.5), or after a removal (section 4.3.9); a
  replacement that declares none is delivered in full, since the server does
  not assume a silent client holds anything

A background refresh retracts in the same way: the server attributes each
tracked document to the watch root or the linking document whose walk reached
it, and a re-walk after a write releases the attributions it does not make
again. A document left with no attribution, and one kept only by documents
that are themselves no longer reached, is sent as a `remove` in the pushed
frame. A document reached through a different link, or by another watch, is
not resent.

### 4.6.4 Cross-Session Delivery

Commits from one session must still trigger sync for all other sessions whose
watch unions are affected.

### 4.6.5 Commit Notification Model

The runtime-facing scheduler rules remain the same:

1. optimistic local commit fires one synchronous `commit` notification
2. server rejection fires a later `revert`
3. externally integrated or newly confirmed server data fires `integrate` only
   when it becomes visible beyond any newer local pending shadowing

## 4.7 Error Responses

All errors are returned in `response`. That includes a failure the server did
not anticipate while handling a request: the request is answered on its own
`requestId` with a `TransactionError` for a commit and a `QueryError` for any
other request, unless the failure is a protocol error with a name of its own.
The connection carries on, so a commit the server cannot handle fails alone,
without taking the connection or the client's other commits with it. A failure
to deliver a response is a failure of the connection instead, and closes it:
the request may already have taken effect, a commit whose verdict was lost
among them, so the client replays it and the server answers from its record.
A request is answered once. A failure after its response has gone out, such as
in delivering the self-revocation a commit defers until after its verdict, is
not answered again on the same `requestId`; it closes the connection the same
way, and the client learns on reconnecting what the lost message would have
told it.

```typescript
// Shown at module scope.
interface ConflictError extends Error {
  name: "ConflictError";
  /** Server head seq at rejection time (§3.6.4). */
  retryAfterSeq: number;
  /** First stale confirmed read per branch, entity, and scope. */
  conflicts?: Array<{
    of: string;
    scope: "space" | "user" | "session";
    /** Absent for the default branch. */
    branch?: string;
    seq: number;
    conflictSeq: number;
  }>;
}

interface TransactionError extends Error {
  name: "TransactionError";
  cause: SystemError;
}

interface QueryError extends Error {
  name: "QueryError";
  cause: SystemError;
}

interface AuthorizationError extends Error {
  name: "AuthorizationError";
}

interface ConnectionError extends Error {
  name: "ConnectionError";
  cause: SystemError;
}

interface RateLimitError extends Error {
  name: "RateLimitError";
  retryAfter: number;
}

interface PatternLifecycleRefusal extends Error {
  name: "PatternLifecycleRefusal";
  /** Why the verb was refused (section 4.3.10). */
  code: string;
}

interface SpaceInviteRefusal extends Error {
  name: "SpaceInviteRefusal";
  /** The invitation service's refusal code (section 4.3.11). */
  code: string;
}

interface ServedRequestRefusal extends Error {
  name: "ServedRequestRefusal";
  /** Why the crossing was refused (section 4.3.12). */
  code: string;
}

interface UnencodableValueError extends Error {
  name: "UnencodableValueError";
  /**
   * What kind of value the codec refused: `cycle`, `no-codec`,
   * `reserved-record-key`, `record-key-too-long` or `unwritable-state`.
   */
  code: string;
}
```

A `PatternLifecycleRefusal`, a `SpaceInviteRefusal`, a `ServedRequestRefusal`
and an `UnencodableValueError` carry `code` in the response's `error`, and a
client branches on it.

A commit holding a value the boundary codec cannot encode, such as a record
key past the format's length limit, is refused with an `UnencodableValueError`.
The same commit is refused again however often it is sent, so a client does
not retry it. Where one operation's value is what the codec refuses, the
message names that operation by its index in the commit.

## 4.8 Client Library API

### 4.8.1 Connection

```typescript
// Shown at module scope.
interface MountOptions {
  sessionId?: SessionId;
  seenSeq?: number;
}

interface MemorySession {
  mount(space: SpaceId, options?: MountOptions): SpaceSession;
  close(): void;
}
```

### 4.8.2 Space Session

```typescript
// Shown at module scope.
interface SpaceSession {
  transact(
    args: ClientCommit,
  ): Promise<Result<Commit, ConflictError | TransactionError>>;
  query(args: Query): Promise<FactSet>;
  graphQuery(args: SchemaQuery): Promise<FactSet>;
  watchSet(watches: WatchSpec[]): Promise<{ serverSeq: number }>;
  close(): void;
}
```

### 4.8.3 Session Cache and Derived Views

The client library maintains one session cache per mounted space:

- confirmed entities integrated through `seenSeq`
- local pending commits layered above that cache
- derived per-watch query results computed locally

An implementation MAY still expose convenience methods named `subscribe()` at
the client API level, but they are library constructs built on `watchSet()` and
the session cache rather than distinct server-routed effect streams.

### 4.8.4 Refusals

The client library rejects a refused request with an `Error` whose `name` is
the response's `error.name` and whose `message` is its `error.message`, and
copies onto it each marker the envelope carries: `retriable`, `code`,
`permanentEvidence`, `aclRevision`, `deleted`, `clientUpdateRequired`,
`precondition`, `retryAfterSeq`, and `conflicts`. A consumer matches on `name`
and the markers, never on `message`. A `session/revoked` terminates the session
with an `Error` named `SessionRevokedError` for `taken-over`, and
`AuthorizationError` for `unauthorized` and `deleted`; the `deleted` reason
also sets `deleted: true` on it, so a session open when its space is deleted
reports the deletion as a refused reopen would.

### 4.8.5 Session Lifecycle

On disconnect:

1. requests awaiting a response get none; retained commits and watch mutations
   stay pending, and every other request rejects with `ConnectionError`
2. the logical session may still be resumable
3. the client reconnects, replays retained commits, restores the watch set, and
   resumes integrating sync from `seenSeq` — declaring what its replica holds
   (section 4.1.2) so the server re-delivers exactly what it lacks
4. the client sends again, in their original order, the pending watch
   mutations from the first one whose answer it lacks onwards (every pending
   one, when the session was re-established), and every watch mutation made
   after them follows them

## 4.9 Blob Transfer

Blob bytes are transferred through dedicated HTTP endpoints. Blob references in
entity values remain content-addressed.

## 4.10 Branch Parameter

`branch` on read and write commands still determines which branch is being read
or mutated. If omitted, the branch the session was opened on is used
(`SessionDescriptor.branch`, section 4.1.2; `06-branching.md` section 6.16),
which is the default branch unless the open named another. The commands that
carry no `branch` and are served on the default branch alone are refused from
a session of another branch; section 6.16 lists them.

## 4.11 Message Ordering

### 4.11.1 Client-Side Ordering

Clients MUST:

- submit pending commits in increasing `localSeq` order per logical session
- integrate `SessionSync` frames in increasing `toSeq` order
- build each commit's read set from one stable snapshot
  (`03-commit-model.md` §3.3.4): either buffer incoming sync while a
  transaction builds, or verify at commit that every document the transaction
  read still holds the value it read

### 4.11.2 Server-Side Ordering

The server processes writes serially within a branch, or with equivalent
serializable isolation.

A connection handles the frames it is handed in turns, and a turn is per space.
A frame naming a space is handled after the frames handed over before it for
that space, and after every frame naming no space that was handed over before
it. A frame handled in the connection's own turn — `hello`, a `connection.*`
request, a message the server cannot read, and a signed `session.open`, which
uses the connection's one current challenge — is handled after every frame
handed over before it, so a `session.open` handed over behind the
`connection.auth` it depends on finds its principal authenticated, and two
signed opens handed over together are handled one at a time whatever spaces
they name. Frames for different spaces on
one connection do not wait for each other, so a `transact` waiting for its
space's publication lock delays nothing addressed to another space. A
`pattern.lifecycle` frame's handling ends once its verb has started, and its
response follows when the verb settles (section 4.3.10), so the frames after it
for its space do not wait for the verb. Presence
messages stay outside these turns (section 4.13.4).

For live sync, transact verdicts return INLINE before the independently batched
fan-out: N commits can apply against one watch-union recompute, which is where
the subscription pipeline's throughput comes from. A per-space publication lock
orders transactions and fan-out: the server sends the verdict while holding the
lock, completes the transaction's post-commit scheduler bookkeeping, and then
releases the lock for fan-out. Locks for other spaces remain independent. The
lock covers each complete turn, so a transaction arriving during fan-out for
its space waits for that fan-out to finish.

A server may walk a `session.watch.set` in slices (the experimental
[`MEMORY_WATCH_WALK_YIELD`](../../development/EXPERIMENTAL_OPTIONS.md#memory_watch_walk_yield)),
and with it the roots a `session.watch.add` adds to a session that holds
views and the delivery a planner's selection resolves.
The request then holds its space's publication lock from before its walk to its
response, whether or not its session holds views, and gives up the thread
between slices: frames for other spaces are handled while it waits, and
transactions and fan-out for its own space wait for it as they wait for any
other turn. The request's response is the one it gets walked in one piece,
with three differences that follow from other work running part way through it:

- a commit that takes no turn for the space, as a serving loop's does, can land
  while the walk waits. The walk reads each document as it stands when the walk
  reaches it, so before the request builds its sync it refreshes what it walked
  by the documents marked dirty since, and the sync it sends is of the store
  after that commit. A graph the session already held, which an addition
  leaves as it is, is not refreshed by the request: what the commit changed in
  it is delivered by the next fan-out, as it is for any other session. A
  commit whose marks arrive later is delivered by the fan-out those marks
  schedule
- a session replaced, closed, or left without its authority or its `READ`
  capability while the walk waited is refused, with `SessionError` for the
  first two, and nothing of the walk is kept. A selection is not installed once its
  session is replaced or closed, or its view is no longer the one it was made
  for
- a graph walked across such a commit is not kept for other sessions to share

Such a server also sends the response to a `session.watch.set`,
`session.watch.add` or `session.watch.remove` in parts where its sync takes
more than one part of 1 MiB, to a client that advertised `syncPartsV1` on a
connection that is not a routed host's, and gives up the thread between the
parts. A routed host takes a split sync's parts back to back, so a routed
session's response goes out in one pass. The first part goes out in the step
that records the sync's documents as delivered, and the rest over the turns
that follow, each cut and encoded as it goes. The request holds the space's
publication lock to that step and no further, so transactions and fan-out for
the space go on while the rest of the parts do. Until the last has gone, the
server holds every effect it builds for the session, so the session's syncs
still reach the wire in the order they were recorded (section 4.3.6), and the
request's handling does not end, so the session's next request waits for the
sync as it would for one sent whole. A part that fails to send fails the
request as a response that fails to send does: the connection closes, the
client drops the parts it held, and the session's resume delivers against what
the client then declares. An effect is sent only after a sync whose last part
has gone: one held behind a sync that failed or stopped part way is rolled
back, since a client would take it for the sync's next part, and so is a held
effect that cannot be sent, like any effect that cannot.

The remaining ordering contract is
enforced through the catch-up marker and CLIENT-side verdict parking (CT-1927):

- the server MAY coalesce multiple successful commits into one `SessionSync`
  frame
- on a live connection, the server MUST send a commit's transact response
  before any `SessionSync` frame whose `caughtUpLocalSeq` covers that commit
- for every accept and every `ConflictError` rejection, the server MUST
  stage a catch-up obligation for the committing session, and the next
  frame the batched fan-out sends that session MUST carry
  `caughtUpLocalSeq` at or above the verdict's localSeq — an
  otherwise-empty frame when nothing the session watches is dirty. Other
  rejection kinds (protocol, authorization, apply errors) carry no marker
  obligation; the client applies them immediately
- the marker means "every verdict of yours through this localSeq is
  decided, and this frame reflects those outcomes for the docs it covers."
  The frame includes a doc unless the session provably holds it (CT-1965,
  decided per doc by the LAST op the session's accepted commit applied):
  own `set`- and `delete`-produced heads are elided — the writer supplied
  the bytes (or the absence), and the verdict plus marker promote them. An
  own `patch`-produced head can hold merged state the writer cannot
  extrapolate, so it is delivered as the full post-apply document unless
  every condition below holds, in which case it is elided:
  - the commit wrote the document once, by a `patch` the engine applied
    exactly as the session sent it. A patch the engine rewrote first, as it
    stamps an appended event, is not one, and neither is any write of a
    commit that carries an `apply-op`
  - every revision between the one the session holds and the head is such a
    patch of the session's own, each applied over the one before. The
    session holds the revision the server last sent it or last elided for
    it, and its own `set` or `delete` earlier in the same fan-out batch
  - no other session's write to the document shares the fan-out batch

  The writer's replay of the patches it sent, over the revision it holds, is
  then the head: the client and the engine apply a patch with the same
  function. A head moved past the session's own write, and all foreign
  novelty, is delivered in full. REJECTED commits' docs are staged
  origin-less, so repair frames DO cover them, and a frame lost in flight
  re-stages its docs origin-less, so the retry delivers full documents.
- the CLIENT MUST NOT apply a verdict's state effects ahead of the marker
  that covers it: an accept's promotion (pending overlay to confirmed
  mirror, removing the pending local copy) is PARKED until
  `caughtUpLocalSeq` reaches its localSeq. For an elided `set` head the
  promotion installs the client's own value; for a `patch` head the
  covering frame has delivered the post-apply document, so promotion
  retires the overlay against delivered truth, or has left the document
  out, and promotion replays the commit's patches over the confirmed
  document. That replay is exact for a head the server elided under the
  conditions above, and it remains the fallback where no frame channel
  exists — unwatched docs, servers that still suppress; a
  conflict rejection's drop/revert is held by the read-repair gate
  (`finalizeRejection`, with a timeout backstop for lost connections).
  Visible state is unaffected by parking — the pending overlay already
  shows the write.
- parking splits what an accepted commit's client observers wait for. The
  transaction receipt's SETTLEMENT resolves at marker coverage:
  a settled commit means the caller's subscribed view reflects the
  committed write and the foreign novelty it was applied on top of.
  Post-commit effects gated on durability alone — verdict callbacks and
  the outbox flush — run at the VERDICT instead: delaying them to
  coverage buys nothing (they do not read the subscribed view) and costs
  a fan-out window on every effect-bearing commit. Commit callbacks keep
  the SETTLEMENT timeline — after coverage on accept, after the
  read-repair gate on rejection — because their consumers act on the
  post-commit view. A caller observing `commit().verdict` gets the earlier
  fate, while its commit callbacks still wait. The same split holds on
  rejection: the fate is sealed at rejection receipt (verdict callbacks
  fire), while settlement and commit callbacks wait out the read-repair
  gate a retry needs. Controlled-staleness fixtures can additionally use
  `commit({ holdSyncedUntilCovered: false }).verdict` to disable the
  replica's `synced()` coverage hold. Settlement and the runtime's
  pending-commit barrier keep their full timeline.

The server advertises this contract with the build-inherent
`verdictCatchUpMarkers` protocol flag. A client that sees it absent (an
older server that stamps markers only for conflicts) applies verdicts
immediately, as before; a client with no active sync consumer (no watch
view — so no frame stream to order against) also applies immediately.

## 4.12 Mapping from Current Implementation

| Current shape                              | New shape                                                 | Notes                                                     |
| ------------------------------------------ | --------------------------------------------------------- | --------------------------------------------------------- |
| `task/effect` tied to `query.subscribe`    | `session/effect` tied to `sessionId`                      | Live sync is session-scoped rather than invocation-scoped |
| Per-subscription routing                   | Watch-set union + session cache                           | Overlap is deduped at the session layer                   |
| Re-subscribe each live query independently | Restore one watch set                                     | The client still restores interests after reconnect       |
| Hash-centric semantic commit identity      | `(sessionId, localSeq)` before accept, `seq` after accept | UCAN envelope refs remain content-addressed               |

## 4.13 Presence

Presence is the ephemeral, per-participant state one client shows another —
a display name with a caret and selection, a pointer — relayed over the
memory connection because every client already holds one. It shares the
connection, the `hello` negotiation, and the session's admission to a space,
and nothing else of the memory protocol: a presence message is not a commit,
carries no `seq`, is never acknowledged, and is handled outside the ordered
frame queue the commands wait in. The server keeps room state in memory only
and forgets a participant the moment their membership ends. The server
advertises the capability as `presenceV1` (section 4.1.1).

### 4.13.1 Rooms and Membership

A room is addressed by an opaque identifier under a space. Joining requires an
open session for that space on the same connection: space access, decided by
the memory ACL, is what admits a participant, and there is no separate
presence authentication. A membership belongs to one session on one
connection, and a session is in a room at most once. Two sessions on the same
connection each hold a membership of their own, with a participant id of its
own, and neither can publish under or end the other's. Several observers of
one room on a client share the one membership their session holds.

The server assigns the participant id at join and identifies every later
publication by the membership it arrives on, never by a claimed id. A
membership ends, and the room's other members are told, on an explicit
`presence.leave`, on the connection closing, on a `session.close` of the
joining session, and on the joining session being revoked or detached — a
takeover by another connection resuming the same session included.

### 4.13.2 Record

```typescript
// Shown at module scope.

import type { FabricValue } from "@commonfabric/api";
/** Latest published state of one room participant. */
interface PresenceRecord {
  /** Server-assigned id for this membership; unpredictable and never reused. */
  participantId: string;

  /**
   * DID the publishing session was opened as, stamped by the server from
   * its session registry. Absent when the session has no bound principal.
   */
  principal?: string;

  /** Strictly increasing within one membership. */
  revision: number;

  /** Plain-text display name, bounded; never rendered as HTML. */
  name: string;

  /**
   * Per-kind state keyed by facet name: each facet a record of fabric values.
   * The server bounds the map and reads nothing inside a facet; a consumer
   * decodes the facets it knows and ignores the rest.
   */
  facets: Record<string, Record<string, FabricValue>>;
}
```

The server holds a publication to these bounds and refuses one outside them
with a `PresenceError` on the request's own response; the connection and its
sessions are unaffected:

| Bound | Value |
| --- | --- |
| Room id | `^[A-Za-z0-9_-]{22,128}$` |
| Display name | 1–80 code points, ≤ 256 UTF-8 bytes, no control or surrogate code points |
| Facet name | `^[a-z][a-z0-9-]{0,31}$` |
| Facets per record | ≤ 8 |
| Published record | ≤ 8 KiB, name and facets wire-encoded |
| Members per room | ≤ 128 |

### 4.13.3 Messages

Client to server, each a request envelope that receives a `response`:

```typescript
// Shown at module scope.

import type { FabricValue } from "@commonfabric/api";
type SpaceId = string;
type SessionId = string;

interface PresenceJoinRequest {
  type: "presence.join";
  requestId: string;
  space: SpaceId;
  sessionId: SessionId;
  room: string;
}

/** `ok` of the join response. */
interface PresenceJoinResult {
  participantId: string;
  /** Every other member that has published, at its latest record. */
  participants: PresenceRecord[];
}

interface PresencePublishRequest {
  type: "presence.publish";
  requestId: string;
  space: SpaceId;
  sessionId: SessionId;
  room: string;
  revision: number;
  name: string;
  facets: Record<string, Record<string, FabricValue>>;
}

interface PresenceLeaveRequest {
  type: "presence.leave";
  requestId: string;
  space: SpaceId;
  sessionId: SessionId;
  room: string;
}

interface PresenceRecord {
  participantId: string;
  principal?: string;
  revision: number;
  name: string;
  facets: Record<string, Record<string, FabricValue>>;
}
```

A join on a membership that already exists returns the same participant id
and a current snapshot. A publish before a join, and a publish whose
`revision` does not exceed the membership's last accepted one, are refused
with a `PresenceError`. A leave by a session that is not a member does
nothing. A member that has never published is in no snapshot and announced to
nobody.

Server to client, pushes with no request id, addressed to the session the
receiving membership joined through:

```typescript
// Shown at module scope.

import type { FabricValue } from "@commonfabric/api";
type SpaceId = string;
type SessionId = string;

interface PresenceUpsert {
  type: "presence/upsert";
  space: SpaceId;
  sessionId: SessionId;
  room: string;
  participant: PresenceRecord;
}

interface PresenceRemove {
  type: "presence/remove";
  space: SpaceId;
  sessionId: SessionId;
  room: string;
  participantId: string;
}

interface PresenceRecord {
  participantId: string;
  principal?: string;
  revision: number;
  name: string;
  facets: Record<string, Record<string, FabricValue>>;
}
```

### 4.13.4 Ordering

The connection parses each frame as it is handed to it. A `presence.*`
message is handled at that point; every other message waits for its turn
(section 4.11.2), so a presence message never waits for the commands already
waiting there. The WebSocket hosts hand each frame to the connection as soon
as the frame before it has been handed over, without waiting for that one to
be handled, so a presence frame behind a large `transact` on the same socket
reaches the room while the command is still being decided.

Within one membership the revision orders publications: the server relays only
a record whose revision exceeds the last it accepted for that membership, and
a client applies only a record whose revision exceeds the last it holds for
that participant. Outbound, presence pushes take the same send path as every
other server message, which preserves order.

### 4.13.5 Client Library

`SpaceSession.joinPresenceRoom(room, observer)` returns a membership after
delivering the room's current snapshot to the observer. Several observers may
join one room on a session and share one membership and one published record.
`publish()` sends the record at the next revision without waiting; a
publication overtaken by a newer one before it is sent is dropped, and one the
server refuses reaches the observer as a `failure` event. A session restore
rejoins every room the session was in, delivers the new snapshot — the server
assigned a new participant id with the new connection — and republishes the
last record at a fresh revision. A session that terminates ends its rooms with
a `failure` event carrying the cause, and nothing follows it.

## 4.14 Session Reports

A session report is a diagnostic a client sends about its own session to the
server serving the session's space, which counts it and keeps it where an
operator reads the server's health. It rides the memory connection because every
client already holds one, authenticated and routed to the server holding the
space, so a report lands beside that server's commit rates for the same
session (the health route's `commitRates` and `sessionReports`). Like a presence
message it is not a commit, carries no `seq`, settles nothing, and is handled
as it arrives rather than behind the ordered frame queue — which matters here,
since the space a report describes is often the one with the deepest queue.
The server advertises the capability as `sessionReportV1` (section 4.1.1).

The one reporter is the scheduler's remote-echo breaker
([`../../plans/scheduler-remote-echo-breaker.md`](../../plans/scheduler-remote-echo-breaker.md)):
a `trip` says a reactive action kept rewriting a document, each time
re-triggered by another writer's change to that same document, and that the
client is now deferring the action's re-runs; a `clear` says how a tripped
action ended.

```typescript
// Shown at module scope.

type SpaceId = string;
type SessionId = string;
/** `space`, `user:<principal>`, or `session:<principal>:<session>`, each part
 * URI-component encoded. */
type ScopeKey = string;

interface EchoBreakerReportDocument {
  id: string;
  /** The scope instance the action wrote, resolved. A serving runtime reports
   * the runs it serves for many sessions on its own session, so the report
   * names the instance rather than leaving the reporting session to stand for
   * it. */
  scopeKey: ScopeKey;
}

interface EchoBreakerTripReport {
  kind: "echo-breaker";
  event: "trip";
  document: EchoBreakerReportDocument;
  /** The action's scheduler id. */
  action: string;
}

interface EchoBreakerClearReport {
  kind: "echo-breaker";
  event: "clear";
  document: EchoBreakerReportDocument;
  action: string;
  /** Converged on the document, quiet for the breaker's reset, the action
   * unregistered, or the pair dropped from the breaker's bounded table. */
  reason: "convergence" | "quiet" | "retired" | "evicted";
  /** Echoes after the trip, each of which renewed the backoff. */
  renewals: number;
  /** Milliseconds from the trip to the clear. */
  trippedMs: number;
}

interface SessionReportRequest {
  type: "session.report";
  requestId: string;
  space: SpaceId;
  sessionId: SessionId;
  report: EchoBreakerTripReport | EchoBreakerClearReport;
}
```

The request receives a `response` whose `ok` is empty. It requires an open
session for `space` on the same connection, as presence does; a session the
connection does not hold gets a `SessionError`, and a routed connection is
re-authorized for `READ` on the space as it is for presence. Every string
carries at most 512 characters and no control character, since the server
writes report text into its log; `scopeKey` is a canonical scope key; and every
count is a non-negative integer. A report that breaks one of these is answered
as an unparseable message. The server records only the fields defined here,
under the session and the principal it was opened as. A report is best-effort
on the client: it is not sent to a server that does not advertise the
capability or while the connection is down, and a refusal is not surfaced,
since a lost report costs only the diagnostic. `SpaceSession.sendReport(report)`
is the client library's entry point. It cuts an over-long string to fit, and
does not send a report the server would still refuse, since an unparseable
message is answered under no request id.

## Routed public-stage Mode A

The opt-in router path uses the dedicated [Mode A contract](routed-mode-a.md):
router-audience client signatures, attested issuance and exact-byte receipt,
single-use socket-bound tickets, durable replay custody and independent toolshed
ACL/ownership checks. Direct Memory hosts keep the protocol described above.

Private router-to-toolshed requests additionally use
[header admission](routed-mode-a.md#private-request-body-admission): a
consecutive per-socket request ordinal, and 8-byte binary `mri\x02` request
credit in declared body bytes. The endpoint grants its whole input budget once
the socket is ready and returns each request's bytes when its turn ends; the
router sends a request only within the credit it holds. Public upload and
private response headers carry no request ordinal.
The private `routerRequestCredit` capability is required on authenticated
peers and excluded from public and effective Memory flags. It changes neither
logical Memory messages nor public `mrt\x01` framing and `mrc\x01` upload credits.
