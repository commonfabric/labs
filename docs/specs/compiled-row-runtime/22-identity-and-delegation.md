# Identity and delegation

Module 22 of [the runtime](README.md). It specifies what a
principal is, how a device, a profile, an agent, and a service each come to
act, what a delegation states, which principal a delegated session acts as,
and how a delegation ends. Review it with knowledge of the identity
package, of capability delegation, and of the Contextual Flow Control
specification's rule that every operation has one acting principal.

## Scope

[Server host](11-server-host.md#sessions) authenticates a
session by a signature (SERVER-13), fixes its acting principal (SERVER-14),
and says that a session acting for another principal presents a delegation
(SERVER-15). [Labels and policy](08-labels-and-policy.md) takes the acting
principal as given (LABEL-24). Nothing says what a delegation contains,
whether a delegated session acts as the principal that issued it, or how a
lost device stops working. This module says those things.

The [owner’s rulings](08-labels-and-policy.md#ruled-by-the-owner) cover
the acting principal of a device, a profile and an agent. The remaining
questions are in [Rulings needed](#rulings-needed).

## Design

### Principals

- **IDENT-1.** A principal is the identifier of an ML-DSA-65 key, where
  the hybrid identity specification (`docs/specs/hybrid-identity.md`)
  defines the ML-DSA-65 identifier. A signature by a principal is the raw
  3,309-byte ML-DSA-65 signature and nothing else. A statement that has to
  supply its signer's 1,952-byte public key carries the key as a field of
  its own. A record that stands alone holds its signed statement in a
  `COSE_Sign1` of RFC 9052, in the single encoding
  [CONN-8](17-connection-and-compatibility.md#opening-a-session) gives
  one: tagged, with the algorithm alone in its protected header and an
  empty unprotected header. A delegation, a revocation, a release
  statement, an upgrade record, the evidence of a reviewed space verb, and the
  evidence of a gesture each carry their statement as the payload. The
  evidence of a reviewed installation and the genesis of a space leave the
  payload out, as the proof of an `open` and the signature of a `welcome`
  do. The signature covers the `Sig_structure` of the header and the
  payload with no external data. The signer's key is never inside the
  `COSE_Sign1`. Where the record supplies it, the key follows as a byte
  string of its own, and no byte string holds a key followed by its
  signature. A reader accepts each length in its shortest form and in no
  other, so a signed statement has one sequence of bytes and one digest.
  A JSON document that carries a signature (a server's description,
  [CONN-3](17-connection-and-compatibility.md#the-server-description), and the seal of a harness
  export, [RUN-18](28-harness-runs-and-records.md)) holds it as a JSON Web
  Signature of RFC 7515, in the flattened serialization with the payload
  left out: `protected` is `{"alg":"ML-DSA-65"}` in base64url, the `jwk` of
  `header` is the signer's key as a JSON Web Key with the `alg`, `kty` and
  `pub` of RFC 9964 alone, written in that order, and `signature` is the raw signature in
  base64url. The signature covers the JWS Signing Input of that protected
  header and the statement the document gives it, so what is signed names
  the algorithm, and the key stays outside the signed bytes. A reader
  accepts `protected` in that one spelling and base64url without padding,
  and refuses a header or a key that has another member or names another
  algorithm.
  Where a message refers to a key that it does not carry, it names the key
  by its _thumbprint_ (RFC 9679): the SHA-256 digest of the key's
  `COSE_Key` with the key type, the algorithm and the public key alone, as
  RFC 9964 lays them out. A principal's identifier is a different digest of
  the same key and names the principal everywhere else. On an
  authenticated session or in a space's batch log, a _key-indexed session
  signature_ pairs a `session_slot` ([CONN-26](17-connection-and-compatibility.md))
  or `signer_id` ([STORE-86](06-store-and-commit.md)) with the same raw
  signature verified against the bound ML-DSA-65 key
  ([CLIENT-112](09-client-and-rendering.md), D52). A key-indexed session
  signature covers the `Sig_structure` of a `COSE_Sign1` whose detached
  payload is the statement the message gives it, so what is signed names
  the algorithm. A message carries the signature alone, and a space's log
  stores it inside that `COSE_Sign1`. Every signature is made
  under the empty ML-DSA context, where that specification signs in the
  context of the signer's identifier, and a signature made in that context
  is refused outside the stored records named below. The one statement
  this engine signs in that context, with the key ahead
  of the signature, is a request to the pattern index
  ([TOOL-34](27-tool-providers.md)), which this engine makes and never
  verifies. A delegation, a revocation, a release statement and an upgrade
  record in the earlier version of their format hold the statement under
  its earlier purpose, then the signer's key, then a signature made in
  that context. A server reads such a record from its own store, and
  takes one that another server serves or forwards from its store. It
  verifies the record as that version was signed and keeps its bytes, so
  the digest that names the record is unchanged, and it logs once that it
  did so. A server takes none from a client: the delegations of an `open`
  and a statement that a client submits for recording are in the current
  form alone, and a revocation in the current form revokes a delegation in
  either. A client reads a release statement that a server serves in
  either form, and verifies it the same way. Where the engine reads a replay
  record that names its signer by a digest of the key's bytes, it refuses
  the record and logs a warning that says so. The signed
  bytes do not name the signer for the signature's
  sake: the signer is the key the signature verifies with, and its
  identifier is derived from that key. One identity library
  signs and verifies, in TypeScript and in Rust, and each
  implementation reads that specification's vectors. The server, the core's
  hosts, and every client this repository ships verify signatures and
  statements with that library and with no other code. A space's identifier
  is such an identifier too
  ([SPACE-1](21-spaces-and-membership.md#what-a-space-is)).
- **IDENT-23.** The engine accepts no other identifier and no other
  signature. An identifier of an Ed25519 key names no principal and no
  space. A signature of any other form, a bare Ed25519 signature among
  them, and a signature over a message in the namespace the hybrid
  identity specification reserves are refused wherever a signature is
  read: when a session opens, in a genesis, in a delegation, in a
  revocation, in an event, installing `save`, or batch seal, in
  evidence of a gesture, and in a server's description. Every key that the
  engine or a client of it makes is an ML-DSA-65 key: a person's, a
  device's, a space's, a profile's, an agent's, and a deployment's.
  Statements that open an exchange or outlast one (a genesis, a
  delegation, a revocation, and a server's description) carry their
  signer's public key beside the signature, as IDENT-1 lays the two out.
  `open` carries the signing key's public key and its signature as
  separate fields, and names by its thumbprint a key the connection has
  presented
  ([CONN-8](17-connection-and-compatibility.md#opening-a-session)).
  Session events, installing `save` messages, batch seals, and gesture
  evidence carry key-indexed signatures by the session's authenticated
  signing key (IDENT-4, CLIENT-112). No limit on the length of a field or
  a message is below what `open` needs for a chain of four delegations
  ([IDENT-7](#a-delegation)).
- **IDENT-2.** A principal is a person, a profile, an agent, or a service.
  The identifier does not say which, and no check reads the kind. The four
  differ in how they come to act:

  | Kind | Comes to act by |
  | --- | --- |
  | Person | Keys the person holds: a root key, or a service that holds it for them (IDENT-27), and device keys the root key delegates to |
  | Profile | Its person, through the profile's control statement (IDENT-11) |
  | Agent | Its own key, with access a person or a profile delegates to it |
  | Service | Its own key, with roles in member relations or access delegated to it |

- **IDENT-3.** A device is not a principal. No label, no scope partition,
  no member entry, and no integrity names a device's key.
- **IDENT-4.** A session has a _signing key_, which SERVER-13
  authenticates, and a _principal_. With no delegation presented, the
  principal is the signing key's identifier. With a chain of delegations
  presented, the principal is what IDENT-9 and IDENT-13 say. One session
  has one principal for its whole life.

### A delegation

- **IDENT-5.** A _delegation_ is a signed statement with these parts and
  no others:

  | Part | Meaning |
  | --- | --- |
  | Identifier | 16 random bytes |
  | Issuer | The principal whose access is delegated |
  | Delegate | The identifier of the key that receives it |
  | Server | The identity of the one deployment that takes it in a session (IDENT-30). A control statement has no such part |
  | Kind | `represents`, `acts-for`, or `reads-for` (IDENT-24) |
  | Scope | What the delegation covers (IDENT-6) |
  | Not before, expires | The times between which it holds |
  | Signature | By the issuer's key (IDENT-1), alone |
  | Issuer's key | The public key that the issuer's identifier is derived from. The signature does not cover it |

  The statement is a purpose and every part ahead of the signature. The
  purpose is `cf-row/delegation-v3` where the delegation names a server and
  `cf-row/delegation-v2` where it names none. A delegation is a
  `COSE_Sign1` that carries the statement (IDENT-1), and the signature
  covers its `Sig_structure`. A verifier derives an identifier from the
  issuer's key and refuses the delegation where that identifier differs
  from the issuer, then verifies the signature with that key.

  A delegation is stored, recorded, and passed on as that `COSE_Sign1` and
  then its issuer's key. In `open`, on a connection that has the key, it is
  sent without the key
  ([CONN-8](17-connection-and-compatibility.md#opening-a-session)). A
  revocation (IDENT-18) and a release statement
  ([Lifecycle and migration](13-lifecycle-and-migration.md)) end the same
  way, with the signature alone and then the signer's key, under the
  purposes `cf-row/revocation-v2` and `cf-row/follow-v2`.

- **IDENT-6.** A scope has these parts, and each bounds what the
  delegation conveys:

  | Part | Bounds |
  | --- | --- |
  | Spaces | Every space, or a list of space identifiers |
  | Role | The highest role the delegate has in any covered space |
  | Verbs | Every verb, or a list of verbs by lineage and export name |
  | Reads | The most confidential label the delegate is sent, or no bound |
  | Further delegation | Whether the delegate may issue a delegation under this one |

- **IDENT-7.** A _chain_ is a list of delegations in which each one's issuer
  is the delegate of the one before, and the last one's delegate is the
  session's signing key. Every link after the first has a scope that is
  within the scope before it in every part, an expiry no later, and a
  predecessor that permits further delegation. A chain has at most four
  links. A chain that breaks any of these conveys nothing. No statement is
  signed by a key other than its issuer's: a key that represents a principal
  delegates further by issuing a link of its own. A control statement
  (IDENT-11) stands only as the first link of a chain.
- **IDENT-8.** Every delegation expires, except a control statement
  (IDENT-11). The deployment's configuration bounds the lifetime a server
  accepts for each kind. For an `acts-for` delegation the bound is 30 days
  where the configuration states none. The default for the other kinds is
  [not ruled](#open-questions). A statement is tested against the time of the
  event or the read it is used for
  ([SERVER-16](11-server-host.md#sessions)), not against the time the session
  opened.
- **IDENT-30.** Every delegation except a control statement names one
  server, by the identity its deployment signs with
  ([SERVER-13](11-server-host.md#sessions)). A session takes a delegation
  only on that server: every link of a chain, and a `reads-for` delegation,
  names the server the client opened the session on, or is a control
  statement. Where a router carries the session, that server is the one the
  client's proof names, and a proof that names none admits no delegation.
  Any other `open` is refused as an unauthenticated one is, before a home
  space is created for it (CONN-8). A client refuses to present a
  delegation to a server it does not name.

  A person can have a home space on several servers, and none of them knows
  of the others. A revocation (IDENT-18) is recorded at one. Because a
  delegation opens a session on one server, a revocation held for that
  server ends it everywhere, whether or not another home can be reached. A
  delegate cannot use a delegation on a new server either, with or without
  a copy of the person's signed genesis. A device that is to act on two
  servers holds two delegations.

  The server is part of opening a session and of nothing else. A signature
  that a delegate made while its delegation held stays valid after the
  delegation is revoked, for every reader and on every server: a release
  statement is tested at the time its source recorded
  ([FOLLOW-8](25-releases-and-following.md#publishing)), and a reader asks
  neither which server its links name nor whether they were revoked since.
  A revocation stops new signatures from being taken. A delegation that
  expires and names no server is read in such a statement and opens no
  session. The owner ruled this.

```rust
// Shown for illustration only.
struct Delegation {
    id: [u8; 16],
    issuer: PrincipalId,
    delegate: PrincipalId,
    server: Option<DeploymentId>, // None only in a control statement
    kind: Kind, // Represents or ActsFor
    scope: Scope,
    not_before: u64,
    expires: Option<u64>, // None only in a control statement
    issuer_key: PublicKey, // the identifier of which is `issuer`
    signature: Signature, // without the key
}

struct Scope {
    spaces: Covered<SpaceId>,
    role: Role,
    verbs: Covered<(LineageId, ExportName)>,
    reads: Option<LabelBound>,
    further: bool,
}

enum Covered<T> { All, Only(Vec<T>) }
```

### Representing a principal

- **IDENT-9.** A session whose chain holds only `represents` links has, as
  its principal, the issuer of the first link. Everything is decided as
  for a session that principal's own key signed: its role in a space, what
  labels admit, its user-scope partition, the integrity of its writes, and
  every check on the space's owner. The scope of each link still bounds
  the session (IDENT-14).
- **IDENT-10.** A person's device holds a key of its own and a
  `represents` delegation from the person. A client this repository ships
  does not keep a person's root key in storage after the device has its
  delegation. It asks for the root key, from a passkey, a recovery phrase,
  or a key file, when it issues or revokes a delegation, and at no other
  time. The browser shell makes the device's key in the browser's key
  store, which signs with the private key and gives it to no script. It
  issues a 30-day device delegation locally and presents it with the
  device's first `open` (CONN-8). The delegation covers every space and
  verb with the `owner` role, and permits no further delegation. In a
  browser whose key store has no ML-DSA-65, the page stores the key's seed
  and the delegation lasts at most 7 days, also where a service issues it
  (IDENT-27). A seed that a page has stored
  is replaced by a key in the key store, under the same identifier, as
  soon as the browser can hold it. The page stores a device with a held key
  under another storage key than one with a seed, and in the same transaction
  puts a record with an expired link, which belongs to nobody, in the place of
  the one with the seed. A build that knows only seeds then asks the person to
  sign in. Where such a build signs in or out, it replaces or removes that
  record, and the device with the held key is used no more. A saved delegation
  that names no server is discarded, and one for another server is not used:
  the person signs in again. The root key signs
  the delegation and the personal genesis. Only the device opens a
  session, and the browser saves its key after verifying `welcome`. A
  service that holds a person's root key for them (IDENT-27) is not one
  of the person's devices, and a device it links holds no copy of the
  root key.
- **IDENT-11.** A profile is a principal with a _control statement_: a
  `represents` delegation, issued by the profile's key to a person, with no
  server, with every space and verb in scope, the `owner` role, further
  delegation permitted, and no expiry. The profile's key signs it and the
  genesis of the profile's home space
  ([SPACE-1](21-spaces-and-membership.md#what-a-space-is)), which names the
  profile as first owner, and is then discarded. The person, and each device
  that represents the person, opens a session as the profile by presenting
  the control statement at the head of the chain. A control statement has
  this one form. A verifier does not tell a profile from another principal.
  Any principal's statement of this form is a control statement, and
  whoever issues one has given its delegate everything the issuer's key can
  do, until the statement is revoked (IDENT-18). A client this repository
  ships issues one only for a key it then discards, and gives a device a
  delegation that expires (IDENT-10).
- **IDENT-12.** A session is one principal and has no other principal's
  access. A session open as a profile does not read what its person may
  read, and a session open as the person does not read what the profile may
  read. A client that acts as a person and as two of the person's profiles
  holds three sessions, which one connection may carry
  ([CONN-24](17-connection-and-compatibility.md#keeping-a-session)). The
  chain is shown to the server and to nobody else: no row, frame, outcome,
  or record that another principal can read says which person controls a
  profile.
- **IDENT-24.** A person may let a profile read as the person. The person's
  key issues a delegation of the kind `reads-for` to the profile's
  identifier, with a scope whose role is `reader`. The browser shell issues
  this grant for 30 days and limits it to the person's Home space, without
  further delegation or any verbs. A session open as the
  profile presents it in `open`, beside its chain, and the server verifies
  it as a chain of one link whose delegate is the session's principal. On
  that session a read is admitted where the profile may make it, or where
  the person may make it within the scope and the scope's bound on reads. A
  row read the second way keeps its label, which names the person, and what
  a view or a handler derives from it carries that label as any derived
  value does, so no other principal is sent it. A wish from `home`
  ([DATA-91](05-data-model.md)) reads the profile's home space, and where
  that exports nothing under the name, the person's. The delegation conveys
  no role for an event: the session's events run as the profile, with the
  profile's role, and nothing is written as the person. It is revoked as any
  delegation is (IDENT-18), and the server shows it to nobody (IDENT-12). It
  holds in every deployment, with no setting (D37).

### Linking a device through the root key's holder

A person's root key may be made and kept for them by a service, such as a
host that runs the person's own instance. The person then has no root key
to enter on a device, and IDENT-10 alone would let them link none.

- **IDENT-27.** A service that holds a person's root key links a device by
  issuing a `represents` delegation to a key the device made, with the
  scope the browser shell gives a device (IDENT-10): every space and verb,
  the `owner` role, and no further delegation. The delegation names the
  server that holds the person's home space (IDENT-30). The service signs
  the delegation with the root key and records it in the person's home space
  in a session the root key opens, as IDENT-19 has a client record what it
  issues. It records every delegation it issues, renewals included, so the
  person's list of delegations shows each linked device. The service uses
  the root key for nothing else that this module describes: it issues,
  records and revokes device delegations, and acts as the person in no
  other way on its own account. The device asks with a request that its
  own key signs over the request itself, naming the service, and that
  holds for minutes at most; renewals are asked for the same way. A
  request whose signature does not verify is refused before anything else
  is judged and spends nothing, so a delegation goes only to a key whose
  holder asked for it, and a copied request is good for nothing later. The
  first request from a device carries a one-time code that the service
  made for the person and that reached them by another route, and the
  identifier of the principal the device expects. A code is drawn at
  random from at least 2^50 values. It holds until a time the service
  sets, which the deployment's configuration bounds, and a new code for
  the person ends the one before. A code links one device: the first
  request it admits spends it, and it admits no other. A service that
  others than the person's own devices can reach limits how many requests
  carrying a code it judges, counting every one it refuses, so that a code
  is not found by guessing within its lifetime. Once the code matches, a
  request whose expected principal is not the root key's is refused before
  anything is issued or spent, so a device given a code meant for another
  person, or for another service, learns that and loses nothing. A code
  that matches nothing is refused the same way whatever else the request
  holds. The code is the only thing that tells the person's device from
  another, and whoever presents it first is linked, so the person's list
  of delegations is how they check that a linked device is theirs. The
  device keeps a delegation only after checking that the delegate is its
  own key, that the issuer is the principal it expected, and that the
  signature verifies.
- **IDENT-28.** A linked device renews its delegation with neither the
  person nor the root key. While the device is linked, a request its key
  signs gets a new delegation from the service, of the same kind and
  scope, for the same server and to the same key, with an expiry within
  the deployment's bound (IDENT-8). The device asks before its delegation
  expires, and may ask after while its link holds. A link lapses when its
  device has not renewed for a period that the deployment's configuration
  bounds, as it bounds a delegation's lifetime, and the service then
  removes the device (IDENT-29). A device that keeps renewing stays linked
  until it is removed: removal, not expiry, is what stops a device that
  someone else holds and uses.
- **IDENT-29.** Removing a device ends its link. The person removes a
  device at the service, or the device removes itself. To remove a
  device, the service records a revocation of the device's key
  (IDENT-18) and refuses every later request that key signs, so the
  device's sessions under each of its delegations end at their next use
  (IDENT-20) and it cannot renew. A device is linked again only by a new
  code and under a key it makes anew. A client this repository ships
  stops a device by revoking its key, not one delegation. A revocation of
  one of a linked device's delegations by its identifier ends that
  delegation alone; the service, finding it in the person's home when the
  device next asks, removes the device. A service that does not hold the
  person's home space reads revocations as IDENT-21 says.

  RULING-PENDING(IDENT-27) A service that is not the person holds the
  person's root key, and its signature counts as the person's: once on a
  one-time code, and then each time the linked device asks, with nobody
  present, until the device is removed or its link lapses. It uses the
  key for device delegations alone. Whether the
  specification admits that custody is owner question Q28.

### Acting for a principal

- **IDENT-13.** A session whose chain holds an `acts-for` link has the
  chain's first issuer as its principal, as a session of `represents` links
  has. It is that principal in
  [LABEL-24](08-labels-and-policy.md#the-acting-principal-and-evidence): its
  events run with the issuer as the acting principal, and a row it creates
  can represent the issuer. Four things set it apart from a session that
  represents the issuer: its access is narrowed by each link (IDENT-14), it
  carries no evidence of a gesture (IDENT-15), each of its events records
  the delegate (IDENT-16), and what it writes does not carry the issuer's
  authorship
  ([LABEL-112](08-labels-and-policy.md#the-acting-principal-and-evidence)).
  An agent that is the acting principal of its own events, with integrity of
  its own, is not provided, and is an open question of this module.
- **IDENT-14.** The access of a session with a chain is the access of the
  chain's first issuer, narrowed by every link:

  1. Its role in a space is the lesser of the first issuer's role and each
     link's role, and it has no role in a space a link does not cover.
  2. A read is admitted when the first issuer may make it and the label
     of what is read is within each link's bound on reads.
  3. An event is admitted when its verb is covered by each link. An event that
     a rule sends because of an admitted event needs no verb in the scope of a
     link: the pattern decides what the admitted verb leads to. The same holds
     for an event that a rule sends because the session read a view (VIEW-90).
     Points 1 and 2 apply to both. If a handler sends an event to a verb of
     another instance, each link covers that verb as well.
  4. Its user-scope partition is the first issuer's.

  An entry for the delegate in a member relation adds nothing to such a
  session. A principal that should have access of its own opens a session
  with no chain.
- **IDENT-15.** A session with an `acts-for` link carries no evidence of a
  person's gesture. The server refuses an event from it that carries
  evidence, with class `evidence`. It therefore takes no reviewed action:
  it can neither grant nor revoke a role
  ([SPACE-18](21-spaces-and-membership.md#the-space-instance)), issues no
  invitation that a gesture must review
  ([SHARE-5](23-sharing-and-invitations.md#an-invitation)), deletes no
  space. It may deliver a delegation or revocation that the issuer signed,
  or a release that the publisher signed
  ([FOLLOW-4](25-releases-and-following.md#publishing)). It cannot sign
  those statements on their behalf. Within its scope it may take other
  actions, which with the `owner` role includes a
  save ([LIFE-59](13-lifecycle-and-migration.md)) and a follow
  ([FOLLOW-10](25-releases-and-following.md#following)).
- **IDENT-16.** Every event of a session with an `acts-for` link records,
  with the event, the delegate of the last such link and the identifier of
  each delegation in the chain. The record is readable where the event's
  record is, and no policy of a pattern reads it. A label shows the
  difference in one place: a value the delegate wrote lacks the issuer's
  `AuthoredBy`, and holds `AuthoredFor` on fields that declare authorship
  (LABEL-112).
- **IDENT-17.** A session may narrow itself. When it opens, a client may
  state a scope for the session
  ([CONN-8](17-connection-and-compatibility.md#opening-a-session)), and
  the server applies it as IDENT-14 applies a link. A session that
  states a bound on reads is sent nothing above it, and a session whose
  stated scope the server cannot apply is refused when it opens. What a
  space governs because it has no label (D38) is within the bound only
  where the space's readers are: where everyone may read the space, or
  the bound names one of its readers or the session's own principal.
  This covers rows, interfaces, the space's own views and outcomes, and
  on a page also each instance and each space that the page shows or
  reads. A value above the bound is treated as one that the viewer may
  not read: it withholds only itself, and a row whose existence is above
  the bound is left out. What the session reads through a `reads-for`
  delegation has the bound of that delegation instead (IDENT-24). An
  event is accepted below that, and its outcome is then `Undisclosed`
  (CALL-16). Such an event names its target instance although the
  session was not sent it, provided the instance's existence label is
  within the bound. An instance above the bound gets the answer a
  missing one gets. The event reads its own instance and what the
  space's main page offers with the access of its person, and any other
  instance only within the bound. The verbs of the space instance need a
  bound that names the session's own principal, except those for requests
  ([EFFECT-85](10-effects-and-agents.md)).
  Every row or instance the event passes still has to have been sent to
  the session (CLIENT-18).
- **IDENT-26.** When an `acts-for` session states a bound on reads in
  `open`, every argument of every event it submits carries at least that
  confidentiality, including nested values and captured session inputs.
  The server joins the bound with the event's own requirements, records
  the argument labels for replay, and refuses a destination that cannot
  accept them. A session that states no read bound gets no automatic
  floor. This is a proposal under
  [Rulings needed](08-labels-and-policy.md#rulings-needed).

  RULING-PENDING(IDENT-26) A nonpublic floor can flow to a private
  non-root instance or name only when the issuer can absorb it in the
  target space. Creation joins the floor into existence and input labels
  and preserves the delegate (LIFE-84). A private name occupies only its
  issuer's namespace. Listing, resolution, description and subscription
  check visibility. Rebinding or removing an instance and releasing a name
  require the floor to flow to the existing object's existence label.
  Rebinding also raises the new input label. Private branch creation and
  discard follow the same issuer check. Shared metadata stays closed.

### Ending a delegation

- **IDENT-18.** A _revocation_ names a delegation's identifier, or a
  delegate's key to end every delegation to it. It is recorded by the verb
  `revoke-delegation` of the space instance of the issuer's home space,
  from a session whose principal is the issuer. The issuer may sign it
  for a device or agent to deliver (IDENT-15). A device may sign it with a
  representing chain that has no `acts-for` link. Where the issuer has a
  home space on the server that the delegation names, it is recorded there.
  Revocations are part of the monotone plane of that space
  ([LABEL-51](08-labels-and-policy.md#grants-and-revocation)). A revoked
  delegation never holds again. A revocation that names a key ends every
  delegation from the issuer to that key, those issued after the revocation
  included.
- **IDENT-19.** A delegation is valid without being recorded anywhere.
  The space instance of a home space has a verb `record-delegation` and a
  view `delegations`, readable by the person, and a client this repository
  ships records each delegation it issues, so a person can list devices
  and agents and revoke one. The verb answers `rejected` with class `guard`
  if the home already records a delegation with that identifier, and leaves no
  record ([CALL-14](20-invocation-and-outcomes.md)). A client that lost the
  answer to this verb looks for the delegation in the view before it sends it
  again.
- **IDENT-20.** The server checks a chain when a session opens and at each
  use of what it conveys (SERVER-15): when an event is admitted, when it
  commits, and when a read or a subscription is evaluated. The evaluation of
  a view can take long. A revocation does not wait for one of another space, so
  the server checks the chain again after it and before it sends the result. In
  the issuer's home space a revocation waits for its turn as every event does,
  and in all spaces for the evaluation of a page that the space's queue delivers.
  A use after the expiry, or after a revocation the server holds, is refused. A
  host that takes over the files of a home space holds the revocations recorded
  in them from then on, without a restart. A session whose chain no longer
  holds receives `closing`
  ([CONN-17](17-connection-and-compatibility.md#ending-a-session)) with
  the reason `authority`, and its events in the queue are refused with
  class `session` and the case `ended`. Work that a committed event left waiting,
  such as a run of an agent, belongs to the person and needs no session. If
  the event came from a person's own device, the work starts later with the
  access that the person has then, also if the device was removed or its link
  has expired in between. If it came from a delegate, the work also starts after
  the session has ended, with the access that the person has then and within the
  limits that the chain had (VIEW-90). It is refused once an `acts-for` link of
  that chain has expired or was revoked, with class `session` and the case
  `ended`. While the server cannot tell whether one was revoked, the work waits.
  The server looks again after 30 seconds, then after 1, 2 and 4 minutes, and
  then every 10 minutes. When the space of a person who delegated comes to the
  server, it looks at once and starts again with the short pauses. A lookup
  opens no space that waits and evaluates no rule.

  A home space that is fenced ([SERVER-36](11-server-host.md#faults))
  stores nothing, so the server that holds all its revocations goes on
  checking against them, and a session under the person's delegation keeps
  its other spaces.
  If a revocation failed and its outcome is not known, or the server has
  not yet read the revocations of that home since it started, it reads them
  from the home's files. Until it can read them, every chain from that
  issuer counts as not holding. A revocation that is sent to a fenced home
  holds on this host at once, also after a restart. The client gets `busy`
  and repeats it until the home has stored it. Another host learns of it
  only from the home's files.
- **IDENT-21.** A server that does not hold the issuer's home space reads
  its revocations through a mirror under a lease
  ([XSPACE-17](12-across-spaces-and-servers.md)). A revocation takes
  effect on such a server within the lease. A server that cannot renew
  the lease treats every chain from that issuer as not holding.
- **IDENT-22.** A client gives another program access only by a delegation
  to a key that program made. It passes no private key to a page it
  embeds, to a host that embeds it, or to a process it starts. A program
  that receives messages from a client's worker acts through the requests
  that worker accepts and holds no session of its own unless it has a
  delegation.

- **IDENT-25.** A follow
  ([FOLLOW-9](25-releases-and-following.md#following)) is not a delegation
  of IDENT-5 and stands in no chain. It gives no key a session, and no
  session a principal, a role, or a read. What it has in common with an
  `acts-for` link is the rule of IDENT-13: an upgrade it admits runs as
  the principal whose authority is used, which is the follow's issuer,
  and the event's record names who chose what was done, which is the
  publisher. It differs in that the event writes nothing with the
  issuer's integrity
  ([FOLLOW-28](25-releases-and-following.md#which-principal-an-upgrade-under-a-follow-acts-as)),
  so the open question of an agent that acts as itself does not arise for
  it. A release statement is signed as a session's key signs evidence
  (IDENT-9): by the signing key, with a chain of `represents` links whose
  first issuer is the publisher. A session with an `acts-for` link
  may deliver that statement and record a follow where its scope holds
  the corresponding verb and role (FOLLOW-4, FOLLOW-10).

### Which principal acts

The table states, for each way of acting, what this module proposes and
the alternative it did not take.

| Question | Device (`represents` from a person) | Profile (control statement) | Agent or service (`acts-for`) |
| --- | --- | --- | --- |
| Session's principal | The person | The profile | The issuer |
| Acting principal of its events | The person | The profile | The issuer |
| Role in a space | The person's | The profile's | The issuer's, within the scope |
| Reads decided for | The person | The profile | The issuer, within the scope |
| User-scope partition | The person's | The profile's | The issuer's |
| Integrity of a write | The person's | The profile's | `AuthoredFor` names the issuer and delegate on fields that declare authorship |
| Counts as the space's owner | Where the person is | Where the profile is | Where the issuer is and the scope's role is `owner` |
| Evidence of a gesture | The person's | The profile's | Never |
| Signing key appears in | The server's record of the session | The server's record of the session | The event's record |

A device inherits the person's identity because a device is the person's
own instrument, and a label that named the device would make data
unreadable when a phone is replaced. An agent does not, because a person
did not write what an agent writes, and a policy that asks for a person's
authorship has to be able to tell. The alternative for an agent is that
its writes carry the issuer's authorship as well, bounded by the scope.
That would let an agent take any action a policy reserves for the person
unless every scope excluded it, so it is not proposed. The alternative for
a profile is that a profile's session acts as the person, as the store
records it now. That would name the person in every label and row of a
social space, and a profile exists so that it does not.

## Failure modes this design rules out

| Failure | Prevented by | Found by | Evidence |
| --- | --- | --- | --- |
| Every device holds a copy of the person's root key, so a lost device cannot be stopped without replacing the identity | IDENT-10, IDENT-18 | T-IDENT-3, T-IDENT-6 | E-061 |
| An agent or a harness holds the person's key, and its events cannot be told from the person's | IDENT-13, IDENT-16 | T-IDENT-4 | E-064 |
| An agent that acts for an owner takes an action that needs the owner's review | IDENT-15 | T-IDENT-5 | E-064 |
| A delegation has no expiry and no revocation, so it holds as long as the key exists | IDENT-8, IDENT-18 | T-IDENT-6 | E-062 |
| A delegation is checked when a session opens and never again, so a revoked device works until it disconnects | IDENT-20 | T-IDENT-6 | E-062 |
| A link widens the scope it was given | IDENT-7 | T-IDENT-2 | E-062 |
| A session open as a profile acts as the person, and members of a social space learn which person a profile belongs to | IDENT-9, IDENT-12 | T-IDENT-7 | E-063 |
| A page or a host attached to a client's worker has the person's whole access | IDENT-22 | T-IDENT-9 | E-066 |
| A harness cannot bound what a model is shown, because the bound is checked only in the client | IDENT-17 | T-IDENT-8 | E-064 |
| A server that cannot reach the issuer's home goes on accepting a revoked delegation | IDENT-21 | T-IDENT-10 | E-062 |
| A person has homes on two servers, and a device revoked at one is still accepted at the other, or opens a home on a third with a saved genesis | IDENT-30 | T-IDENT-18 | E-062 |
| Two implementations verify a statement differently | IDENT-1 | T-IDENT-1 | E-065 |
| The engine accepts a signature by a key of the earlier kind, so whoever can forge one acts as any principal that ever had such a key | IDENT-23 | T-IDENT-13 | E-065 |
| A person whose root key a host keeps can link no device, or each device is given a copy of the root key | IDENT-27, IDENT-28 | T-IDENT-17 | |
| A code meant for one host, or a stolen code, links a device as another principal, or links a second device | IDENT-27 | T-IDENT-17 | |
| A removed device, or one with a revoked delegation, renews its delegation from the host that linked it, or keeps acting under another of its delegations | IDENT-29 | T-IDENT-17 | |
| A lost device that nobody uses acts as the person for as long as its key exists | IDENT-28 | T-IDENT-17 | |
| A code that was never used links whoever finds it, long after it was made | IDENT-27 | T-IDENT-17 | |

## Tests

- **T-IDENT-1. Vectors.** The vectors of the hybrid identity
  specification, and a file of delegations, chains, control statements,
  and revocations, each with the result a verifier returns, are verified
  by the Rust library and by the TypeScript library with equal results.
  Every refused vector differs from an accepted one in one part. Among the
  refused are a delegation and a revocation that another key than the
  issuer's signed, a delegation whose signature covers the same parts
  under another purpose, and one signed in the ML-DSA context of the
  issuer's identifier. Of that specification's signatures, each library
  accepts the one made under the empty context and refuses the one made
  in the context of the signer's identifier.
- **T-IDENT-2. Chains.** A chain is refused when a link has a wider list
  of spaces, a higher role, a verb its predecessor lacks, a looser bound
  on reads, a later expiry, a predecessor that forbids further delegation,
  an issuer that is not its predecessor's delegate, a last delegate that
  is not the signing key, or a fifth link. Each case gets the refusal an
  unauthenticated session gets.
- **T-IDENT-3. A device is the person.** One sequence of subscriptions and
  events is run from a session the person's root key signed and from a
  session a device key signed with a `represents` delegation. Rows,
  labels, user-scope rows, outcomes, and frames are equal bytes, and no
  stored application row or label contains the device key's identifier.
  The creator's administration view records the signer under LIFE-84.
- **T-IDENT-4. An agent's session.** A session acts for a person under a
  scope of one space and the `writer` role, opened with the agent's own key.
  It reads what the person may read in that space, reads the person's
  user-scope rows, and gets the refusal of a missing space for a second
  space the person is a member of. Its write to a field that declares the
  person's authorship commits without that authorship, its write to a field
  that requires that authorship is refused, and the event's record holds the
  agent's principal and the delegation's identifier. The same writes from the
  person's device commit with the person's authorship and record neither. With
  a bound on reads, a row above the bound is absent from its frames in two
  worlds that differ only in that row. A member entry for the agent's own
  principal changes none of these results.
- **T-IDENT-5. No reviewed action.** A session with an `acts-for` link and
  the widest scope sends an event with evidence copied from the person's
  session, a `grant`, a `delete`, and an invitation
  that needs review: each is refused. The same session saves a pattern in
  a space where its issuer is an owner, and the save commits.
- **T-IDENT-6. Ending.** A device session holds a subscription and has an
  event in the queue. The person revokes the delegation: the session
  receives `closing` with the reason `authority`, the event is refused,
  and a new session with the same chain is refused, before and after a
  restart of the server and after a restore of a backup taken before the
  revocation. An idle agent's session under an `acts-for` delegation of 30
  days, which a server accepts by default, ends in the same way, and a new
  one is refused before and after a restart. A longer delegation is refused.
  The home space moves to another host, which records a revocation, and back
  to the first. If the first host kept running, the agent's idle session
  there ends. A new session is refused, also if the first host was stopped
  when the home space returned.
  A delegation that expires while its session is open stops at the first use
  after the expiry, by the event's time. A revocation is recorded and
  answered while the server evaluates a view of another space for the session,
  both when the view opens and when it scrolls. The session gets a refusal and no
  row, also not after a later change, and it opens no view again.

  The person's home is then fenced. A session of a device opens, and one of
  a revoked device is refused. A revocation whose commit ended in a fault,
  and one that was sent while the home was fenced, each hold at once.
  Both a device and an agent can deliver a revocation the person signed.
  A server that has not read the home's revocations and cannot read its files
  refuses every session under a delegation of that person.
- **T-IDENT-7. A profile.** A person opens a session as a profile through
  a device. The profile's rows are written and read, and the person's
  user-scope rows and home space are not readable from that session. In
  two worlds that differ only in which person controls the profile, every
  frame, row, and outcome sent to any other member is equal bytes.
- **T-IDENT-8. A session narrows itself.** A session opened with a stated
  scope of read only sends an event and is refused. One with a bound on
  reads receives nothing above the bound. One that states a scope with a
  part the server does not know is refused when it opens.
- **T-IDENT-9. No key leaves a client.** In the shell, a page embedded by
  a pattern and a host that embeds the shell each send every message
  their channel accepts: none returns key material, and none sends an
  event with the person's evidence that the person did not make. The
  shell's storage holds no root key after a device is linked.
- **T-IDENT-10. Across servers.** The issuer's home space is on a second
  server. A revocation there stops a session on the first server within
  the lease. With the second server unreachable past the lease, a new
  session with a chain from that issuer is refused, and a session with no
  chain is not affected.
- **T-IDENT-11. A profile.** A control statement opens a session as the
  profile for the person it names and for a device that represents that
  person. A statement with an expiry, with a scope narrower than every space
  and verb, with a role below `owner`, with an issuer that is not the
  profile, or in the root form of the runtime this engine replaces is
  refused. A chain with a control statement after its first link is refused.
- **T-IDENT-13. One kind of key.** For a session's opening, a genesis, a
  delegation, a revocation, evidence of a gesture, and a server's
  description: a signature by an ML-DSA-65 principal is accepted, and a
  proof as long as a bare Ed25519 signature, a signature followed by 64 more
  bytes, and an ML-DSA-65 signature made in the ML-DSA context of an
  identifier are each refused. Wherever an identifier is text (an address,
  the configuration, `open`, a delegation), the identifier of an Ed25519 key
  is refused, and a genesis whose signing key does not hash to the space's
  identifier is refused. A search of the engine's sources finds no Ed25519
  verification.
- **T-IDENT-14. Reading for a profile.** A person issues a `reads-for`
  delegation to a profile over the person's home space. On a session open as
  the profile that presents it, a view reads a row labeled for the person, a
  wish from `home` that the profile's home space does not export reads the
  person's, and a handler that reads such a row writes a row that no other
  member is sent. In two worlds that differ only in the value of the
  person's row, every frame, row, and outcome sent to any other member is
  equal bytes. An event from that session to a verb of the person's home
  space is refused. After the person revokes the delegation, the next such
  read is refused. An `open` that presents a `reads-for` delegation whose
  delegate is another principal than the session's is refused, and so is one
  that no key of the person signed.
- **T-IDENT-15. A follow is no delegation.** A follow is presented in
  `open` as a link of a chain, and as a `reads-for` delegation: each is
  refused. The publisher's own key opens a session and names the
  following space: it has no role there. A session with an `acts-for`
  link and the `owner` role in scope publishes a statement signed by
  the publisher. Its own signature fails. Its `follow` and `save` commit.
- **T-IDENT-12. Races.** A revocation and an event from the revoked
  session are admitted to one batch in each order: the event commits only
  when it precedes the revocation in the batch, and the outcome is the
  same after a redelivery.
- **T-IDENT-16. An agent's write bound.** Require `acts-for-write-bound`
  on open and check the offer in the challenge and welcome. With a
  private read bound, a write of the argument to a public field fails
  and a write to a field that admits the bound succeeds with that label.
  Omit the bound and repeat the public write successfully.
- **T-IDENT-17. Linking through the root key's holder.** Run by a
  product that holds a person's root key, against this engine's server. A
  service holds a person's root key and has made a code. A request signed
  by a device's key, with the code and the person's identifier, gets a
  `represents` delegation to that key, issued by the person and recorded
  in the person's home, and a session from the key with it opens as the
  person. The same code is refused a second time, from that key and from
  another, a code ended by a newer one is refused, and a request whose
  signature does not verify spends nothing. A request with the code and
  another principal's identifier is refused, and the code then still
  links a device. A request with a wrong code is refused with the same
  answer whichever identifier it holds, a code past its lifetime is
  refused, and a service others can reach stops judging codes once it has
  refused its limit of them. A request the linked key signs
  gets a new delegation, with the same scope and a later expiry, which
  the person's list of delegations shows, after the first has expired as
  well as before, and the same request from a key that was never linked
  is refused. A device that has not renewed for longer than its link's
  period, and then asks, is refused, and its sessions end. After the
  person revokes one of the device's delegations by its identifier, the
  device's next request is refused, and then a session under another of
  its delegations ends. After the device
  removes itself, and after the person removes it at the service, a
  request its key signs is refused, a session with its earlier
  delegation is refused, and a delegation issued to that key after the
  removal is refused when it opens a session.
- **T-IDENT-18. One server for each delegation.** A person has a home space
  on two servers and a delegation to one device key for each. Each server
  refuses the delegation for the other, before and after a revocation, with
  the other server stopped, and in a chain, a `reads-for` grant and a link
  that a delegate issued. A device with a revoked delegation and a copy of
  the person's signed genesis opens no session on a server that holds no
  home for the person, and no home is created there. A control statement
  opens a session on either server. A release statement that a device signed
  verifies for a reader of either server after the device is revoked.

## Interfaces to other modules

- [Labels and policy](08-labels-and-policy.md) takes the session's
  principal as the acting principal and evaluates labels for it.
- [Effects and agents](10-effects-and-agents.md) runs an agent's requests.
  A background worker for a person opens its session under IDENT-13.
- [Server host](11-server-host.md) authenticates the signing key and
  checks the chain at each use.
- [Across spaces and servers](12-across-spaces-and-servers.md) carries
  revocations to a server that does not hold the issuer's home space.
- [Connection and compatibility](17-connection-and-compatibility.md)
  carries the chain and a stated scope when a session opens.
- [Spaces and membership](21-spaces-and-membership.md) gives a principal
  its role and refuses reviewed changes from a session that acts for
  another.
- [Lifecycle and migration](13-lifecycle-and-migration.md#the-transition)
  carries no principal into this engine, so every person starts with a new
  identity.
- [Releases and following](25-releases-and-following.md) runs an upgrade
  as the owner who recorded a follow, under IDENT-25.

## Rulings needed

The Contextual Flow Control specification requires one authenticated
acting principal per operation and defines no delegation between
principals. [Module 08](08-labels-and-policy.md#rulings-needed) records
the rulings and the remaining questions.

| Item | Proposed here | Alternatives |
| --- | --- | --- |
| The access of an agent's session | IDENT-14: the issuer's, narrowed | The agent's own entries only. A grant per job and no standing access |
| When a revocation takes effect | IDENT-20: at the next use. IDENT-21: within the lease on another server | At acknowledgment by every server |
| A session's stated bound on reads | IDENT-17: enforced by the server | A client-side filter |
| A service that holds a person's root key signs as the person | IDENT-27 to IDENT-29: a one-time code, the expected principal checked before the code is spent, a request signed by the key that receives the delegation, renewal on that key's signed request with nobody present, a link that lapses within a configured bound when the device is not used, and removal by revoking the key (pending Q28) | Only the person's own client issues a device's delegation, with the root key entered at that moment (IDENT-10), so a person whose host keeps the root key links no device. The service renews only with the person's gesture. The service renews only before the delegation expires, so a device not used within the deployment's bound is linked again by a new code |

## Open questions

- **Revoking a control statement on several servers.** A control statement
  names no server, because the key that would sign another is discarded.
  A person who revokes one at a profile's home on one server has not
  revoked it at the profile's home on another. It has to be revoked at each,
  and a statement that is to hold on every server needs a revocation that
  every server learns of.
- **A device that signs a read from another server.** A viewer can sign a
  request that one server, the consumer, sends to another, the source
  ([XSPACE-17](12-across-spaces-and-servers.md#messages-between-servers)).
  The source takes the viewer's own signature and no chain, so a device
  with a delegation cannot sign one. IDENT-30 does not decide what a chain
  there would have to name. The proposal is that each link names the
  consumer that the request names, where the device has its session. The
  source then has to learn of a revocation, or bound its exposure by a
  short expiry and by the consumer dropping the requests it holds. The rule
  that an earlier signature stays valid after a revocation serves release
  statements, and a live read needs a rule of its own.
- **A server restored from an old copy of its disk.** Recovery keeps
  revocations ([SERVER-48](11-server-host.md)). A whole disk put back to an
  earlier state loses those recorded since, and the server that a
  delegation names then takes it until it expires.
- **Replacing a root key.** A person whose root key is lost or exposed
  needs a new key under the same identifier, or a new identifier that
  every member relation accepts in place of the old. The identity library
  decides the form. Until it does, a person's identifier is one key.
- **An agent as its own acting principal.** IDENT-13 runs an agent's
  events as the principal it acts for. A field can require that the person
  wrote it (LABEL-112). A session whose acting principal is the agent, and
  whose writes carry the agent's own integrity, is not provided. It needs a
  ruling on an acting principal that reads with another principal's access.
- **A finer scope for reading as a person.** The scope of a `reads-for`
  delegation has the parts of IDENT-6: spaces and a bound on reads. A
  person with several profiles may want one of them to read a part of
  what the person reads that those parts cannot state, such as one
  facet of the person. A part added to a scope for that narrows what
  IDENT-24 admits and changes nothing else in it.
- **A later key for a principal.** The hybrid identity specification
  leaves unspecified the statement by which a principal hands its
  authority to a later ML-DSA-65 key. Replacing a root key waits for
  it.
- **What an agent may be given.** IDENT-14 lets a person delegate
  standing access. Whether an agent should instead hold access only for
  the length of one request is a rule of
  [Effects and agents](10-effects-and-agents.md#open-questions) and of the
  specification.
- **The lifetime a server accepts** for a `represents` or a `reads-for`
  delegation is configuration, and its default is not ruled (Q18). The
  default for an `acts-for` delegation is 30 days (IDENT-8).
