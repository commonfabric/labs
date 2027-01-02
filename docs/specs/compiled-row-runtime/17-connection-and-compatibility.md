# Connection and compatibility

Module 17 of [the runtime](README.md). It specifies how a
client finds out what a deployment is and what it supports, how a session
opens, is kept, and ends, how a client and a server that were built at
different times decide whether they can work together, and what a client
may keep between sessions. Review it with knowledge of protocol evolution,
of how browsers cache and load a build, and of operating a deployment
through an upgrade.

## Scope

[Server host](11-server-host.md#transport) fixes the transport, one byte
encoding per message, and authentication by a signature over a challenge.
[Client and rendering](09-client-and-rendering.md#the-protocol) fixes the
messages of an open session. Neither says what a client and a server
exchange before the first of those messages, what happens when one side
is older than the other, or how an open tab survives an upgrade of the
server. This module says those things with one document and four
messages.

It introduces no version number that the two sides compare. A plan
already states its format and its execution profile
([PLAN-13](03-compiler-and-plan.md)), and everything else is decided by
named features.

## Design

### Kinds of client

- **CONN-1.** A client is one of two kinds. An _engine client_ holds a
  build of the core, applies deltas to rows, and predicts
  ([Client and rendering](09-client-and-rendering.md#the-browser-host)). A
  _row client_ holds no core: it decodes the rows, labels, and outcomes it
  is sent and predicts nothing. The `cf` command, the file-system mount,
  the agent harness, and a background service are row clients. A native
  application that draws views is an engine client: it links the core's
  native build in its process, as the shell loads the WebAssembly build.
  The server accepts the same messages from both kinds and runs them the
  same way.
- **CONN-2.** Everything a row client is sent is in the one byte encoding of
  [SERVER-9](11-server-host.md#transport), which is published with a file of
  vectors. A decoder in each language a shipped client is written in (Rust,
  TypeScript, and Swift) reads every vector to the stated value. A decoder
  kept in another repository is tested there against the same file, and that
  repository records the revision of the file it read. No client decodes a
  message with code that is not tested against that file.

### The server description

- **CONN-3.** A deployment serves one _server description_ at the fixed
  location below, over TLS, to a request with no credential.

  ```text
  https://<authority>/.well-known/cf-server
  ```

  It holds these parts and no others:

  | Part | Meaning |
  | --- | --- |
  | Identity | The principal identifier of the deployment's key |
  | System patterns | Optional `system_patterns` with the deployment DID as `publisher` and publication `space`, the `default_roots` declarations, and the `home_root`, `profile_root` and `proposals` lineage identifiers |
  | Socket | The location of the session socket |
  | Offers | The features the server supports (CONN-5) |
  | Requires | The features a client must list to be served |
  | Plans | The plan formats and execution profiles the server installs and sends ([PLAN-13](03-compiler-and-plan.md)) |
  | Compiler | The compiler's version and the language versions it accepts |
  | Builds | For each engine-client build the server serves: its identifier, the formats and profiles its core runs, and its manifest (CONN-20) |
  | Server build | An identifier of the server's own build, for diagnosis. No client compares it (CONN-5) |
  | Valid for | How long a client may keep the description |
  | Protected | `protected`, the header of the signature that the signature covers. It names the algorithm, ML-DSA-65, and nothing else |
  | Key | The `jwk` of `header`: the deployment's public key as a JSON Web Key, which its identity is derived from. The signature does not cover it |
  | Signature | `signature`, by that key, alone. The three parts are a JSON Web Signature ([IDENT-1](22-identity-and-delegation.md)) whose detached payload is the purpose `cf-row/description-v2`, the authority, and every part but these three |

  Each entry of `system_patterns.default_roots` names a purpose (`home` or
  `profile`). It gives a `source` with a publication `space` and `publisher`,
  the `lineage` to declare at genesis and an `inputs` map. Each input name
  maps to `"creator"` or `{"constant":"text"}`. Home binds its owner to the
  creator and its profile reference to the Profile lineage. Profile has no
  bindings.

  A client follows the stated publication, then calls `instantiate` with
  that lineage, empty bindings, `root` true and the optional `purpose`
  (argument 5, enum 0 for Home and 1 for Profile). The space writer selects its declaration for that purpose and
  lineage and resolves the names against the installed lock. A creator input
  must be a principal input and receives the authenticated principal. A
  release that lacks an input for a constant omits that binding. Creation
  uses the ordinary root operation and its authority, labels and receipt.

  A deployment that advertises only `home_root` and `profile_root` takes
  explicit bindings from the client. The same form remains available to
  clients that read only those identifiers and for custom roots.

- **CONN-4.** The description depends only on the deployment's identity, build
  and configuration. It reveals no user space or member information: no count, no name, no position, and no time other than its
  own lifetime. Two deployments with the same build and configuration
  serve equal descriptions apart from the identity, the key, the
  authority, and the signature. A check that a deployment is alive is a separate
  location that returns the same body for every caller.
- **CONN-23.** A server has one form. It serves the spaces in its directory,
  each made by `create`
  ([SPACE-4](21-spaces-and-membership.md#what-a-space-is)), and every
  session opens by the handshake of this module. Its configuration names no
  owner, no member, no space, no plan, and no root instance. It may bound
  who creates a space
  ([SPACE-5](21-spaces-and-membership.md#what-a-space-is)) and decides
  nothing else about a principal: a principal that authenticates is refused
  a session for no reason outside CONN-11. A deployment may, however, let its
  operator block a key or a person until a time that the operator states. The
  block covers each session whose proven chain names that key or person, as
  signer, issuer or delegate, and each session that presents a `reads-for`
  delegation
  ([IDENT-24](22-identity-and-delegation.md#representing-a-principal)) which
  that key or person issued. It covers no other session, such as one of
  another key that holds a role of its own, or one that a service opens for
  somebody else. Until the stated time the deployment refuses a session that
  the block covers with `authentication`, and ends an open one with `closing`
  and `authority`. Both messages are the same as for a chain that does not
  hold. An event already admitted runs and settles. One not yet admitted gets
  no refusal, unlike in IDENT-20, so the client keeps it. A server that lacks
  what the handshake needs, such as the deployment's signing key, does not
  start. The
  operator's own routes report the state of the process and stop it. None of
  them changes a member relation, a delegation, a revocation, or a row: an
  operator who must change one does it as a principal with a role, on a
  session.

### Features

- **CONN-5.** A _feature_ is a name that stands for message kinds, fields of
  messages, or behaviors that this specification defines together. The first
  release defines one feature, `base`, which is every message and field in
  this specification. A later change to the protocol adds a feature with a
  new name, and this specification lists it. No message carries a number
  that the two sides compare to decide compatibility. The fixed header of a
  frame and the name of the transport's subprotocol identify the encoding of
  CONN-2. Socket compression (SERVER-8) wraps that same encoding and is
  independent of the features each session negotiates.
  Signed sessions list `d52` and require `d52-compact`. For a reviewed
  template action, the review path carries the subscription and view IDs
  followed by the UTF-8 JSON confirmation payload. The server confirms
  `d52-compact` in `welcome`. A client listing only `d52` for signed
  interactions receives `update-required` naming `d52-compact`. A server
  without the required feature refuses the open with `features` (CONN-7).
  The server includes `signed-acts` in every signed session's `welcome`,
  even with a custom offer list. With `signed-acts`, a session signs the
  terms of a membership act
  ([SPACE-25](21-spaces-and-membership.md)). A review without acts ends
  at the input digest (tag 1). A review with acts uses tag 5 and appends
  the count and the acts to both the message and the signed bytes. A
  signed space act uses tag 6. Recovery needs only the role. A client
  talking to a server without this feature signs a space confirmation
  (tag 2) for reviewed verbs, including recovery. A server that requires
  signed acts accepts such a confirmation only for recovery on the
  reserved instance. A page must reload to sign a membership act.
  With `mount-reuse`, a single-subscription browser delta can omit an
  unchanged policy or reference unchanged child windows in the preceding
  confirmed policy on that socket. A parent ordinal of `0xffffffff` followed
  by a zero-based index copies that complete window, including its parent
  and labels. Indices increase strictly. With `mount-moves` as well, a parent
  ordinal of `0xfffffffe` followed by a new parent ordinal and an index copies
  that window with the new parent, so that a row added to a list does not send
  the parts inside the other rows again. A first delivery establishes a new
  baseline and carries no references. A receipt replay without its delta
  discards the policy table.
  With `removed-rows`, a browser's policy can name the removed rows that
  optional references of the page lead to (DATA-15). A page without it goes
  on showing such a reference as present, and so does a page whose session
  another server routes.
  With `failed-parts`, the policy of a browser delivery also names the places
  of sub-patterns that the server could not draw
  ([CLIENT-41](09-client-and-rendering.md#sub-patterns-in-lists)). For a
  session without it, those places stay empty except at the depth limit
  (XSPACE-59), where every session gets the same text.

  With `called-values`, an event whose handler calls other instances names the
  fields and lists per tab that the tab has changed in them, and its outcome
  comes with those that the called verbs wrote (CLIENT-53, CLIENT-54). Without
  it the call runs all the same, and the tab keeps the values of the called
  instance that it has. The server of a client that comes through a router does not learn the
  feature.
  With `unanswered-events`, an event can name earlier events of the session that
  the page has no answer to yet, and the server puts in the values per tab that
  they left (CLIENT-53). Without it the page waits for those answers first. The
  server offers it only to a session that also understands `called-values`.
  An engine client that lists `first-drawing` draws the change list of a
  `first` before its core has rendered
  ([CLIENT-59](09-client-and-rendering.md)). The server confirms it in
  `welcome`, and gives the opening reads of CONN-9 a change list only in a
  session that listed it. A client asks for a change list in its own
  `subscribe` only after that confirmation.
  With `list-reason`, a page can receive why a list has no rows (VIEW-79). A
  page that does not list it receives the refusal of the whole view instead,
  because a list without rows would look empty. A server that opens a view of
  another server for a page does not list it either.
  The optional `parts` feature says that the page opens the instances it shows
  with subscriptions of their own. The server then sends the address of each
  instance and draws none of them (CLIENT-41).
  With `tab-list-changes`, the outcome of an event also states what the
  server's run changed in the lists of the tab
  ([CLIENT-143](09-client-and-rendering.md)). A page that does not list it
  keeps what its own run of the handler did. A server that does not offer it
  states no such changes, and the page does the same.
  With `compact-views`, a browser reads an update that names the row just
  placed by its position in the edit sequence. A field with one label and
  no references can carry that label directly and its text as UTF-8.
  A session without this feature gets explicit identifiers, label and
  reference lists, and UTF-16 text.
  The optional `lock-edits` feature allows a client to confirm declaration
  renames and retirements on a source save or preview in lock update mode.
  The client checks the offers in `welcome` before sending those decisions,
  including on replay. The optional `editor-occurrence` feature adds the
  space, the instance, the nested patterns, the plan, the template, the row
  and the client's number of an editor to its address, and the reason to the
  message that closes one
  ([CLIENT-81](09-client-and-rendering.md#a-shared-editor)). With it, one
  message holds the updates for many editors of the session. It has each
  update once, with the addresses of the editors that get it, and the
  updates of an editor are in their order. So a change of a text that a page
  shows in a thousand editors is one message. The server divides a large
  set of updates into several messages. Without the feature, a message
  has one update for one editor, an address names an editor in the page's own
  view and in no part of it, and the server refuses it if a part has an
  editor at the same hole. The optional `event-provenance` feature adds
  what the client states about the origin of the values to an event and to a
  subscription ([CLIENT-140](09-client-and-rendering.md)). A server without the
  feature ignores the field of an unsigned event. A signed event carries it only
  if the server offers the feature. The optional `replica` feature covers the
  fields and the message that [Client replica](30-client-replica.md) adds: a
  hold's kind, an extent, the flag `held`, and `released`. A deployment
  that does not offer it serves every subscription as
  [CLIENT-34](09-client-and-rendering.md#lists-and-windows) states, and a
  client still keeps and catches up what CONN-22 lists.
- **CONN-6.** Every message is preceded by its kind and its length, and
  ends with a list of fields that each carry a tag and a length. A
  decoder skips a kind and a field it does not know. A sender does not
  rely on that: the server sends a kind or a field of a feature only to a
  session that listed the feature, and a client sends one only when the
  server offers it. A new reason, class or kind of outcome is such an
  addition: a session that did not list its feature gets the known one that
  asks the same of the client.

  A new reason of a refusal, a failed signed action, a save or a source reply
  states its data in the message's list of fields, and never before that list.
  These messages do not state the length of what comes before the list, so a
  client that does not know the reason finds the list only if the reason brings
  no data there.

  A class of refusal added later sends anything that it states beside its name
  as a detail, so its label has tag 2
  ([CALL-28](20-invocation-and-outcomes.md)). A client that does not know the
  class skips the detail and drops this label.
- **CONN-7.** A client lists the features it understands and the features
  it requires. The server refuses a session that requires a feature the
  server does not offer, and a session that does not list a feature the
  server requires, and the refusal names the features. A deployment
  retires clients by adding to what it requires, and withdraws a feature
  by removing it from what it offers. A change that clients without it
  cannot follow, such as a new form of the description's signature or of
  `open`, adds a feature that the deployment requires. A client rejects a
  description without Requires. When a client cannot verify the
  description's signature, it compares the description's Requires with
  the features any of its sessions can list as understood. When one is
  missing, it reports `update-required` naming those features, as the
  server would refuse its `open`, and takes no other action on that
  description. A row client loads nothing from the description, so it may
  make this comparison before it verifies the signature. An engine client
  uses a verified description that requires a feature it lacks to load
  the newest build it lists (CONN-21).

### Opening a session

A client connects to the socket. The server sends `challenge` at once.
The client responds with `open`, and the server with `welcome` or
`refused`. Because `session_anchor` is derived from `challenge` and `open`
and the initial session on a connection deterministically uses
`session_slot = 0` (CONN-26), a client may pipeline its first `subscribe`
and signed `event` messages directly after `open` (while `micro` frames
wait for `welcome`'s `micro_mac_key` and burst limits), and the server
reads them only after it has sent `welcome`.

A client that learns the server's identity from the description may connect
before it has verified the description, at the location where it expects the
socket. It sends no `open` until the description's signature holds. Where the
signature does not hold, or the description states another location, the client
closes that connection without an `open`.

| Message | Direction | Carries |
| --- | --- | --- |
| `challenge` | Server to client | A nonce, the server's identity, the server's time, and what it offers and requires |
| `open` | Client to server | See CONN-8 |
| `welcome` | Server to client | See CONN-9 |
| `refused` | Server to client | A reason (CONN-11), the features it concerns, and a time to wait where one applies |
| `renew` | Client to server | A signature over the purpose `cf-row/renew-v2` and the nonce of the last `welcome` or `renewed`, made with the session's signing key and sent without it. It covers the `Sig_structure` of a `COSE_Sign1` whose payload is that statement, as the proof of an `open` does (CONN-8). The message carries the signature alone: the session's key, which the `open` bound, fixes the algorithm |
| `renewed` | Server to client | The session's new expiry and a new nonce |
| `closing` | Server to client | A reason (CONN-17) and a time to wait before a new connection |
| `further` | Client to server | A request for a `challenge` for one more session on this connection (CONN-24) |
| `release` | Client to server | The session number to retire when both sides support `release-session` (CONN-24) |

- **CONN-8.** `open` carries the client's kind, the features it understands
  and requires, a nonce of its own, the signing key's public key, the
  signature of [SERVER-13](11-server-host.md#sessions) made with that key
  over the server's nonce and identity and the authority, the chain of
  delegations where there is one
  ([IDENT-7](22-identity-and-delegation.md#a-delegation)), a `reads-for`
  delegation where the session presents one
  ([IDENT-24](22-identity-and-delegation.md#representing-a-principal)), a
  scope where the client narrows the session
  ([IDENT-17](22-identity-and-delegation.md#acting-for-a-principal)), and,
  from an engine client, the plan formats and execution profiles its core
  runs. It may carry a name and a build of the client, which the server
  records for diagnosis and which decide nothing.
  The public key is a field of 1,952 bytes, in the encoding FIPS 204 gives
  it. The signature field holds a `COSE_Sign1` of RFC 9052: tagged, with an
  empty unprotected header and a detached payload. Its protected header
  holds the algorithm alone, ML-DSA-65 as RFC 9964 numbers it. The payload
  is the statement: the purpose `cf-row/open-v2`, the server's nonce, the
  deployment's identity, and the authority. The signature is 3,309 bytes
  in the encoding FIPS 204 gives it, and covers the `Sig_structure` of that
  header and payload with no external data, under the empty ML-DSA
  context. The structure has one encoding. The server refuses an `open`
  whose key has another length or whose signature field holds any other
  bytes. It verifies the signature with the public key, derives the
  signing key's identifier from that key, tests the chain against the
  identifier and against its own identity
  ([IDENT-30](22-identity-and-delegation.md#a-delegation)), and derives
  `session_anchor` (CONN-26) from the public key. The signed bytes do not
  name the signer: the signer is the key the signature verifies with.
  A connection presents each public key once. The first `open` that a key
  signs on a connection carries the key, and a later `open` it signs there
  carries the key's thumbprint
  ([IDENT-1](22-identity-and-delegation.md#principals)) in the same field.
  A delegation in the
  chain, and a `reads-for` delegation, is sent without its issuer's key
  ([IDENT-5](22-identity-and-delegation.md#a-delegation)). In tag 16,
  `open` carries the keys of the issuers it names that the
  connection has not presented, in increasing byte order. The server keeps
  the keys that the sessions it welcomed on a connection presented, for as
  long as the connection lasts, and refuses an `open` that names a key the
  connection has not presented.
  When `challenge` offers `first-view`, an engine client that lists it
  in `understands` may include one address in tag 15 of `open` (1 to
  2,048 UTF-8 bytes). This requests reads on the authenticated session.
  The address grants no authority and does not enter the signature or
  the session anchor.
  A harness states the number of firings that led to its run in tag 18 of
  `open` (VIEW-70), a positive four-byte little-endian unsigned integer.
  The server counts at most 32 and uses zero if the field is absent. The
  count carries no authority and is outside the signature. A router or
  another server that omits this field starts a new count.
  When `challenge` offers `held-plans`, an engine client that lists it in
  `understands` may name in tag 17 of `open` the hashes of plans that it
  keeps ([REPLICA-59](30-client-replica.md#kept-plans)): 1 to 64 distinct
  32-byte hashes in increasing byte order, one after another. An `open`
  with any other value there is refused with `authentication`. Where the
  offers in `welcome` include `held-plans`, each `first` of the session
  names such a plan in its table of plans with an empty byte string in
  place of the plan. The field asks for fewer bytes and does nothing else.
  It grants no authority, and enters neither the signature nor the session
  anchor. The server applies it to a finished message, after every
  decision about access and labels, so that it changes no decision and no
  other message. It does not say whether the server knows a hash that a
  `first` does not name. A client ends the connection when a `first` names
  a plan that it does not keep.
  The client names plans only after `challenge` states the identity that
  it holds for the deployment. That statement is not a proof. The proof is
  in `welcome` (CONN-9), and waiting for it would cost a round trip. A
  false server that receives connections for the authority, which over TLS
  needs a certificate for it, therefore learns the hashes. The same `open`
  tells it the person's identifier and the address of the page, which names
  the space. The hashes add which plans the person's pages of that space
  used, up to the bound above. For a plan whose content the false server
  knows, such as that of a published pattern, this tells it that the person
  opened the pattern there. For any other plan, the hash tells it neither
  the source text nor the name. A page's plans include those of the parts
  that it embeds from other spaces, and they are kept under the space of
  the page. So the hashes can also tell which known patterns such a part
  uses. They do not name the other space, and the plans kept under another
  space are not named.
  When enrolling a device, the client may include the issuer's signed
  home-space genesis as a `create` message in tag 12. The issuer must be
  both the space identifier and its first owner. This requires one direct,
  expiring `represents` link that names this server, with every space and
  verb in scope and the `owner` role, and no additional session scope or
  `reads-for` grant. The link may forbid further delegation, as a device's
  does ([IDENT-10](22-identity-and-delegation.md#representing-a-principal)).
  The server verifies the device signature and delegation before using the
  genesis. It creates a home space only for a missing local registration,
  under the ordinary creation policy and quota. It must establish that the
  delegation is unrevoked before it sends `welcome`. There is no separate
  reply to the embedded `create`.
  The server advertises `acts-for-write-bound` in its description,
  challenge and the optional offers field of `welcome` (tag 9). A
  client can require it in `open` to ensure the server applies
  [IDENT-26](22-identity-and-delegation.md#acting-for-a-principal).
- **CONN-9.** `welcome` carries the session's principal, the session's
  expiry, a nonce for renewal, the retry window
  ([CALL-22](20-invocation-and-outcomes.md#finding-an-outcome-again)) and
  reviewed-render validity window `render_validity_ms`
  ([CLIENT-68](09-client-and-rendering.md#trusted-actions)), the
  limits the server applies to the session (the largest message, the
  largest event and the largest value of
  [CALL-30](20-invocation-and-outcomes.md#what-an-outcome-holds), the
  largest window, the rates of
  [SERVER-24](11-server-host.md#the-sequencers-queue), and the bounds on
  presence of [SERVER-59](11-server-host.md#presence) and on unsealed
  micro-frame chains of [CLIENT-115 and CLIENT-116](09-client-and-rendering.md),
  and, to a session that listed `replica`, the bounds on holding and on
  the queue of unsent events of
  [REPLICA-26 and REPLICA-34](30-client-replica.md)),
  the session's key slot and transport key material for zero-round-trip
  signed interactions (CONN-26), a keyed token for
  requests outside the socket (CONN-13), and a signature by the
  deployment's key over the purpose `cf-row/welcome-v2`, the client's
  nonce and the session's principal.
  The `welcome` carries it as a `COSE_Sign1` with a detached payload, in
  the encoding the proof of an `open` uses (CONN-8): the signature covers
  the `Sig_structure` whose payload is that statement, and the protected
  header beside it names the algorithm. A deployment's key is new to the
  client that reads a `welcome`, as a client's key is new to the server
  that reads an `open`, so each of the two says which algorithm its
  signature was made with. A reader refuses a `welcome` whose signature
  field is the signature alone. The `COSE_Sign1` is a field of its own,
  with no key in it or ahead of it. A
  connection's first `welcome` carries the deployment's public key in
  another field, and a later `welcome` on that connection does not. A
  client keeps that key for the connection, and not for one session of
  it: a later session on the connection verifies its `welcome` with the
  key the first session verified, whichever part of the client opened
  each. A
  client that holds the deployment's identity checks that the key is the
  one the identity is derived from, verifies the signature with it, and
  ends the connection where either fails.
  The offers in `welcome` include `first-view` only when the server
  accepts the opening reads. Without this acknowledgment, the client
  sends its own requests. With it, the client reserves request IDs 1
  through 3 and subscription ID 65,536. After sending `welcome`, the
  server processes the following requests under the ordinary access,
  sequencing and delivery rules. A miss or refusal ends the sequence.

  1. Resolve the address with signing coordinates (request 1).
  2. Describe the resolved entity, using the owning instance for an
     owned row (request 2).
  3. Subscribe to the selected presentation (request 3). An instance
     or an owned row selects `[UI.web]` if present, otherwise `[UI]`.
     An explicit export selects only the default or named presentation
     matching its ID and kind. Without a matching presentation
     the sequence ends. The subscription starts with an empty cursor, a
     window of 65,536, no parameters, no held plans and no saved
     positions. It asks for a change list if the session listed
     `first-drawing`. The plans that `open` names (CONN-8) are left out
     of the response as out of any other `first`.
- **CONN-10.** A nonce is used once. An `open` that names a nonce the
  server did not send on this connection, or for which no `challenge` is
  outstanding, is refused with `authentication`. The deployment's
  configuration limits the time for an answer to a `challenge`. After that
  time the nonce is not accepted, and the reason is `unavailable`, because a
  late answer says nothing about the credentials and a new `challenge` can
  succeed:

  - Where the connection carries no session, the server sends the refusal
    when the time ends, whether or not an `open` comes.
  - Where it carries a session, the server sends nothing when the time ends,
    because the client could take the refusal for one of its first session.
    It refuses the next `open`, unless it has sent another `challenge`.
    Only one `open` gets this reason.
- **CONN-11.** A `refused` has one of these reasons, and the connection ends
  after it, unless it answers a further `open` (CONN-24):

  | Reason | Meaning | What a client does |
  | --- | --- | --- |
  | `features` | The client requires a feature the server lacks | Reports the features. A new build of the server is needed |
  | `update-required` | The client lacks a feature the server requires, or its core runs none of the server's plan formats and profiles | Loads a newer build (CONN-21) or reports that the tool has to be updated |
  | `authentication` | The signature, the chain, or the stated scope does not hold, or an operator blocked the client (CONN-23) | Does not retry by itself with the same credentials |
  | `unavailable` | The server cannot open a session now, or the answer to its `challenge` did not come in time (CONN-10) | Waits and connects again. The wait is at least the stated time, and at least an interval that grows with each refusal up to 10 seconds. A random part is added |

  A principal the deployment's configuration does not admit gets
  `authentication`. A delegation or read grant needs a check of the issuer's
  revocations (IDENT-20). If the server holds the issuer's home space but
  cannot read the revocations it needs, it refuses with `unavailable`. A
  fenced home whose revocations are on record still answers the check.
  A missing home that leaves the check unanswered gives `authentication`.
- **CONN-12.** A session is with a deployment and names no space. Every
  later message names its space, and the principal's role there is
  checked for each message
  ([SPACE-15](21-spaces-and-membership.md#members-and-roles)). A
  deployment that runs several processes presents one socket, one
  session, and one sequence of messages
  ([CLIENT-14](09-client-and-rendering.md#the-protocol)) to a client. How
  it routes a message to the process that holds a space is not visible to
  a client.
- **CONN-13.** A request outside the socket that needs a principal, such
  as the request for a first screen
  ([CLIENT-79](09-client-and-rendering.md#the-first-screen)), carries the
  session's keyed token in a header and never in a location. The token is
  verified where it is used, holds for that session only, and ends when
  the session does ([CLIENT-64](09-client-and-rendering.md)). The server
  serves nothing that depends on a space or a principal to a request
  without one.
- **CONN-26.** From the handshake's server identity, challenge nonce,
  client nonce, and authenticated ML-DSA-65 signing key (CONN-8, CONN-9),
  client and server derive the 32-byte `session_anchor`
  (`SHA256("cf-session-v2\0" || server_did || challenge_nonce ||
  client_nonce || signing_key_bytes)`) that every discrete event signature,
  gesture signature, and batch-seal signature binds to this session
  ([CLIENT-65, CLIENT-112, CLIENT-115](09-client-and-rendering.md)).
  `session_slot` is deterministic per connection (`0` for the initial
  `open`, and `1, 2, ...` in order for subsequent sessions opened via
  `further` on the same connection under CONN-24, echoed in `welcome`)
  indexing the session's authenticated public key on that connection so
  pipelined and steady-state event frames omit the 1,952-byte public key;
  `welcome` also supplies a 32-byte per-session `micro_mac_key` for
  16-byte `micro` frame keyed hashes (CLIENT-113, LABEL-79) and states
  `seal_age_ms`, `max_unsealed_frames`, `max_unsealed_bytes`, and
  `seal_deadline_ms` (CLIENT-115, CLIENT-116). A renewal (CONN-14) keeps
  `session_anchor` and `session_slot`, and a new session on a reconnect
  may reuse `session_slot = 0` on the new connection with a fresh
  `session_anchor` and `micro_mac_key`.

```rust
// Shown for illustration only.
struct Open {
    kind: ClientKind, // Engine or Row
    understands: Vec<Feature>,
    requires: Vec<Feature>,
    client_nonce: [u8; 16],
    signing_key: SigningKey, // the public key, or its thumbprint once presented
    signature: [u8; 3321], // a COSE_Sign1 whose signature that key made
    chain: Vec<Delegation>, // each without its issuer's key
    keys: Vec<[u8; 1952]>, // of the issuers named, where not yet presented
    scope: Option<Scope>,
    core: Option<CoreSupport>, // plan formats and execution profiles
    client: Option<ClientInfo>, // name and build, for diagnosis
    first_view: Option<Address>, // first-view on an engine session
    held_plans: Vec<Hash>, // held-plans on an engine session
}

struct Welcome {
    offers: Vec<Feature>,
    principal: PrincipalId,
    session_slot: u16,
    expires: u64,
    renewal_nonce: [u8; 16],
    retry_window_ms: u64,
    render_validity_ms: u64,
    limits: Limits,
    micro_mac_key: [u8; 32],
    token: Vec<u8>,
    server_key: Option<[u8; 1952]>, // in a connection's first welcome
    server_signature: Vec<u8>, // a COSE_Sign1 made with it, payload detached
}
```

### Keeping a session

- **CONN-14.** A session expires at the time `welcome` states, which is no
  later than the expiry of any delegation in its chain. Before then the
  client sends `renew`, and the server returns `renewed`. Subscriptions,
  the session's sequence, and its set of sent identifiers continue across
  a renewal. A session that is not renewed receives `closing` with the
  reason `expired`.
- **CONN-15.** A new connection is a new session with a new challenge.
  Nothing of an earlier session is restored by the server. The client
  subscribes again with the generation and the positions it last applied
  ([SERVER-18](11-server-host.md#sessions)); once it has excluded an
  unjournaled restore gap since `sent_generation` (from `first` or via
  `outcome` under CALL-18), it re-signs and resends its
  unsettled ordinary events with the same identifiers and retained logical
  invocations ([CLIENT-17, CLIENT-112](09-client-and-rendering.md#the-protocol),
  [CALL-10](20-invocation-and-outcomes.md#the-states-of-an-event)), and for
  any uncertain reviewed action always queries `outcome` first (CALL-18) without
  re-signing gesture evidence. The recorded outcomes are found because a
  retry key is scoped to the principal and not to the session
  ([CALL-20](20-invocation-and-outcomes.md#finding-an-outcome-again)).
- **CONN-24.** A connection carries one session or several. After a
  `welcome`, a client sends `further`, the server sends a `challenge` with a
  new nonce, and the client sends `open` with the chain of the session it
  adds, naming and not sending again each key the connection has presented
  (CONN-8). A `welcome` carries a number for its session, and every later
  message of either side states the number of the session it belongs to. A
  message with no number belongs to the connection's first session, and a
  message with a number never issued is refused. A message in flight for
  an ended session is discarded without another reply. In particular,
  a late request on the first session cannot elicit a refusal that looks
  like a failed `further` handshake. The number names a session that its own
  proof opened. It names no principal, and SERVER-14
  holds for each session. Sessions on one connection are as separate as
  sessions on two: each has its own principal, scope, expiry, limits,
  subscriptions, and sequence, nothing sent on one depends on another
  apart from the keys the connection has presented, and
  the server records nothing that relates them. A `refused` for a further
  `open` ends neither the connection nor a session that is open, and a
  `closing` names the session it ends or the connection. A deployment's
  configuration bounds the sessions of a connection, and `welcome` states
  the bound.

  When the client lists `release-session` in `open` and the server offers it
  in `welcome`, the client may send `release` to end that session. The server
  processes earlier requests on the session first, drops its authority and
  subscriptions, then acknowledges with a `closing` for that session. The
  client sends nothing more on the released session. Other sessions keep
  running. After the last release the connection can accept a fresh `further`
  handshake for a bounded time. A new session always gets a fresh number.
- **CONN-16.** A `first` and a `frame` state the space's generation
  ([STORE-70](06-store-and-commit.md#positions)), and `first` also states any
  `journal_gap_gen` ([SERVER-49](11-server-host.md)). A client that holds
  rows of an earlier generation discards them and what it derived from them
  and subscribes without positions; if a pending key cannot exclude a
  forced-restore gap (`journal_gap_gen` is set and either `sent_generation`
  is unknown or `sent_generation < journal_gap_gen`, checked via `first` or—for
  a sender-only session with no subscription—via `outcome` under CALL-18
  before any resend), that uncertain event enters `Unknowable` (CALL-10)
  rather than replaying blindly, whereas across a journaled restore with no
  gap after `sent_generation` the client resends unsettled ordinary events
  (hitting any effect-or-monotone retry record restored by `SERVER-49`) and
  queries `outcome` first for any uncertain reviewed action without
  re-signing old gesture evidence (CONN-15, CLIENT-112, CALL-10, CALL-18:
  receiving `Settled` where `SERVER-49` restored the journaled retry record).
  A client that holds rows at a later position than the server offers within
  one generation treats the server as a different generation and reports it,
  because a store has been replaced without its generation being raised.

### Ending a session

- **CONN-17.** Before the server ends a session it sends `closing` with
  one of these reasons:

  | Reason | Meaning | What a client does |
  | --- | --- | --- |
  | `restart` | The process is stopping, the deployment is being upgraded, or the client released this session | On a requested release, expects no retry delay and stops. Otherwise waits the stated time, reads the server description again, and connects |
  | `expired` | The session was not renewed | Connects again |
  | `authority` | A delegation in the chain no longer holds ([IDENT-20](22-identity-and-delegation.md#ending-a-delegation)), or an operator blocked the client (CONN-23) | Does not connect by itself with the same chain |
  | `protocol` | The session sent a message the server could not read, or one that its state does not allow. Its number in the message is 4 | Reports a fault of the client, and does not expect the same client to fare better on a new session |
  | `features` | The server now requires a feature the session did not list, or no longer offers one it requires | As for `refused` with the matching reason |

  After `closing` the server admits no event from the session. An event
  the session sent that was not admitted gets no outcome: on its next
  session the client excludes any unjournaled restore gap since
  `sent_generation` (via `first` or `outcome`) before re-signing and sending
  unsettled ordinary events, and for an uncertain reviewed action always
  queries `outcome` first as
  [CALL-10](20-invocation-and-outcomes.md#the-states-of-an-event) specifies
  (applying `Settled`, waiting on `Admitted`, entering `Unknowable` when
  `NotRecorded` falls before `trimmed_before_ms` or cannot exclude a
  `journal_gap_gen`, and presenting the action for a fresh gesture only when
  `NotRecorded` proves non-execution, CONN-15, CONN-16, CLIENT-112).

  When the shell stops after an end, it offers to connect again. While events
  wait, it sends them on the next session, as above. If it cannot store them
  for that, it lists them, and connects without them only when the person
  chooses so. Asked again, it tries to store them again. After `protocol`, one
  of those that it sent on that session, and that the server may not have read,
  can be the message that the server could not read. The shell then also offers
  to connect without these and the later ones that depend on them. It lists
  them, and gives them up only when the person confirms. It removes them from
  storage before it connects.
- **CONN-18.** A session that does not read its messages is not ended for
  that. The server drops its queued deltas and marks its subscriptions
  for resynchronization
  ([SERVER-12](11-server-host.md#transport)), and the next message the
  session reads for each such subscription is a `first`.

### Connecting again, and answers the client does not know

- **CONN-27.** When a session ends, is refused, or cannot be opened:

  - _The client connects again by itself_ if the connection was lost or could
    not be made, where CONN-11 or CONN-17 says so, after `authority` if it
    holds a newer chain, and after a reason it does not know if the message
    states a time to wait. A server states a time with each later reason that
    can pass by itself.
  - _It waits_ before each such connection: the longer of the stated time, if
    any, and its own wait, and then a random time of at most that length and at
    most a minute.
    Its own wait starts at 250 ms and doubles with each attempt up to 10 s.
    Each session that a client keeps has its own, which starts again only
    after that session has stayed open for more than 30 s. A person can ask
    during a wait, and the client then tries at once. A program can limit how
    long its client goes on, as the command line does for one command.
  - _Otherwise it stops_, or loads a newer build (CONN-21), and connects again
    only when its program asks. An interactive program asks only when its
    person asks. Any other program waits in the same way between its requests,
    and its own wait goes on to double up to a minute.
  - _It keeps its unsettled events_, until its person gives them up, and
    returns them to its program with the reason, or with `unknown`. A view that
    stays on the page keeps them with the rest of what
    [CLIENT-7](09-client-and-rendering.md#the-browser-host) names. Before the
    client ends or loads its page again, it writes them to storage that its
    next start reads for the same principal. Where it cannot, it tells the
    person which actions were not confirmed. When the person closes the page or
    loads it again, [CLIENT-136](09-client-and-rendering.md#the-protocol) says
    what happens to the events that are not in that storage.
- **CONN-28.** An answer to one request that the client does not know ends
  only that request.

  - _An unknown reason or class is a refusal_, in a `refusal` and in a refused
    or `rejected` event
    ([CALL-14](20-invocation-and-outcomes.md#what-an-outcome-holds)). The
    library returns it as refused, with `unknown` as the reason. The client
    does not ask again by itself.
  - _An unknown kind of outcome leaves the event uncertain_, and so does an
    unknown answer to an `outcome` query, because the event may have taken
    effect. On this session the client neither sends it again nor reports it
    as refused, and does not hold back later events for it. Only later edits
    in the same run of edits to one value, and an event that carries one, can
    wait for it, because the server keeps the order of these edits
    ([STORE-89](06-store-and-commit.md)). It removes the event's prediction,
    and tells the person or the program that it does not know whether the
    action took effect. After that session,
    CONN-15 and
    [CALL-10](20-invocation-and-outcomes.md#the-states-of-an-event) apply. Where
    a client reads on one session and writes on another, the two count as one
    session here, which ends when both have ended. An unknown answer to another
    request that changes something, such as `create`, is reported as uncertain
    too.

A part of CONN-27 is built. A page of the browser shell that opens or shows a
pattern connects again by itself after a lost connection, `restart` and
`expired`. It keeps its views and their events while it does, and goes on after
`unavailable`. It waits before each attempt as above, but a person cannot ask
for an attempt during a wait. Before it loads a newer build, it writes its
events to storage, or tells the person which were not confirmed. After an end
with a reason that it does not know, it connects by itself only if the server
stated a time. The FUSE row mount connects again without a wait, when an
operation needs the server, after a lost connection, `restart`, `expired` and
`unavailable`. After a reason that it does not know with a stated time, it does
so once that time has passed, and earlier operations fail. After any other
reason it stops, and a person mounts it again. The native client connects again
by itself for a write that it sent, unless its program turns that off. It makes
one attempt at once after a lost connection. After `restart`, `expired` and
`unavailable` it waits as above, within the limit that its program sets for the
write. Its own wait starts again with each write. The rest of CONN-27 is not
built.

CONN-28 is built in the browser client and the FUSE mount, for the end of a
request and for an event. Three parts are not built. An event that stays
uncertain is not reported as `Unknowable` after the retry window. An unknown
result of a save, a `create` or an installation ends more than its own request.
Guest code in an embedded view gets a fault for an uncertain event.

The native client does what CONN-28 says, and also gives the number of the answer
that it does not know.

An edit in a run of edits to one value names the edit before it, and the server
answers `busy` until that one is settled
([STORE-89](06-store-and-commit.md)). So if the edit before it is uncertain and
has no recorded outcome, the later edits in that run wait, and so does an event
that carries one of them. Other events do not wait. In the next session
the client can send the earlier edit again, and the later ones then follow. It
can do so only within the retry window, and only if the server's history since
that edit has no gap. After that, the earlier edit is `Unknowable`
([CALL-10](20-invocation-and-outcomes.md#the-states-of-an-event)), and the
server never accepts the later edits that wait for it. The native client keeps
the edits that wait in memory only, so they last as long as its program runs.

### Builds and assets

- **CONN-19.** An engine client's core runs a plan only when the core
  supports the plan's format and execution profile, because a prediction
  made under another profile differs from the server's result. A difference
  in data versions alone refuses no client (CORE-113). A server
  does not send a plan to a session whose `open` did not list the plan's
  format and profile. Where a subscription needs such a plan, the server
  sends `closing` with the reason `features`.
- **CONN-20.** The files of an engine-client build are served at
  locations that contain the digest of their content and are never
  changed. A build's _manifest_ lists every file of the build with its
  digest and its length, and the core among them. The server serves every
  file of a build for as long as the description lists the build, and it
  lists a build for at least the session lifetime after a newer build
  replaces it, so a tab that began on a build can load the rest of it. A
  host that embeds the shell can fetch a manifest, verify each file, and
  serve the build itself.
- **CONN-25.** A navigation to any route of the shell, including a direct
  link or a reload, returns the page of a build the signed server
  description lists. The page loads its scripts, worker and WebAssembly
  core from the digest-addressed locations in that build's manifest
  (CONN-20). Publishing another build during the load cannot mix the two.
  A request for a missing asset or service endpoint returns an error.
- **CONN-21.** An engine client told `update-required`, or `closing` with
  `features`, loads the newest build the description lists. Before it
  replaces itself it writes its unsettled events to storage that the new
  build reads, or, where it cannot, it tells the person which actions
  were not confirmed and waits for the person. It never discards an
  unsettled event without one of the two. An engine client whose core
  cannot read a plan the server sends does the same, if the newest build
  has another core. Each page does so at most once for each build, and
  otherwise tells the person that it needs another version. A page that
  embeds a pattern gets this message as an error and shows it itself.
- **CONN-22.** What a client keeps between sessions, and when it stops
  being usable, is this and nothing more:

  | Kept | Usable until |
  | --- | --- |
  | A plan, a bundle, an interface, by plan hash | Always. A hash names one content |
  | A file of a build, by digest | Always |
  | The server description | The lifetime it states |
  | Rows and positions of a subscription | The space's generation changes, the reader changes ([REPLICA-1](30-client-replica.md#one-file-per-principal-and-deployment)), or one of the causes of [REPLICA-40](30-client-replica.md#what-may-be-kept) removes them |
| Label entries, as the server sent them to the reader | A row that is kept refers to them (REPLICA-5) |
| Session-scope rows of a client instance | The instance's person discards them (REPLICA-36) |
  | A resolved identifier | Always, as a designation ([ADDR-14](18-addresses.md#resolution)). What a name resolved to is not kept |
  | The principal's role, and what a refusal said | Never. Each is asked again |
  | Which builds a tab loaded because a server asked for a newer one | The tab closes |
  | Which builds a page loaded because its core could not read a plan | The tab closes |
  | An unsettled event and its bytes | It settles or is rejected, or its person gives it up ([CALL-10](20-invocation-and-outcomes.md#the-states-of-an-event)) |
  | Text typed into an editor that the server has not confirmed, by principal, in one browser tab ([CLIENT-81](09-client-and-rendering.md#a-shared-editor)) | The server confirms or refuses it, it is a week old, or the tab closes. A tab keeps at most 1,048,576 characters |

  An engine client keeps these in its replica, which
  [Client replica](30-client-replica.md) specifies. A browser with no
  replica keeps plans under REPLICA-59.

## Failure modes this design rules out

| Failure | Prevented by | Found by | Evidence |
| --- | --- | --- | --- |
| A client and a server match only because one script built both, and nothing is exchanged that would tell them apart | CONN-3, CONN-7, CONN-19 | T-CONN-2, T-CONN-8 | E-001 |
| A deployment cannot retire a client: old tabs and old tools keep sending what the server no longer checks correctly | CONN-7, CONN-17 | T-CONN-3 | E-001 |
| A build identifier or a version string decides compatibility, so a build that would work is refused and one that would not is accepted | CONN-5, CONN-8 | T-CONN-2 | E-001 |
| An open tab cannot load a file of its own build after the server is upgraded | CONN-20 | T-CONN-9 | E-002 |
| An upgrade reloads a page and the person's unconfirmed actions are lost without notice | CONN-21 | T-CONN-10 | E-002 |
| A store restored from a backup serves a client that holds later rows, and the client merges two histories | CONN-16 | T-CONN-6 | E-003 |
| A server restart is taken for a resume, and the client's position is accepted without the rows that back it | CONN-15, CONN-16 | T-CONN-5 | E-003 |
| A client cannot tell that the server it reached holds the deployment's key | CONN-3, CONN-9 | T-CONN-4 | E-004 |
| A request outside the socket carries no principal, or a signature with no protection against replay | CONN-13 | T-CONN-7 | E-005 |
| A session that reads slowly is closed, and its pending events are resent as a storm | CONN-18 | T-CONN-11 | E-008 |
| A client written in another language decodes rows with its own reading of the format | CONN-2 | T-CONN-1 | E-009 |
| The description or a refusal tells a caller with no role which spaces a server holds | CONN-4, CONN-11 | T-CONN-12 | E-043 |
| A client connects again without pause or together with all others, for ever after a reason it does not know, or not at all after a lost connection | CONN-27 | T-CONN-18 | |
| A person's unconfirmed actions are lost without notice when a session ends, or a saved change is reported as refused | CONN-27, CONN-28 | T-CONN-18, T-CONN-19 | |
| An event or batch signature signed in an earlier session is replayed on a new connection, or two sessions on one connection share a `session_anchor` or `micro` transport key | CONN-24, CONN-26 | T-CONN-16 | |
| A client names the hash of a plan that it was never sent, and learns from the response whether the server has it | CONN-8 | T-CONN-17 | |

## Tests

- **T-CONN-1. Vectors.** The file of message vectors is decoded and encoded
  again by the Rust and TypeScript decoders, and by the Swift decoder in its
  own repository (CONN-2), with equal bytes. A message with an unknown kind
  and a message with an unknown field at its end are skipped by each, and
  the messages after them are read.
- **T-CONN-2. Features.** A client that requires a feature the server
  lacks is refused with `features` and the name. A client that does not
  list a feature the server requires is refused with `update-required`. A
  client given a description that requires features it does not
  understand, and whose signature it cannot read, reports
  `update-required` naming those features. A client and a server built
  from different commits that share the required features open a
  session. No comparison of a build identifier
  or a version string is reachable on the path that decides, shown by a
  session whose `open` carries an arbitrary name and build.
- **T-CONN-3. Retirement.** With sessions open, the deployment adds a
  required feature. Each session that does not list it receives `closing`
  with `features`, admits no later event, and is refused on a new
  connection. A session that lists it is not affected. An event sent
  after `closing` runs once when the client returns with a build that
  lists the feature.
- **T-CONN-4. Authentication.** A session opens with a signature over the
  nonce, the server's identity, and the authority. An `open` with a nonce
  from another connection, with a signature made for another server's
  identity, with a second use of a nonce, and without a `challenge` is
  each refused with `authentication`. A connection that gets no `open` in the
  allowed time is refused with `unavailable` and a time to wait. So is a late
  further `open`, after which the open session goes on, the same `open` is
  refused with `authentication`, and a new `further` opens a session.
  A client that holds the deployment's identity ends a connection whose
  `welcome` carries a signature by another key. The Rust and the TypeScript implementation
  read one file of `open` envelopes. Each verifies the valid one as the
  same signing key. Each refuses to decode one whose public key has
  another length, and one whose signature field is not the one encoding of
  the structure: a byte short or long, the signature alone, the structure
  without its tag, with another algorithm, with a payload present, or with
  a protected header that names the signer. Each decodes, and refuses to
  verify, one that carries another key, one whose signature covers a
  statement of another purpose, one whose signature covers the statement
  under the purpose `cf-row/open`, one whose signature covers the
  statement without the `Sig_structure`, and one whose signature was made
  in the ML-DSA context of the signer's identifier.
- **T-CONN-5. Reconnection.** The connection is cut with subscriptions
  open and events unsettled, with and without a restart of the server.
  On the new session the client receives the changes since its positions
  or the window again, each event settles once, and the server holds no
  state of the earlier session, counted in its tables. A server that
  answers `unavailable` a few times delays the first session of a page,
  and a later one, and ends neither.
- **T-CONN-6. A changed generation.** A space is restored from a backup
  while a client is connected and holds rows from after the backup. On
  its next session the client discards them, receives the restored rows,
  and sends its unsettled ordinary events once; a sender-only session with no
  subscription (such as `cf call`) queries `outcome` before resending on
  reconnect, settling once across a journaled restore and entering
  `Unknowable` without resending across an operator-forced restore with
  `journal_gap_gen`; and for a reviewed action that
  committed and dispatched an effect after the backup and lost its
  acknowledgment before the restore, `SERVER-49` restores the journaled
  retry record so `outcome` returns `Settled` on the new generation with no
  re-prompt and no second effect (whereas across an operator-forced restore
  with `journal_gap_gen` a missing earlier-generation key enters
  `Unknowable`). A store file replaced by an older
  copy without a raised generation is reported by the client and not
  merged.
- **T-CONN-7. Renewal and the token.** A session renewed before its
  expiry keeps its subscriptions and its sequence. One that is not
  renewed receives `closing` with `expired`. A session's expiry is never
  later than the expiry of a delegation in its chain. A first-screen
  request with a token of an ended session, of another session, in the
  location and not in the header, and with none, is each refused, and a
  refused request returns the same body whatever space it names.
- **T-CONN-8. Plans and cores.** An engine client whose core lacks the
  execution profile of a space's plan is sent no plan of it and receives
  `closing` with `features`. A row client subscribes to the same view and
  receives rows.
- **T-CONN-9. An upgrade under an open tab.** Navigate directly to the
  shell's root, instance, join and embedded routes. Check the returned
  page against a listed build and each file request against its manifest
  (CONN-25). A tab loads part of a build. The deployment is upgraded to
  a new build. The tab loads every remaining file of its own build, each
  with the digest its manifest states. A second host serves the build
  from the manifest with no file from the deployment.
- **T-CONN-10. Unsettled events across a reload.** A client with three
  unsettled events is told `update-required`. After it loads the new
  build, the three events are sent with their identifiers and settle
  once. With storage unavailable, the client shows the three actions and
  does not reload until the person chooses. A client that is told
  `update-required` again after it loaded the newest build stays, reports a
  message, and keeps the events until the person connects again. A client
  whose core refuses a plan with a section it does not know loads the newest
  build once. It stays and reports a message when that build has the same
  core, or when the build cannot read the plan either.
- **T-CONN-11. A slow session.** A session stops reading while a space
  commits past the session's buffer. The session stays open, commits and
  other sessions are not delayed, and when it reads again it receives a
  `first` for each subscription and the outcomes of its own events.
- **T-CONN-12. Nothing about spaces.** The description, the liveness
  check, `challenge`, `welcome`, and every `refused` are compared between
  two deployments that differ only in the spaces they hold: they are
  equal apart from nonces, per-session transport keys and tokens, times,
  and signatures.
- **T-CONN-13. One form.** Start `cf serve` with the documented
  configuration. For each setting in
  [SERVER-42](11-server-host.md#configuration-deployment-and-backup),
  set its environment override to a different value and check that only
  the selected setting changes. Check the served browser files, permitted
  development origins, permitted host origins, manifest reload, authority
  behind a proxy, offered and required features, and creation limits.
  Repeat the feature check after reload. A principal the configuration
  does not name opens a session, is refused `create` where the
  configuration bounds it, redeems an invitation, and reads a space that
  grants `everyone` a role. The
  binary does not start without its signing key. The list of
  configuration keys holds none that names an owner, a member, a space, a
  plan, or a root instance, and no route of the operator's changes a member
  relation, a delegation, a revocation, or a row.

  Where a deployment lets its operator block a client, the operator blocks one
  key while an event of it waits: its session ends with `authority`, the event
  gets no refusal, and a new `open` is refused with `authentication`. Both
  messages are equal, byte for byte, to those for a chain that does not hold.
  Another session on the same connection, which the block does not cover, goes
  on. Another device of the same person is still served, until the operator
  blocks the person. Then a profile and an agent of the person are refused too.
  So is a device that presents the person's `reads-for` delegation and no
  chain. The same device opens a session without that delegation. A service
  that acts for two people keeps its session for the second. After the stated
  time each opens a session again when its program asks, and an event within
  the retry window settles once.

  `cf serve` has no such block, so its tests do not cover this part. The memory
  router, which serves sessions in front of a deployment's servers, has it. The
  router's own tests in the infrastructure repository, in
  `memory-router/tests/crab_router.rs`, `memory-router/tests/clients.rs` and
  `memory-router/src/crab_link.rs`, cover each case but one. A router offers one
  session for each connection, so the case of another session on the same
  connection does not arise there.
- **T-CONN-14. Several sessions on one connection.** On one connection a
  client opens a session as a person and a second as a profile of that
  person. Each gets its own `welcome` and number. A subscription on one is
  sent nothing that only the other's principal may read, an event with the
  second number runs as the profile, and an event with no number runs as the
  person. A further `open` names the signing key of the first by its
  identifier where the same key signs it, and carries no key the first
  presented. A further `open` with a chain that does not verify is refused, and
  both sessions continue. A message with a never-issued number is refused.
  A message on a retired number gets no second reply.
  One session expires and the other still renews. Releasing a session
  also leaves its sibling able to renew. A release after a renewal receives
  its acknowledgment after the renewal reply. Releasing the last session
  allows a fresh handshake on the same connection. A session over the
  configured bound is refused. In two worlds that differ only in whether the
  two sessions share a connection, every frame, row, and outcome sent to any
  other principal is equal bytes.
- **T-CONN-15. Independent Rust client.** Resolve the native client and
  the shared wire protocol on their own. Neither depends directly or
  transitively on the server, executor, compiler or SQLite. The command
  line links source preparation separately.
- **T-CONN-16. Session anchor, key slots, and micro-frame transport keys.**
  Two sessions opened on one connection (CONN-24) receive distinct
  `session_slot` values (`0` and `1`), `session_anchor` digests, and
  `micro_mac_key` secrets, and an event pipelined directly after the
  initial `open` on `session_slot = 0` verifies once `welcome` is sent. A
  third session opened after a reconnect reuses `session_slot = 0` on the
  new connection with a fresh `session_anchor` and `micro_mac_key`: an
  event or batch seal signed under the first session's anchor is refused on
  the second session and on the reconnected session, a `renew` keeps the
  first session's `session_anchor` and `session_slot` valid, and a `micro`
  frame authenticated with another session's `micro_mac_key` is refused.
- **T-CONN-17. Held plans.** An `open` that names the plans of a view gets
  its `first` with their hashes and no plan bytes, and with every other field
  as a session that names none gets it. An `open` that names a hash the view
  does not use gets the same bytes as one that names none. A person without
  access gets the same refusal whether or not the hash is of a plan that the
  server holds. A server that does not offer `held-plans` sends every plan.
- **T-CONN-18. Connecting again.** The connection is cut, an attempt to
  connect fails, and `refused` and `closing` are each sent with every reason
  of CONN-11 and CONN-17 and with one that no version defines, with and
  without a time to wait. The client connects by itself in the cases of
  CONN-27 and in no other, counted over more than its longest wait. No
  attempt that a client makes by itself comes before the stated time, and many
  clients that are ended at
  one moment do not return at one moment. With a time of zero, the waits grow
  to 10 s. They do so also when each session delivers a `first` and then ends,
  and while another session of the client stays open. A session that was open
  for more than 30 s starts them again. During the longest time that a message
  can state, the client makes no attempt by itself, and one at once when its
  person asks. A program without a person that asks without pause is held to the
  same waits, which then grow to a minute. A `closing` with the number 4 is read as `protocol`, and
  another session on the same connection continues.
  After each end, a client with an event that was not sent and one that was
  sent and not answered returns both. After the client has loaded its page
  again, it still has both, or the person was told which they are. Another
  principal who starts the client gets neither. The browser shell, an
  embedded shell and the native client each pass.
- **T-CONN-19. Answers the client does not know.** A `refusal` and a
  `rejected` with a reason that no version defines each end their own request
  as refused, with `unknown` as the reason, and the request is not sent again.
  An outcome of a kind that no version defines, and such an answer to an
  `outcome` query, each leave the event uncertain, and it is not sent again on
  that session. Its prediction is gone, the saved rows show its effect at most
  once, and the person or the program is told. A later event to the same space settles. On the next session
  a client that knows the kind learns the outcome of the first one. One that
  does not still holds it as uncertain, and reports it as `Unknowable` after
  the retry window. After each of these, the
  session serves another request. The three clients of T-CONN-18 each pass.

## Interfaces to other modules

- [Compiler and plan](03-compiler-and-plan.md) states a plan's format and
  execution profile.
- [Store and commit](06-store-and-commit.md) gives a space its generation
  and keeps outcomes for the retry window.
- [Client and rendering](09-client-and-rendering.md) defines the messages
  of an open session and the first screen.
- [Server host](11-server-host.md) defines the transport, the encoding,
  and authentication.
- [Addresses](18-addresses.md) names a deployment by its authority.
- [Invocation and outcomes](20-invocation-and-outcomes.md) depends on the
  retry window `welcome` states.
- [Identity and delegation](22-identity-and-delegation.md) defines the
  chain and the scope `open` carries.
- [Client replica](30-client-replica.md) specifies the store in which an
  engine client keeps what CONN-22 lists.

## Open questions

- **A deployment with several origins.** CONN-12 gives a deployment one
  authority. A deployment that places spaces on servers a client must
  reach directly needs a rule from a space's identifier to an authority
  that says nothing about whether the space exists.
- **The lifetime of a session, of a build, and of the description** are
  configuration with no default.
