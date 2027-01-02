# Spaces and membership

Module 21 of [the runtime](README.md). It specifies how a space
comes to exist, who its members are, what each role admits, what "the owner"
means in every other module, how membership changes, and how a space ends.
Review it with knowledge of access control, of the products that create
spaces for people, and of the Contextual Flow Control specification's rules
on spaces.

## Scope

[Server host](11-server-host.md) keeps a directory of the spaces a server
holds. [Labels and policy](08-labels-and-policy.md#grants-and-revocation) puts
the access-control list in the monotone plane. [Lifecycle and
migration](13-lifecycle-and-migration.md) admits a save from "the space's
owner". None of them says how a space is created, how its first owner is
named, how a second member is added, or what happens when an owner leaves.
This module says those things. Invitations, which add a member who is not
yet known, are in [Sharing and invitations](23-sharing-and-invitations.md).
What a principal is, and how one principal acts for another, is in
[Identity and delegation](22-identity-and-delegation.md).

This module adds one message, `create`, and no other. Every other act it
specifies is an event sent to a verb, with the outcomes, the retries, and
the retrieval of [Invocation and outcomes](20-invocation-and-outcomes.md).

## Design

### What a space is

- **SPACE-1.** A space's identifier is the identifier of a key, in the
  formats of [IDENT-1](22-identity-and-delegation.md#principals) (1,952
  bytes for an ML-DSA-65 key). Its compact 32-byte _space digest_
  `space_digest = SHA256("cf-space-id-v2\0" || space_id)` binds session
  interaction signatures ([CLIENT-112](09-client-and-rendering.md)) and
  compact `micro` and `seal` routing ([SERVER-8](11-server-host.md)) to that
  full identifier; the server directory indexes `space_digest` alongside the
  full identifier when the directory entry is created (SPACE-6) and loaded at
  startup. A _home space_ is the space whose identifier is a person's
  principal identifier. Every other space has a key made for it. That key
  signs the space's genesis and is then discarded, and no message is accepted
  afterwards because that key signed it.
- **SPACE-2.** The _genesis_ of a space is a signed statement with these
  parts and no others:

  | Part | Meaning |
  | --- | --- |
  | Space | The space's identifier |
  | First owner | The principal that holds the `owner` role when the space starts |
  | Root | The lineage of the pattern whose instance the space opens to, or none |
  | Created | The time the client made the statement |
  | Space key | The public key that names the space: the space's identifier is derived from it. The signature does not cover it |
  | Signature | A `COSE_Sign1` with a detached payload, as the proof of an `open` is ([CONN-8](17-connection-and-compatibility.md#opening-a-session)). The payload is the purpose `cf-space-genesis/v2` and the parts above the key, and that key signs it |

  In a home space the first owner is the person the space is named for.
  The root is fixed for the life of the space. The plan that runs for it
  changes only as [Lifecycle and migration](13-lifecycle-and-migration.md)
  upgrades a lineage.
- **SPACE-3.** A space carries no kind beside its root. A client that has
  to decide which product draws a space reads the root lineage from the
  `space` view (SPACE-16), and a lineage cannot be claimed by a space that
  does not run a plan of it.
- **SPACE-4.** A client can send `create`. A handler can call
  `createSpace(root)` with a linked pattern that needs no arguments. The
  runtime signs a genesis with a fresh key, discards the key and returns a
  reference to the root. The event's principal is the only first owner.
  Creation gives nobody else access and needs no reviewed press. Its
  write ceiling admits a decision private to the first owner. The root
  and the reference carry the label of the decision. Storing the
  reference requires the usual check at the destination of the write.

  In the commit of the handler's writes the signed `create` is the first
  outgoing call to that space. Delivery installs the root's executable
  and its imports without the calling pattern's source files. It makes the
  root at the returned address with its declared defaults. The directory
  publishes the space only once the root is ready. Later calls wait for
  that publication. Retrying uses the recorded genesis and root address
  (SPACE-7).

  Opening, resolving, subscribing to, or sending an event to an
  identifier that no space has creates nothing and returns the refusal of
  [DATA-61](05-data-model.md#references). A server's configuration lists no
  space into existence: the setup tool
  ([LIFE-49](13-lifecycle-and-migration.md#tools)) sends `create` like any
  client.
- **SPACE-5.** A client sends `create` on a session open with the server
  and names no space
  ([CONN-12](17-connection-and-compatibility.md#opening-a-session)). It
  carries the genesis. For a handler the recorded call carries the genesis
  and the authority of the caller. In both cases the server checks that the
  signature verifies, the first owner is the session's principal, the
  deployment's configuration lets that principal create a space on this
  server and the principal is under its limit of spaces, and the directory
  has no entry and no record of a deleted space under the identifier.
- **SPACE-6.** An admitted `create` makes, in this order and durably, the
  space's file with its mint secret, its member relation holding the first
  owner, its space instance (SPACE-15), its generation
  ([STORE-70](06-store-and-commit.md)), the root for a handler's creation
  and last its directory entry. Before installing that root, the server
  writes the pending directory entry durably. Renaming that entry publishes
  the space and ends the evidence of an unfinished installation. A
  space with no directory entry does not exist to any message. A server
  that stops before the entry is written removes the file when it starts,
  so a second `create` finds nothing in its way. Without a recorded deletion
  (SPACE-22) it removes only a file that holds what these steps write and
  nothing later. A server that has to build its index from the entries, and
  finds any other file without an entry, does not start. It removes nothing
  and reports how many entries are missing.
- **SPACE-7.** `create` is idempotent by the space's identifier. The same
  genesis sent again, on any session of the first owner, returns `created`
  with the same content and changes nothing. A server knows a genesis by
  the digest of its statement. A space registered under the purpose
  `cf-space-genesis/v1` is known by the digest of the same parts under that
  purpose, and a genesis with those parts returns `created` for it. A
  different genesis for an
  identifier that has a space, and any genesis from a principal that is
  not its first owner, is refused with the refusal a principal with no
  role gets. Two `create` messages with one genesis that arrive together
  make one space.
- **SPACE-8.** Exactly one server holds a space. A space's identifier does
  not depend on which server that is, and
  [Addresses](18-addresses.md#the-authority) says how a client finds it.

```rust
// Shown for illustration only.
struct Genesis {
    space: SpaceId,
    first_owner: PrincipalId,
    root: Option<LineageId>,
    created_at_ms: u64,
    space_key: [u8; 1952],
    signature: [u8; 3309], // made with it, with no key ahead of it
}

enum CreateResult {
    Created { space: SpaceId, generation: u64, space_instance: Id },
    Refused,
    Busy { retry_after_ms: u32 },
}
```

### Members and roles

- **SPACE-9.** A space's _member relation_ holds its members. Each entry has
  one subject and one role. A subject is a principal, `everyone`, or a group.
  A group names the members of a space at or above a role, or a list in
  an instance. Servers read group entries in the relation and its journal.
  Such an entry gives nobody a role. A subject has at most one entry.
  The relation is the access-control list of
  [LABEL-51](08-labels-and-policy.md#grants-and-revocation): it is part of
  the monotone plane, and no recovery, undo, restore, or upgrade reverts it.
  An entry has an identifier, 16 bytes that the core mints when the entry is
  added. A change of the entry's role keeps it, and an entry added after a
  removal has a new one.
- **SPACE-10.** There are four roles, ordered `sender`, `reader`, `writer`,
  `owner`. Each admits what the roles below it admit and this:

  | Role | Admits |
  | --- | --- |
  | `sender` | Opening a session with the space, describing the verbs of an instance it holds an address for, and sending events. It reads its own outcomes and, by address, individual rows whose label names it and permits the read |
  | `reader` | Subscriptions, reads, handler events and writes to their own personal state, each decided by labels. A label clause that names the space is satisfied by `reader` or higher |
  | `writer` | Shared writes, decided by integrity as any write is ([LABEL-46](08-labels-and-policy.md)), including the write that makes an instance ([DATA-72](05-data-model.md)), and publications of presence, which are writes of the same kind ([LABEL-106](08-labels-and-policy.md)) |
  | `owner` | Every act this specification gives to the space's owner (SPACE-12), and the verbs of SPACE-17 |

  A role admits a message. It never decides a read or a write that labels
  decide. A label that names a principal gives that principal no role.
  Losing the last role closes access to a private note even for its named
  reader. The role check adds nothing to the label of a copy in another
  space, which has its own role check.
- **SPACE-11.** A principal's role in a space is the greater of the role in
  its own entry and the role in the `everyone` entry. A principal with
  neither has no role, and every message it sends that names the space
  gets the refusal a missing space gets
  ([DATA-61](05-data-model.md#references)), except for redemption,
  an invitation preview ([SHARE-8](23-sharing-and-invitations.md#redemption))
  and a read of a publication for `everyone`
  ([FOLLOW-2](25-releases-and-following.md#publishing)). `everyone` covers
  every authenticated principal, holds at most `writer`, and never holds
  `owner`.
- **SPACE-12.** Wherever a module of this specification says "the space's
  owner" or "the owner", it means any principal that holds the `owner`
  role in the space's member relation at the moment of the check. That
  covers a save and an upgrade
  ([LIFE-59](13-lifecycle-and-migration.md)), a recovery
  ([LIFE-24](13-lifecycle-and-migration.md)), the removal of another
  issuer's statement ([DATA-57](05-data-model.md)), and the reading of a
  plan's source where [LABEL-96](08-labels-and-policy.md) names the owner.
  Owners are equal: nothing one owner may do is refused to another.
- **SPACE-13.** A space has at least one owner at every position. An event
  that would leave the member relation with no `owner` entry is refused
  with class `guard` and changes nothing. In a home space the person the
  space is named for is an owner for the life of the space, no other
  principal holds `owner`, and no other subject holds more than `sender`.
- **SPACE-14.** No principal has a role in a space except through that
  space's member relation. A server's configuration, the operator's
  principal, a service's principal, and the key that names a space give no
  role. What an operator does to a space (backing it up, restoring it,
  moving it, limiting it) is a host operation of
  [Server host](11-server-host.md#configuration-deployment-and-backup)
  that reads and writes no row through the protocol.
- **SPACE-15.** A role is checked at each use and never remembered: when a
  session names the space, when an event is admitted and again when it
  commits, and when a read or a subscription is evaluated
  ([LABEL-52](08-labels-and-policy.md)). A session whose principal's role
  falls below what a subscription needs receives a `refusal` for that
  subscription in the frame of the batch that changed the role, and no
  later frame carries the space's rows to it. A session whose principal's
  role rises needs no new connection. One function of the core, from a
  principal and a space to a role, makes every such check. No other code
  in the core or the server reads the member relation, a list, or
  configuration to decide what a principal may do.

```rust
// Shown for illustration only.
enum Subject { Principal(PrincipalId), Everyone, Group(Group) }
enum Group {
    Members { space: SpaceId, at_least: Role },
    List { space: SpaceId, instance: InstanceId, side: Side, list: FieldId },
}
enum Side { Input, State, Output }
enum Role { Sender, Reader, Writer, Owner }

struct Member { subject: Subject, role: Role, changed_at: Position }

struct MembershipChange {
    at: Position,
    by: PrincipalId,
    subject: Subject,
    before: Option<Role>,
    after: Option<Role>,
    // Genesis, Grant, Revoke, Leave, or Redemption(invitation)
    cause: ChangeCause,
    evidence_digest: Option<[u8; 32]>,
    surface: Option<ReviewSurface>,
    pattern: Option<PlanHash>,
}
```

### The space instance

- **SPACE-16.** Every space has one _space instance_, made at creation,
  designated by the reserved entity `~space`
  ([ADDR-9](18-addresses.md#instances-exports-and-rows)). Its interface is
  fixed by this module and by the modules that add to it, and the core
  implements it: no plan a space stores exports these names, and no
  handler of a stored plan writes the relations behind them. It is
  described, read, subscribed to, and called like any instance
  ([Interface and reads](19-interface-and-reads.md)). Its views:

  | View | Rows | Readable by |
  | --- | --- | --- |
  | `me` | The caller's role, whether it comes from the caller's own entry, and that entry's identifier (SPACE-9) | Any principal with a role, `sender` included |
  | `space` | The space's identifier, root lineage, creation time, and generation | `reader` and higher |
  | `members` | Every entry of the member relation: its subject, its role, and its identifier | `reader` and higher |
  | `changes` | Every membership change (SPACE-20) | Owners |

  [Sharing and invitations](23-sharing-and-invitations.md) adds
  `invitations` and `redemptions`, and
  [Lifecycle and migration](13-lifecycle-and-migration.md#administration)
  adds `lineages`, `instances`, and `runtimeUpdateStatements`, and
  [Releases and following](25-releases-and-following.md#views-verbs-and-commands)
  adds `publications`, `releases`, and `follows`, with the verbs that
  change them. [Effects and agents](10-effects-and-agents.md) adds `requests`,
  the requests that the caller made to a harness of their own, with its verbs
  (EFFECT-84). None of those verbs is a reviewed action.
- **SPACE-17.** The space instance exports these verbs. Each is admitted
  only from an owner, except `leave`:

  | Verb | Arguments | Effect |
  | --- | --- | --- |
  | `grant` | Principal or `everyone`, role | Sets the subject's entry to the role, adding the entry when there is none |
  | `revoke` | Principal or `everyone` | Removes the subject's entry |
  | `leave` | None | Removes the acting principal's own entry |
  | `delete` | The space's identifier | Ends the space (SPACE-22) |

- **SPACE-18.** `grant`, `revoke`, and `delete` are reviewed actions. Each
  is admitted only with evidence of a person's gesture
  ([LABEL-25](08-labels-and-policy.md#the-acting-principal-and-evidence))
  on a surface that showed the subject and the role, or for `delete` the
  space. For a `grant` that adds an entry or raises one, the surface also
  showed that the subject will be able to read what the space's members
  can read. For a `revoke` that removes or demotes an owner, the surface
  also showed the follows that owner recorded, which go on
  ([FOLLOW-12](25-releases-and-following.md#following)). A session that
  acts for another principal
  ([IDENT-13](22-identity-and-delegation.md#acting-for-a-principal)) never
  carries such evidence. It can redeem, leave and withdraw within its scope.
  An invitation's redemption
  ([SHARE-9](23-sharing-and-invitations.md#redemption)) is the one other
  way an entry is added. Every `delete` requires evidence, even in an
  empty space. A person may sign a deletion with `onlyIfUnshared` set to
  true. At commit the server then refuses with class `guard` if another
  subject has any role, the space has a publication or an invitation is
  active. A `sender` entry in a home space does not count (SPACE-13).
  Omitting the field or signing it as false leaves out this condition.
- **SPACE-25.** A handler can call the space instance in its own space.
  Each reviewed call requires a matching act from the signed template
  review of [CLIENT-65](09-client-and-rendering.md#trusted-actions).
  Each act covers one change. The kernel checks the caller's role and the
  terms of the act before the writer commits the rows, membership and used
  review together. The caller can also invoke the space instance directly.
  For a direct invocation the session signs the act in the event (`"cf-space-gesture-v3\0"`).
  The act names the space, the verb and its exact terms. For an invitation
  these include the identifier and, for a link, the digest of the secret.
  The signature covers the act, its expiry one day after creation, the
  session anchor, the space digest, the digest of the event arguments,
  the client event identifier, the per-space event sequence (CLIENT-112),
  the device time of the gesture within the bounds of CALL-6 and the
  kind of surface that showed the arguments. An answer to a challenge that
  the server issued has the life of the challenge on the server's clock in
  place of that bound. The tags are 1 for `shell`, 2
  for `terminal`, and 3 for `native` (proposed, pending Q22). No pre-flight
  `review` or `nonce` message is sent, and no space-instance verb carries a
  `sealed_burst` attachment ([CALL-2](20-invocation-and-outcomes.md): any
  open pattern burst seals standalone before `cf-space-act` sends its
  space-verb run, and a space-verb `event` carrying `sealed_burst` is
  `rejected` as `invalid`).
  The server verifies each covered field against the session's
  authenticated key, its `session_anchor`, and the event that carries the
  evidence. The kernel compares the act with the requested change and
  checks the current owner role. The server consumes the gesture digest
  in the transaction that commits
  ([CLIENT-69](09-client-and-rendering.md#trusted-actions)).
  A client produces this evidence only on a surface of its own that showed
  the person every argument, and what the verb's requirement adds, and on
  which the person then acted: the shell's surface outside every pattern's
  elements (CLIENT-73), a native host's own control outside every pattern's
  DOM and web view (where only the person's explicit confirmation authorizes
  `native` evidence for `grant`, `revoke`, `delete`, or `invite`),
  or the command line's prompt on a terminal. The command line produces none
  when its input is not a terminal. Evidence presented by a principal whose
  role does not admit the verb, or on a session with an `acts-for` link
  ([IDENT-15](22-identity-and-delegation.md#acting-for-a-principal)), is
  refused. The space log retains the surface and evidence digest for each
  reviewed verb, and the record of SPACE-20 holds them when membership
  changes; this holds for every reviewed verb the space instance has, in
  this module and in others.
- **SPACE-19.** `leave` is admitted from any principal that has an entry
  of its own, with no evidence. It removes that entry and leaves the
  `everyone` entry as it is, so a principal that leaves a space that
  admits everyone keeps the role everyone has.
- **SPACE-20.** Every change to the member relation is recorded in the same
  transaction as the change. The record holds the position, acting principal,
  subject, roles before and after, cause and, for a reviewed change, the
  evidence digest and surface. A handler change also names the installed
  pattern by its plan hash. The record belongs to the monotone plane. A
  redelivered event records nothing a second time
  ([CALL-8](20-invocation-and-outcomes.md#the-states-of-an-event)). The
  relation, this record, a consumed gesture digest, an invitation, and a
  redemption are rows of the space's file, written in that transaction. No
  part of a space's state is kept in a file beside it, apart from the
  restore journal that the directory keeps ([SERVER-48](11-server-host.md)).
- **SPACE-21.** A stored plan writes nothing of the member relation and
  reads four things of it. A policy names the space, and a declared
  policy tests the acting principal's own role. A verb declares the
  least role that may send it an event
  ([SHARE-14, SHARE-23](23-sharing-and-invitations.md#sending-without-reading)).
  A view reads the viewer's own role, labeled with the space for
  `reader` and higher. A `sender` result or a refusal is confidential
  to the viewer ([LANG-125](02-pattern-language.md)). A pattern reads the list of
  members, the rows of the `members` view, as the reader of each use
  ([LANG-129](02-pattern-language.md)). A principal whose role is below
  `reader` is refused the list, and in a space whose `everyone` entry is
  `reader` or higher every principal reads it. What `members()` reads, and
  what `myRole()` reads for a principal whose role in that space is
  `reader` or higher, is labeled with the space, as data written with no
  label is, so a pattern passes it on only where the space's data may go;
  for a `sender`, `myRole(ref)` is confidential to that principal alone. A
  plan reads no other view that the space instance gives owners: not
  `changes`, and not `invitations` or `redemptions`. What a pattern keeps
  about a member, such as a profile or a name, is rows of its own with its
  own labels. A pattern's view asks the person to make a space or to change
  a space's members through the space control, and the acts are the
  person's own ([CLIENT-93](09-client-and-rendering.md#trusted-actions)).

### The end of a space

- **SPACE-22.** `delete` is admitted when its acting principal is the only
  entry with the `owner` role and its argument equals the space's
  identifier. It commits a last batch that marks the space deleted. The
  server then closes every subscription to the space, records the
  identifier as deleted in the directory, removes the file and what its
  restore journal holds, and removes its backups within the deployment's
  retention time. The revocations that the space issued stay, because
  other spaces and hosts still ask for them. A server that stops on the way
  completes the removal when it starts. If neither the file nor the journal
  can be read for those revocations, the journal stays until it can, and the
  server reports it at each start.
- **SPACE-23.** A deleted space's identifier is never used again. A
  `create` with its genesis is refused, on this server and on any server
  the deployment later moves the directory to. Every other message that
  names a deleted space gets the refusal a missing space gets, for every
  principal, including its former owner.
- **SPACE-24.** No message lists the spaces a server holds, the spaces a
  principal has a role in, or the spaces a principal created. A person's
  list of spaces is rows in the person's home space, written by the
  clients and products that create a space or redeem an invitation for
  that person. The root of a home space exports two views of that list,
  which a host may read: `spaces`, with one record for each space the
  person created or joined, and `profiles`, with one for each of the
  person's profiles. The first field of each record, in the order of the
  fields' names, is a space's identifier in `spaces` and the address of a
  profile's root in `profiles`.

## Failure modes this design rules out

| Failure | Prevented by | Found by | Evidence |
| --- | --- | --- | --- |
| Opening an address that no space has creates a space, so a mistyped address makes state | SPACE-4 | T-SPACE-2 | E-054 |
| A space exists only because an operator's file lists it, so no client and no product can make one | SPACE-4, SPACE-5 | T-SPACE-1 | E-054 |
| Two clients that create the same space at once make two files, or the second overwrites the first's owner | SPACE-6, SPACE-7 | T-SPACE-1 | E-054 |
| A service's principal or the space's own key is an owner of every space without an entry | SPACE-1, SPACE-14 | T-SPACE-4 | E-051 |
| "The owner" is read as one configured principal, so a second administrator cannot save a pattern and a lost key ends administration | SPACE-12, SPACE-13 | T-SPACE-5 | E-051, E-053 |
| A principal's own entry replaces the `everyone` entry, so a member cannot leave a space that admits everyone | SPACE-11, SPACE-19 | T-SPACE-3 | E-052 |
| The last owner leaves and nobody can administer the space | SPACE-13 | T-SPACE-5 | E-053 |
| A removed member keeps reading on a session it already had | SPACE-15 | T-SPACE-6 | E-055 |
| A change of the access-control list ends every session of the space, including the session of the owner who made it | SPACE-15 | T-SPACE-6 | E-055 |
| A recovery or a restore brings back a member who was removed | SPACE-9, SPACE-20 | T-SPACE-8 | E-056 |
| An agent that acts for an owner adds a member the owner never saw | SPACE-18 | T-SPACE-7 | E-064 |
| A reviewed verb of the space instance has no template, so no evidence can be formed for it, and a tool that administers a space sends it with none | SPACE-25 | T-SPACE-12 | E-031, E-064 |
| A member added to a space reads what was shared there earlier, and nobody who shared it was told | SPACE-18 | T-SPACE-7 | E-057 |
| A deleted space is told apart from a missing one by a principal with no role, or its identifier is taken by a new space | SPACE-23 | T-SPACE-9 | E-026 |
| A server lists its spaces or a principal's spaces to a caller | SPACE-24 | T-SPACE-10 | E-043 |
| Retiring an identity deletes a space another principal reads | SPACE-18 | T-SPACE-9 | |

## Tests

- **T-SPACE-1. Creation.** A `create` makes a space whose first owner opens
  it and whose `me` view returns `owner`. The same genesis sent again, from
  a second session, and after a restart of the server, returns the same
  result and the directory holds one entry. Two sessions send one genesis at
  the same time: one space exists. A genesis with a wrong signature, with a
  first owner that is not the session's principal, from a principal over its
  limit, and for an identifier that has a space, is each refused, the last
  with the reason that a message naming an identifier no space has gets
  (SPACE-7). The server is stopped between the file and the directory entry:
  after a restart no file remains and a `create` succeeds. The entries of two
  spaces with members are taken away, together with the index: the server
  does not start, both files remain, and with the entries back it serves both
  spaces. One “New room” press creates a room, calls its root to invite
  Ben and lists the reference. Restarting between deliveries, including
  before acknowledging creation, leaves one room and one invitation.
- **T-SPACE-2. Nothing else creates.** A subscribe, a resolve, a describe,
  an event, and an `outcome` query, each naming an identifier with no
  space, return the refusal of DATA-61, and the directory and the data
  directory are unchanged.
- **T-SPACE-3. Roles.** For each role and for no role, each message kind
  is sent and the result is compared with the table of SPACE-10. A
  principal with an own entry of `reader` in a space where `everyone` is
  `writer` writes. After `leave` it still writes, and its own entry is
  gone. `everyone` is refused the `owner` role. In two worlds that differ
  only in whether a space exists, a principal with no role receives equal
  bytes for every message kind outside the exceptions in SPACE-11.
- **T-SPACE-4. No role from outside the relation.** The operator's
  principal, a principal the configuration names for any purpose, and a
  session authenticated with a retained copy of the key that names a
  space each have no role in a space whose member relation does not list
  them.
- **T-SPACE-5. Owners.** A second principal granted `owner` saves a
  pattern, runs a recovery, and removes another issuer's statement. With
  two owners, each sends `leave` in one batch: one is refused with class
  `guard` and one owner remains, in either order. A `revoke` of the only
  owner is refused. In a home space, a `grant` of `owner` or of `reader`
  to another principal is refused, and the person's `leave` is refused.
- **T-SPACE-6. A change takes effect at the next check.** A reader holds a
  subscription. An owner revokes it: the frame of that batch carries a
  `refusal` for the subscription, later batches send it nothing, and an
  event it had in the queue is refused at commit. The owner's own session
  and a third member's session keep their subscriptions and receive the
  batch. The reader is granted again and subscribes on the same
  connection. The same sequence holds for a role held through `everyone`.
- **T-SPACE-7. Reviewed changes.** `grant` and `revoke` without evidence
  are refused, and so is `delete` while another principal reads the space.
  A `grant` whose evidence names another subject or a lower role than the
  event asks for is refused. A session that acts
  for an owner under a delegation with the widest scope sends a `grant`
  and is refused. Evidence used once is refused a second time
  (LABEL-77), and a redelivery of the first event returns its recorded
  outcome.
- **T-SPACE-8. The record survives.** After grants, a revocation, a recovery
  to a position before them, and a restore of a backup taken before them,
  the member relation and the `changes` view equal what they were before the
  recovery and the restore. The backup is taken through the interface of
  SERVER-46 and is the space's one file, and the restore is that of
  SERVER-49, which applies the restore journal to it.
- **T-SPACE-9. Deletion.** `delete` with a second owner present is
  refused. With one owner it commits, subscriptions end, and after a
  restart every message kind from the former owner, from a former reader,
  and from a principal that never had a role returns equal bytes, which
  are the bytes for an identifier that never had a space. A `create` with
  the original genesis is refused. A second server given the directory
  refuses it too. A `delete` without evidence is refused even for an
  unshared space, on the owner's own session, a device's session and an
  agent's session. A reviewed deletion with `onlyIfUnshared` true is refused
  while another principal has a role, while `everyone` does, while an
  invitation is active and while a publication exists. A principal's home
  space names a `sender` and lists a space only the principal reads, a
  space with a publication, a space where the principal is now a reader,
  and a profile on another server, and the principal owns a fifth space
  the home space does not list. With no terminal the command deletes nothing.
  A person confirms each deletion on a terminal. The first space and the home space then read
  as missing, the second, third and fourth are kept and named, and the
  fifth is unchanged. A confirmation that names another identity, and a
  session with a scope, delete nothing. A second run deletes nothing,
  names the home space as missing, and succeeds.
- **T-SPACE-10. No listing.** Every message kind and every route of the
  server is called by a principal with roles in two spaces: no response
  contains the identifier of a space the request did not name.
- **T-SPACE-11. Across servers.** A space on one server holds a mirror of
  rows from a space on another. The principal's role in the source space
  is revoked: the mirror stops serving that principal within the lease
  ([XSPACE-17](12-across-spaces-and-servers.md)), and a commit that
  depends on the mirror is refused after the fence.

- **T-SPACE-12. Evidence for a verb with no template.** For `grant`,
  `revoke`, `delete`, and `invite`, an event whose evidence
  was signed over other arguments, over another verb, over another
  space, under another session's anchor, outside the retry window, past
  its expiry (SPACE-25), replayed under a second client event identifier,
  or signed by a key that
  is not the session's signing key is refused, and each is refused again
  after a restart. Changing the signed surface also fails. A `grant` from a
  device whose clock is ahead by less than the bound of CALL-6 commits. A native
  confirmation of `grant`, `revoke`, `invite`, or `delete` commits in one
  message with zero pre-flight round trips and its log record retains
  `native` across reopening. For `delete`, the test reopens the final batch
  before the directory removes the file (SPACE-22). Canceling the
  confirmation sends no event. A `grant` confirmed at the command line's
  prompt commits in one message with zero pre-flight round trips, and its
  record states `terminal`. The command line run with its input closed sends
  no event. Evidence sent on a session with an `acts-for` link is refused.
- **T-SPACE-13. The member list.** A reader subscribes to `members` and
  is sent every entry with its subject and its role, the `everyone` entry
  and an entry with the `sender` role included. A principal whose role is
  `sender` and a principal with no role are refused, the second in equal
  bytes with a space that does not exist. A reader is refused `changes`,
  `invitations`, and `redemptions`. A room's view lists `members()`: a
  grant adds a row and a revocation removes one on the connection that
  is open, and the member who was removed receives a `refusal` for the
  view in that batch's frame. A rule that reads `members()` writes a row
  of the room for each new entry with no client connected. A handler
  that copies the list into a field that a principal outside the space
  may read is refused. A list of rooms in ten spaces shows
  `members(room).length` for each, and a room in a space where the
  viewer has no role reads as `refused`.

## Interfaces to other modules

- [Data model](05-data-model.md) defines the refusal a missing row and a
  missing space share.
- [Store and commit](06-store-and-commit.md) holds the member relation in
  the monotone plane and gives each space its generation.
- [Labels and policy](08-labels-and-policy.md) decides every read and
  write, and reads a principal's role where a label names the space.
- [Server host](11-server-host.md) keeps the directory and performs host
  operations.
- [Lifecycle and migration](13-lifecycle-and-migration.md) uses the
  `owner` role for saves, upgrades, and recoveries, and adds views to the
  space instance.
- [Releases and following](25-releases-and-following.md) uses the `owner`
  role for publishing and following, tests a follow's issuer with the
  function of SPACE-15, and adds views and verbs to the space instance.
- [Connection and compatibility](17-connection-and-compatibility.md)
  opens the session that `create` is sent on.
- [Identity and delegation](22-identity-and-delegation.md) defines
  principals and what a delegated session may not do here.
- [Sharing and invitations](23-sharing-and-invitations.md) adds a member
  by redemption.

## Rulings needed

Membership is a subject of the Contextual Flow Control specification,
which defines an access record per space with the capabilities read,
write, and owner, and leaves the items below unstated. Each is a row of
[Rulings needed](08-labels-and-policy.md#rulings-needed), and each is
built as this module proposes behind a marker that names the requirement.

| Item | Proposed here | Why it needs a ruling |
| --- | --- | --- |
| A principal's role with an `everyone` entry | SPACE-11 takes the greater of the two | The specification says the `everyone` entry applies to every principal and does not say how it combines with a principal's own |
| Several owners, and the last one | SPACE-12, SPACE-13 | Not stated |
| No owner by configuration | SPACE-14 gives no role to a service principal or to the space's key | The specification gives the owner capability to service principals without defining them |
| Adding a member as a release | SPACE-18 requires a gesture that showed what the member will read | The specification says a new member reads existing data, and also that a wider audience is a new release judgment |
| Evidence for a verb with no template | SPACE-25 signs the verb and its arguments and counts a terminal prompt and a host's native control (pending Q22) as surfaces | The specification defines a reviewed surface as a rendered tree and has no surface for an act of the system itself |
| Removal | SPACE-15 applies it at the next check and rewrites no label | Not stated |
| A home space's members | SPACE-13 fixes its owner and admits no reader or writer | The specification says a personal space has fixed membership and also that it can be converted |

The owner has ruled on who reads the member list and on the label of
`myRole()`: a principal whose role is `reader` or higher reads `members`,
and a pattern reads both `members()` and `myRole()` as its reader, labeled
with the space (SPACE-16, SPACE-21, LANG-125, LANG-129), while `myRole(ref)`
for a `sender` stays confidential to that principal alone. The record of
changes stays with owners.

## Open questions

- **The member list under a label of its own.** The list is read by role
  (SPACE-16) and is labeled with the space (SPACE-21). It is to be
  governed by a label that the Contextual Flow Control specification
  defines, so that a space can show its members to fewer principals than
  read its data. That label is not designed.
- **A space whose owners have all lost their keys** cannot be
  administered. Whether the operator of the server may name a new owner,
  and what record that leaves, is the owner's to decide.
- **Moving a space to another server** changes where its address
  resolves and nothing else here. The procedure is a host operation that
  [Server host](11-server-host.md#open-questions) leaves open.
- **A limit of spaces per principal** is configuration with no default.
