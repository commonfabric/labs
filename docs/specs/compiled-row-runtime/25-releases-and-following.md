# Releases and following

Module 25 of [the compiled row runtime](README.md). It specifies how a new
version of a pattern reaches the spaces that run it: how a version is
published as a release, how a space follows a publisher's releases, which
event applies a release and which principal it acts as, what a release may
change without an owner of the following space, and what carries from a
plan to its successor. Review it with knowledge of pattern updates, of
capability delegation, and of the Contextual Flow Control specification's
rules on the acting principal and on trust in code.

## Scope

[Lifecycle and migration](13-lifecycle-and-migration.md) specifies what an
upgrade does to one space: the comparison of two plans, what state follows
an identifier, what is refused, and the one event that moves every instance
of a lineage in the space (LIFE-10 to LIFE-17). It admits that event from
the space's owner (LIFE-59). This module adds the second way an upgrade is
admitted: a _follow_, by which an owner lets a named publisher's later
releases of one lineage be installed with no owner present.

Everything about what an upgrade does stays in module 13. This module
changes who may cause one. It states no rule about what a label admits.
Each item that changes what the Contextual Flow Control (CFC) specification
decides is a row of [Rulings needed](#rulings-needed), built as proposed.

A space's own instances need nothing from this module to stay together: all
instances of a lineage in a space run one plan, and one event moves them
(LIFE-15). Following is between spaces.

## Design

### Four parties

| Party | Who it is | What it decides |
| --- | --- | --- |
| The publisher | The principal that publishes a lineage's releases, from the space that holds its source | Which plan is the next version |
| An owner of the following space | Any principal with the `owner` role there ([SPACE-12](21-spaces-and-membership.md#members-and-roles)) | Whether the space follows, in which mode, and whether it accepts what a release adds |
| The issuer of a follow | The owner whose gesture recorded the follow | Nothing more. Upgrades under the follow act as this principal |
| The occasion | Whatever made the server look: a space waking, a pushed change, a time passing | Nothing. No principal sends an upgrade under a follow |

The publisher has no role in the following space, and an owner of the
following space has none in the publisher's.

### Publishing

- **FOLLOW-1.** A _publication_ is a record in the monotone plane
  ([LABEL-51](08-labels-and-policy.md#grants-and-revocation)) of a space,
  its _source_, that offers one lineage the source holds to other spaces.
  It holds the lineage, the _publisher_, an _audience_, and the statements
  of FOLLOW-3 and FOLLOW-6 in the order they committed. A source has at
  most one publication of a lineage. A `save` publishes nothing: a space
  with no publication of a lineage offers no version of it to any other
  space, whatever plans it holds.
- **FOLLOW-2.** The publisher is the principal of the session that sent
  the first `publish` for the lineage, and stays that principal until a
  hand-over (FOLLOW-6). The audience is `everyone` or `members`. With
  `members`, the principals that hold a role of `reader` or higher in the
  source read the publication, and no other principal does.
- **FOLLOW-3.** A _release_ is one published version, and it is stated by a
  _release statement_ with these parts and no others:

  | Part | Meaning |
  | --- | --- |
  | Lineage | The lineage's identifier |
  | Number | 1 for the first release, and one more than the last for each later one |
  | Plans | The hash of the pattern's plan and of each sub-pattern's plan that the compile emitted with it ([PLAN-56](03-compiler-and-plan.md#plan-identity)) |
  | Lock | The digest of the lock those plans were compiled against |
  | Bundle | The identity of the bundle, or none where the publication offers no source |
  | Previous | The digest of the statement of the release before, or none for the first |
  | Base | The lowest release number from which this release upgrades in one event (FOLLOW-23) |
  | Publisher | The publisher's principal |
  | Signature | By the signing key of the session that published, with that session's chain |

  The chain holds `represents` links only
  ([IDENT-9](22-identity-and-delegation.md#representing-a-principal)), and
  its first issuer is the publisher. The statement holds no time. The
  client builds and signs it. The server builds no part of a statement and
  signs none, as it builds no evidence it then verifies
  ([LABEL-25](08-labels-and-policy.md#the-acting-principal-and-evidence)).
- **FOLLOW-4.** The verb `publish` of the source's space instance takes a
  release statement and, the first time, the audience. It is admitted from
  an owner of the source whose session's principal is the publisher and
  whose chain has no `acts-for` link. It commits only where the statement
  verifies (FOLLOW-8), its number and its previous digest continue the
  publication, and its plans are the plans the source runs for the lineage
  at that commit. Otherwise it is refused with class `guard` and records
  nothing. What a publisher releases is therefore what the publisher's own
  space runs, and it has passed that space's installation.
- **FOLLOW-5.** The source records, with each statement, the time of the
  batch that committed it. It keeps the _material_ of each release for as
  long as the publication exists: the plans, the lock, and the bundle
  where the statement names one. An upgrade of the source does not remove
  an earlier release's material, and `forget`
  ([LIFE-69](13-lifecycle-and-migration.md#administration)) is refused for
  a lineage that has a publication.
- **FOLLOW-6.** Three further statements are signed and admitted as a
  release statement is, each naming the lineage, the digest of the
  statement before it, and the publisher:

  | Statement | Verb | Effect |
  | --- | --- | --- |
  | Retraction of a release, by number | `retract` | No space that has not installed the release installs it. A space that runs it keeps running it (LIFE-17) |
  | Deprecation, with a note and an optional pointer | `deprecate` | FOLLOW-49 |
  | Hand-over to another principal | `hand-over` | Every later statement is signed for the principal it names, which is the publisher from then on |

- **FOLLOW-7.** The source's space instance exports the view `releases`,
  with a lineage as its parameter: each statement of the publication with
  its bytes and its recorded time. The audience reads it. The material of
  a release that is not retracted is read by its hash by the audience, on
  one server as [DATA-72](05-data-model.md) reads a plan from its home and
  between servers by the requests of FOLLOW-41. A principal outside the
  audience gets the uniform refusal of
  [LABEL-33](08-labels-and-policy.md#observations), equal in bytes, counts,
  and fuel to the refusal for a lineage that has no publication. Nothing in
  a source lists who follows: a read of `releases` or of material writes
  nothing there
  ([XSPACE-4](12-across-spaces-and-servers.md#reads-across-spaces)).
- **FOLLOW-8.** One function, in the identity library and in the core,
  verifies a statement. It takes the statement, the statement before it,
  and the principal expected as publisher. It accepts where the signature
  is the signing key's, the chain holds for that key with the publisher as
  its first issuer and only `represents` links
  ([IDENT-7](22-identity-and-delegation.md#a-delegation)), each link's
  times admit the time the source recorded, and the number and the
  previous digest continue the statement before. A statement proves that
  the publisher signed it and nothing about the plans it names. It is
  valid wherever it is read: what a follower trusts is the publisher's
  signature, and neither the source nor the server that holds it.

### Following

- **FOLLOW-9.** A _follow_ is a record in the monotone plane of the
  following space, with these parts:

  | Part | Meaning |
  | --- | --- |
  | Identifier | Minted when the follow commits |
  | Lineage | The lineage it covers |
  | Source | The address of the source space ([Addresses](18-addresses.md)) |
  | Publisher | The principal whose statements it accepts |
  | Issuer | The owner whose gesture recorded it |
  | Mode | `auto` or `review` |
  | Hold | The time a release waits before `auto` installs it |
  | Keeps source | Whether each release's bundle is copied where the publication offers it |
  | Installed | The highest release number installed under it, and that release's statement digest |
  | Evidence | The evidence of the issuer's gesture |

  A space has at most one follow of a lineage that is not withdrawn. A
  follow covers a lineage in a space and never one instance (LIFE-15).
- **FOLLOW-10.** The verb `follow` of the space instance records a follow.
  It is admitted from an owner, as a reviewed action
  ([SPACE-18](21-spaces-and-membership.md#the-space-instance)): with
  evidence of a person's gesture
  ([SPACE-25](21-spaces-and-membership.md#the-space-instance)) on a
  surface that showed the source, the lineage, the publisher, the mode,
  the hold, that the publisher's later releases will be installed with no
  owner present, and what the source's server learns (FOLLOW-43). A
  session with an `acts-for` link therefore records none
  ([IDENT-15](22-identity-and-delegation.md#acting-for-a-principal)). A
  `follow` for a lineage that has a follow replaces it, and its sender
  becomes the issuer. The record keeps the evidence itself, and the server
  shows it to owners only.
- **FOLLOW-11.** The verb `unfollow` withdraws a follow. It is admitted
  from any owner and needs no evidence. A withdrawn follow never holds
  again. The lineage keeps the plan it runs, and a `save` to it is
  admitted again as LIFE-59 says.
- **FOLLOW-12.** A follow _holds_ while it is not withdrawn, its issuer
  holds the `owner` role in the space, and no hand-over has changed the
  publication's publisher. Each is tested at every use, as a role is
  ([SPACE-15](21-spaces-and-membership.md#members-and-roles)), and never
  remembered. A follow that does not hold is _suspended_: nothing is
  installed under it, the cause is shown to owners (FOLLOW-51), and
  another owner's `follow` replaces it. A hand-over suspends every follow
  of the publication, so no space follows a principal its owner did not
  name.
- **FOLLOW-13.** While a lineage has a follow that is not withdrawn, a
  `save` to it and a recompilation of it (LIFE-61) are refused with class
  `guard`, naming the follow. A `save` with `check` (LIFE-67) is not. The
  plan of a followed lineage therefore changes only by a release. An owner
  who wants to change the source withdraws the follow, or saves a copy
  (LIFE-57), which starts a lineage that follows nothing.
- **FOLLOW-14.** A follow may be recorded for a lineage the space does not
  hold. The first release installed under it installs the lineage, as the
  first case of LIFE-56. A lineage that a space installed because an
  instance was made from a pattern reference
  ([DATA-72](05-data-model.md)) has no follow until an owner records one.
- **FOLLOW-15.** No instance follows alone, is held back, or opts out.
  A space stays on a version by a follow in the mode `review`, or by no
  follow. An instance that has to run other code is made again in a copy
  of the pattern (LIFE-57), and no instance moves between lineages
  (LIFE-71).

### Learning of a release

- **FOLLOW-16.** The server looks for releases on an _occasion_, and on
  nothing else: a following space wakes, a change to a `releases` view it
  consumes arrives, a hold ends, an owner sends `apply`, or an instance is
  to be made from a pattern reference whose plan the space lacks
  ([DATA-78](05-data-model.md)). No message asks for it, and no session
  is its sender.
- **FOLLOW-17.** While a following space is in memory, it is a consumer of
  the `releases` view of each of its follows, read as the follow's issuer.
  One server process holds one such consumer for each source lineage and
  issuer, shared by its following spaces. A parked space holds none. The
  directory of parked spaces holds nothing for a follow, and no release
  wakes a space.
- **FOLLOW-18.** When a space wakes, the reads for all its follows are
  issued together
  ([XSPACE-8](12-across-spaces-and-servers.md#reads-across-spaces)), one
  for each source. The space opens, sends first frames, and commits events
  without waiting for any of them. No material is fetched, no plan is
  verified, and no row is migrated on the path that opens a space.
- **FOLLOW-19.** For a release it has not installed, the server _stages_
  it: it verifies every statement from the one installed to the newest
  (FOLLOW-8) against the follow's publisher, picks the target (FOLLOW-23),
  reads the target's material by hash, compares each hash, verifies each
  plan ([CORE-28](04-core-execution.md)), and computes the changes of
  LIFE-10 and the difference in reach (FOLLOW-31) against the plan the
  space runs. It compiles nothing. A plan is verified once for each hash
  in a server process. What is staged is kept in memory and computed again
  after a restart.
- **FOLLOW-20.** A space installs no release whose number is at or below
  the follow's installed number. Where the source shows, for the installed
  number, a statement with another digest, or shows no statement for it,
  the follow's state is `conflict`, nothing is installed, and owners are
  shown both digests. A source cannot bring a follower back to an earlier
  release, and neither can a restore of the source.

### Installing a release

- **FOLLOW-21.** A release is installed by one upgrade event in the
  following space's queue (LIFE-10 to LIFE-15), which the server host
  submits as it submits a rule's firing
  ([VIEW-63](07-queries-views-and-rules.md)). Its ingress identifier is
  derived from the follow's identifier and the release's number, so any
  number of occasions give one event, and a second submission returns the
  recorded outcome
  ([CALL-8](20-invocation-and-outcomes.md#the-states-of-an-event)). The
  event holds the statements it relied on and the material, and the batch
  log records them, so a replay installs the release with no source and no
  network (LIFE-55).
- **FOLLOW-22.** Under the mode `auto` the event is admitted where, at its
  commit, the follow holds (FOLLOW-12), the release is not retracted in
  the source's state as the space last read it, the hold has passed since
  the time the source recorded for the release, the lineage's revision is
  the one read when the release was staged (LIFE-64), and no change of the
  release is blocked (FOLLOW-34). Under `review` no event is submitted
  until an owner sends `apply`.
- **FOLLOW-23.** The target is the newest release that is not retracted and
  whose base is at or below the release the space runs. After it is
  installed the server stages again, until the space runs the newest
  release that is not retracted. A space that was parked through many
  releases is brought up to date by at most one event for each of them,
  each one the upgrade of LIFE-8: its migration runs in background turns
  while events commit.
- **FOLLOW-24.** LIFE-12 holds for the event as for any upgrade. A refused
  event changes nothing, in any instance: where one row of one instance
  cannot be migrated, every instance of the lineage stays on the plan it
  ran. The follow's state becomes `refused`, with the class and what a
  `check` reports (LIFE-67), readable by owners. The same release is not
  submitted again until an owner sends `apply` or a later release is
  staged. Nothing about the refusal is sent to the source or the
  publisher.
- **FOLLOW-25.** The verb `apply` takes a lineage, a release number, and
  the blocked changes it accepts. It is admitted from an owner, with or
  without a follow. It installs the staged release as that owner's own
  upgrade: the owner is the acting principal, LIFE-59 admits it, and the
  blocked changes named are accepted (FOLLOW-32). It may name a branch
  (LIFE-70), which is how a release is rehearsed before it is installed
  (LIFE-16).
- **FOLLOW-26.** The event's transaction raises the follow's installed
  number, writes the link of the succession
  ([LIFE-62](13-lifecycle-and-migration.md#saving-a-pattern)), and writes
  the upgrade record of FOLLOW-29. Where the follow keeps source and the
  statement names a bundle, the bundle is stored with its source record.
  Otherwise the plan is installed with no bundle (LIFE-58), and its source
  is requested from the source space.

### Which principal an upgrade under a follow acts as

- **FOLLOW-27.** The acting principal of an upgrade event that a follow
  admits is the follow's issuer. The decision of LIFE-59 admits an upgrade
  in two cases and no other: its acting principal is an owner, or it is
  the event of FOLLOW-21 and FOLLOW-22 holds. Both cases are decided in
  the one place LIFE-60 names. This requirement is proposed, and is a row
  of [Rulings needed](#rulings-needed).
- **FOLLOW-28.** A follow conveys the admission of that event and nothing
  else. The event runs no handler. It writes rows only through migration
  functions and defaults, which carry no principal's integrity (LIFE-6,
  LIFE-7). It makes no binding, changes no member, carries no evidence of
  a gesture, takes no reviewed action, issues no delegation, and accepts
  no reach (FOLLOW-32). No session's principal, role, or access comes
  from a follow, and the publisher holds no role and reads nothing in the
  following space because of one.
- **FOLLOW-29.** The event writes an _upgrade record_: the space, the
  lineage, the follow's identifier, the issuer, the publisher, the
  release's number and statement digest, the hashes of the plan replaced
  and the plan installed, the position, and the server's identifier,
  signed with the server's key
  ([XSPACE-16](12-across-spaces-and-servers.md#messages-between-servers)).
  It is part of the succession (LIFE-62), readable where the succession
  is. It states which server installed which release under which follow.
  It is no proof that the issuer agreed: the follow's evidence is, and a
  server's signature admits nothing by itself.
- **FOLLOW-30.** The inspector checks each link of a succession that a
  follow admitted: the server's signature, the release statement against
  the follow's publisher, the plan's hash against the statement, and that
  the space's log holds the follow, holding, before the link. It reports a
  link that fails any of these. The session whose message was the occasion
  is not recorded with the event, is sent no outcome for it, and is sent
  what every subscriber is sent when a plan changes (LIFE-14).

The table compares an upgrade under a follow with a session that acts for
a principal
([IDENT-13](22-identity-and-delegation.md#acting-for-a-principal)). The
two give one answer to the question of who acts: the principal whose
authority is used, with a record of who chose what was done.

| | A session with an `acts-for` link | An upgrade under a follow |
| --- | --- | --- |
| Whose authority | The delegation's issuer | The follow's issuer |
| Who chooses what is done | The delegate, by the events it sends | The publisher, by the release it signs |
| How the chooser is authenticated | The session's signing key and its chain | The signature on the release statement |
| Acting principal | The issuer | The issuer |
| Integrity of what is written | The issuer's | None: migration functions and defaults only |
| What narrows it | The scope of each link | One lineage, one publisher, one verb's worth: an upgrade to a release |
| Record | The delegate, with the event (IDENT-16) | The publisher and the release, with the event (FOLLOW-29) |
| Evidence of a gesture | Never | Never |
| Ends when | It expires or is revoked | It is withdrawn, its issuer is no longer an owner, or the publisher changes |

An upgrade under a follow is the narrower of the two. A session that acts
for a principal writes rows with that principal's integrity, which is why
[Identity and delegation](22-identity-and-delegation.md#open-questions)
keeps open an agent that acts as itself. An upgrade writes no such row, so
attribution is carried whole by the record and no policy has to tell the
two apart.

### What a release may add

A release changes code, and most of what it changes needs no one's
consent: views, handlers, fields with defaults, tightened labels. Four
things a plan declares reach past its own rows, and those are what an
owner accepts.

- **FOLLOW-31.** The _reach_ of a plan is computed by the core from the
  verified plan, and each item is named by its permanent identifier:

  | Item | What is compared |
  | --- | --- |
  | A sink the plan declares | The fields that can flow into a request to it ([EFFECT-7](10-effects-and-agents.md)) |
  | A verb that admits senders | That it does ([SHARE-22](23-sharing-and-invitations.md#sending-without-reading)) |
  | A reference the plan writes through | The fields it writes ([LABEL-45](08-labels-and-policy.md#writes-through-a-reference)) |
  | A rule | The relations its trigger reads, the principal it runs as, its budget, and its mode ([Queries, views, and rules](07-queries-views-and-rules.md)) |

- **FOLLOW-32.** A space keeps, for each lineage, the _accepted reach_: a
  record in the monotone plane of the items an owner has accepted. An
  upgrade whose acting principal is an owner accepts the whole reach of
  the plan it installs, and the verb `accept`, admitted from an owner,
  adds items. Nothing else adds one. The reach in force is never more than
  the accepted reach.
- **FOLLOW-33.** An item of a release whose identifier is new to the
  accepted reach is installed _inactive_ by an upgrade under a follow. An
  inactive sink has no binding
  ([EFFECT-1](10-effects-and-agents.md)). An inactive verb admits no
  sender and is otherwise in force. A write through an inactive reference
  is refused at commit. An inactive rule does not fire, by the check of
  [VIEW-67](07-queries-views-and-rules.md). The rest of the release is in
  force, and an owner's `accept` or binding makes the item active.
- **FOLLOW-34.** A change that widens an item the accepted reach already
  holds is _blocked_: more fields into a sink, more fields through a
  reference, a rule that reads more, runs as another principal, or has a
  larger budget, or an existing verb that newly admits senders. A release
  with a blocked change is not installed under a follow. The follow's
  state is `blocked`, with the items, and the release waits for an owner's
  `apply`. A release that narrows reach is never blocked.
- **FOLLOW-35.** A `save` with `check`, and `publish`, report the
  difference in reach between the release before and the plan offered,
  and which items of it a follower's upgrade would install inactive or
  find blocked. A loosened label, an incompatible type, and a broken
  consumer are refused for every upgrade (LIFE-12), an owner's included,
  and are not reach.

### What carries to a successor

Whatever names a pattern names it by one of three things: a permanent
identifier of the lineage, the space's own record, or the hash of a plan.
The first two carry through every upgrade. The third carries only by a
statement.

- **FOLLOW-36.** What is kept by identifier or in the space's record
  carries through an upgrade under a follow as it does through an owner's
  (LIFE-11), with the check named:

  | What | Named by | Carries | Check |
  | --- | --- | --- | --- |
  | An instance, its rows, its state, its address, and a name bound to it | The instance's identifier | Yes | LIFE-11 |
  | A binding of an input, and an override | The instance and the input's identifier | Yes | The contract, at the upgrade ([XSPACE-37](12-across-spaces-and-servers.md#contracts-at-binding)) |
  | A binding of a sink | The sink's identifier | Yes, where the fields that flow into it are not more | FOLLOW-34 |
  | A consumer bound to an export, in this space or another, and a lease on it | The export's identifier | Yes | The contract. An upgrade that breaks it is refused (LIFE-12), and a follow never upgrades the consumer |
  | A verb reference, and a delegation's scope that names a verb | The lineage and the verb's identifier or exported name | Yes | [IDENT-14](22-identity-and-delegation.md#acting-for-a-principal), at each use. A new verb is covered only by a scope of every verb |
  | A pattern reference stored anywhere | The plan's hash and its home | It makes an instance of the version the space holds | [DATA-78](05-data-model.md) |
  | A member's role, an invitation, a redemption, a delegation, a consumed claim, and an egress record | Principals and the space | Untouched. None names a plan | [LABEL-52](08-labels-and-policy.md#grants-and-revocation), at each use |
  | The accepted reach | Item identifiers | Yes | FOLLOW-32 |
  | A rule that keeps its identifier | The rule's identifier | Yes, with whoever installed it | VIEW-67, at each firing |

- **FOLLOW-37.** A statement that names a plan by its hash, such as an
  endorsement ([CLIENT-70](09-client-and-rendering.md#trusted-actions))
  and a trust statement
  ([PLAN-59](03-compiler-and-plan.md#plan-identity)), carries to a
  successor only as
  [LABEL-97](08-labels-and-policy.md#observations) says. A release
  statement is a succession statement from the plan of the release before
  to its own, signed by the publisher. It links for a statement whose
  issuer named the publisher for successions. It also links for a
  statement that an owner of the following space issued in that space,
  from the time a follow of the lineage names the publisher, for the
  releases installed while that follow holds. It never links for a
  statement of any other principal: a follow speaks for the space's
  owners and for nobody else.
- **FOLLOW-38.** Three things do not carry. Evidence of a gesture made
  against the plan replaced is refused after the cutover
  ([CLIENT-66](09-client-and-rendering.md#trusted-actions)), because the
  person reviewed the earlier surface. A statement by hash whose issuer
  named nobody for successions holds for its plan alone, until its issuer
  signs another. And no statement carries across two lineages (FOLLOW-50).

### Across spaces and servers

- **FOLLOW-39.** Where the source is on the same server, the `releases`
  view and the material are read from a snapshot, as the follow's issuer
  (XSPACE-4). Nothing is copied but the material of a release that is
  staged.
- **FOLLOW-40.** Where the source is on another server, the `releases`
  view is a mirror under a lease
  ([XSPACE-20](12-across-spaces-and-servers.md#mirrors-and-leases)), which
  exists while a following space on the reading server is in memory
  (XSPACE-26). A retraction reaches a follower as a revocation reaches a
  mirror
  ([Revocation](12-across-spaces-and-servers.md#revocation)), and an
  upgrade under a follow takes no freshness fence.
- **FOLLOW-41.** Material is read between servers by a _material request_
  that names the source space, the lineage, and a hash, and its response
  carries the bytes or the refusal of FOLLOW-7. Both have a byte encoding
  in the `abi` crate
  ([XSPACE-18](12-across-spaces-and-servers.md#messages-between-servers)).
  The reader checks the bytes against the hash before any other use
  ([PLAN-58](03-compiler-and-plan.md#plan-identity)).
- **FOLLOW-42.** A publication whose audience is `everyone` is read by any
  authenticated server with no proof of a viewer. One whose audience is
  `members` is read with the proof of
  [XSPACE-17](12-across-spaces-and-servers.md#messages-between-servers),
  signed for the follow's issuer, which the issuer's client renews. While
  the reading server holds no valid proof, the source is unavailable to
  that follow.
- **FOLLOW-43.** A request for a publication carries the reading server's
  identity, the source space, the lineage, and, for the audience
  `members`, the issuer's proof. It names no following space, no instance,
  and no count. The source's server therefore learns which servers read a
  publication, and for `members` which principals. It records neither in
  the source, and the publisher is shown nothing.
- **FOLLOW-44.** While a source cannot be reached, does not exist, has
  been deleted, or refuses the issuer, the follow's state is
  `unavailable`, and the three stay as distinct as XSPACE-1 keeps them
  except that a deleted source reads as a missing one
  ([SPACE-23](21-spaces-and-membership.md#the-end-of-a-space)). The space
  runs the plan it holds, which needs nothing from the source (LIFE-58).
  A request for the source of a plan with no bundle is unavailable too. An
  owner may record the follow again with another source for the same
  lineage and publisher: statements verify wherever they are read
  (FOLLOW-8).

### Failure and recovery

- **FOLLOW-45.** A crash at any point of staging loses nothing durable. A
  crash during the event's migration or at its cutover recovers to one
  plan or the other (LIFE-8), and the next occasion finds which.
- **FOLLOW-46.** After a restore of a following space from a backup taken
  before a release was installed, the rows and the plan are the earlier
  ones and the follow's installed number, in the monotone plane, is the
  later one ([SERVER-48](11-server-host.md)). The server then installs
  again, in order, each release up to the installed number, whatever the
  mode: the record of the owner's `apply` and the accepted reach were kept
  as well.
- **FOLLOW-47.** An owner who finds a release harmful has these, in order
  of reach. A hold delays every release. The mode `review` installs none
  without an owner. `unfollow` stops every later one. To run earlier
  code, the owner withdraws the follow and saves the earlier release's
  modules with the present lock, which LIFE-56 admits and which is a
  forward upgrade, since there is no downgrade (LIFE-17). Rows are brought
  back by `undo` and `recover` (LIFE-18, LIFE-24). A follow that keeps
  source is what makes the earlier modules available when the source is
  not.
- **FOLLOW-48.** Two occasions at once give one event (FOLLOW-21). An
  owner's `apply` and an upgrade under the follow for one release are one
  ingress identifier where both name the follow, and otherwise the second
  to commit is refused by the revision it read (FOLLOW-22).

### A pattern replaced by another

A change too large for an upgrade is published as a new pattern. This
module specifies the record that says so and nothing that moves a space
from one pattern to the other.

- **FOLLOW-49.** A deprecation (FOLLOW-6) holds a note and, optionally,
  the source and the lineage of another publication. A following space
  shows both to owners in the `follows` view. The note is text for a
  person or an agent to act on. It installs nothing, makes no instance,
  moves no row, and suspends no follow: the deprecated lineage goes on
  running and goes on taking releases.
- **FOLLOW-50.** No statement links plans of two lineages (LABEL-97), so
  nothing of FOLLOW-36 or FOLLOW-37 carries to the pattern a deprecation
  points to. An owner installs it, binds its inputs and sinks, and accepts
  its reach as for any new pattern. How bindings, accepted reach, and
  statements by hash could pass from a pattern to its replacement is an
  open question of this module.

### Views, verbs, and commands

- **FOLLOW-51.** The space instance exports these views beside those of
  [SPACE-16](21-spaces-and-membership.md#the-space-instance) and LIFE-68:

  | View | Rows | Readable by |
  | --- | --- | --- |
  | `publications` | Each publication of the space: the lineage, the publisher, the audience, and the number of its newest release | Owners |
  | `releases` | FOLLOW-7 | The audience |
  | `follows` | Each follow: its parts except the evidence, whether it holds and why not, its state, the staged release with its changes and its difference in reach, each inactive and blocked item, and the deprecation where there is one | Owners |

  A follow's state is one of `current`, `staged`, `waiting`, `blocked`,
  `refused`, `unavailable`, `conflict`, and `suspended`.
- **FOLLOW-52.** The space instance exports these verbs:

  | Verb | Arguments | Admitted from | Effect |
  | --- | --- | --- | --- |
  | `publish` | A release statement, and the audience the first time | An owner who is the publisher, with no `acts-for` link | FOLLOW-4 |
  | `retract`, `deprecate`, `hand-over` | The statement | As `publish` | FOLLOW-6 |
  | `follow` | The source, the lineage, the publisher, the mode, the hold, and whether source is kept | An owner, as a reviewed action | FOLLOW-10 |
  | `unfollow` | A lineage | An owner | FOLLOW-11 |
  | `apply` | A lineage, a release number, and the blocked changes accepted | An owner | FOLLOW-25 |
  | `accept` | A lineage and items of reach | An owner | FOLLOW-32 |

- **FOLLOW-53.** The command line has one command for each verb and each
  view of this module, with the properties LIFE-75 gives every command.
  `publish` builds and signs the statement from the plan the space runs
  and prints the difference in reach before it sends. The inspector shows
  publications, statements, follows, accepted reach, and upgrade records,
  and runs the check of FOLLOW-30.

## Threats

Each row says what limits a threat and what is left. Nothing here is a
claim that a follower is safe from a publisher it chose to follow.

| Threat | What limits it | What remains |
| --- | --- | --- |
| A publisher turns hostile, or its key is taken | A release cannot loosen a label, widen an accepted item, or activate a new one (LIFE-12, FOLLOW-33, FOLLOW-34). A hold, `review`, `unfollow`, and FOLLOW-47. A hand-over suspends every follow (FOLLOW-12) | Within the accepted reach and the declared labels, new handlers and views run in the space. A follower in the mode `auto` with no hold runs them at its next occasion |
| A release reads or sends more | Reach (FOLLOW-31 to FOLLOW-34). A new input has no binding until an owner makes one. A sink's ceiling is checked at every request ([EFFECT-2](10-effects-and-agents.md)) | A release may send, to a sink already bound, other values of the fields already accepted |
| A principal replays, races, or withholds the occasion | No principal sends the event. One ingress identifier for each follow and release (FOLLOW-21). Any occasion serves, an owner's included | A release is installed no sooner than a space's next occasion |
| A server forges an upgrade record | A record admits nothing: the release statement is the publisher's and the follow is the owner's (FOLLOW-29). The inspector checks both (FOLLOW-30) | A server is trusted for the spaces it holds, here as for every event in their logs. Forgery by the holding server is found afterward and not prevented |
| The source's server forges, reorders, or hides a release | Statements are signed by the publisher and chained by digest (FOLLOW-3, FOLLOW-8). `conflict` (FOLLOW-20) | It can withhold the newest releases, which a follower cannot tell from none being published |
| A follower is brought back to an earlier, vulnerable release | Release numbers only rise, and the installed number is in the monotone plane (FOLLOW-20, FOLLOW-46) | A publisher may publish old code as a new release, which is the first row |
| A hold is skipped by a statement dated early | A statement holds no time. The hold runs from the time the source recorded (FOLLOW-5, FOLLOW-22) | A publisher that controls the source's server sets that time |
| Following tells the publisher who follows | FOLLOW-7, FOLLOW-43 | The source's operator sees which servers, and for `members` which principals, read a publication |
| An agent hands a space to a publisher | `follow` is a reviewed action (FOLLOW-10) | An agent with the `owner` role in scope can still `save` and `apply`, as LIFE-59 lets it |
| A revoked device publishes | `publish` needs a session, which a revoked chain does not open (IDENT-20) | A release published before the revocation stands until the publisher retracts it |

## Failure modes this design rules out

| Failure | Prevented by | Found by | Evidence |
| --- | --- | --- | --- |
| Whoever opens an instance first commits its update, as themself, with no check that they may | FOLLOW-21, FOLLOW-27, FOLLOW-30 | T-FOLLOW-6, T-FOLLOW-7 | F-031, F-032 |
| A principal who may read and not write opens an instance, and it stays on old code for them alone | FOLLOW-21: the server submits the event | T-FOLLOW-6 | F-033 |
| An instance nobody opens is never updated, while one beside it is | LIFE-15, FOLLOW-15, FOLLOW-23 | T-FOLLOW-5 | F-021, F-022, F-023 |
| An update gives its successor the predecessor's write authority over every instance in the space, whoever made the update | FOLLOW-28, FOLLOW-37, LIFE-59 | T-FOLLOW-9, T-FOLLOW-10 | F-041, F-042 |
| A field an update adds is owned by whoever updates or writes first | FOLLOW-28, LIFE-6 | T-FOLLOW-7 | F-034 |
| An automatic update is checked against nothing, and a changed contract reaches every reader | FOLLOW-24, LIFE-12 | T-FOLLOW-8 | F-011 |
| An update that the stored data cannot pass is offered again at every open, and the instance never opens | FOLLOW-18, FOLLOW-24 | T-FOLLOW-8 | F-051, F-052 |
| The work of an update at open grows with the stored data, and past a size the update is refused for good | FOLLOW-18, FOLLOW-23, LIFE-8 | T-FOLLOW-5 | F-061, F-062 |
| Two hosts that serve two versions move an instance back and forth | FOLLOW-3, FOLLOW-20 | T-FOLLOW-4 | F-071 |
| A host that states no release time leaves instances on old code and reports nothing | FOLLOW-5, FOLLOW-44, FOLLOW-51 | T-FOLLOW-12 | F-072 |
| A refused update looks the same as an instance that follows | FOLLOW-24, FOLLOW-51 | T-FOLLOW-8 | F-053 |
| State is lost because an update moved a key, and the schema check passed | LIFE-1 to LIFE-5, LIFE-11 | T-LIFE-1, T-LIFE-4 | F-081, F-082, F-083 |
| A failed swap leaves the old code running under a record that names the new | FOLLOW-26, LIFE-13 | T-FOLLOW-13 | F-091 |
| Trust keyed by a code hash is re-pointed by nothing when the code changes, or is carried by a rule the owner never saw | FOLLOW-37, FOLLOW-38, FOLLOW-10 | T-FOLLOW-10 | F-043 |
| A pattern from another space is followed only where its schemas are byte-equal, so it can never change | FOLLOW-24, FOLLOW-31 to FOLLOW-34 | T-FOLLOW-8, T-FOLLOW-9 | F-012 |
| An update's new egress is live at once in every space that takes it | FOLLOW-33, FOLLOW-34 | T-FOLLOW-9 | F-044 |

## Tests

- **T-FOLLOW-1. Statements.** A file of release statements, retractions,
  deprecations, and hand-overs, each with the result the verifier returns,
  is verified by the Rust library and by the TypeScript library with equal
  results. Every refused vector differs from an accepted one in one part:
  the signature, the chain's first issuer, an `acts-for` link in the
  chain, a link that had expired at the recorded time, the number, the
  previous digest, and the lineage (FOLLOW-3, FOLLOW-6, FOLLOW-8).
- **T-FOLLOW-2. Publishing.** An owner publishes a lineage. A `save` alone
  publishes nothing. A `publish` is refused from an owner who is not the
  publisher, from a session with an `acts-for` link, with a statement the
  server would have had to sign, with plans other than those the source
  runs, and with a number or a previous digest that does not continue.
  Two `publish` events in one batch commit one. After an upgrade of the
  source, the material of each earlier release is still read, and `forget`
  is refused. After a hand-over, a statement signed for the first
  publisher is refused (FOLLOW-1, FOLLOW-2, FOLLOW-4, FOLLOW-5, FOLLOW-6).
- **T-FOLLOW-3. Who reads a publication.** With the audience `members`, a
  reader of the source reads `releases` and material, and a principal with
  no role gets a refusal equal in bytes, counts, and fuel to the refusal
  for a lineage with no publication. With `everyone`, any principal reads.
  The source's positions, rows, and views are equal before and after a
  thousand reads from ten following spaces (FOLLOW-7, FOLLOW-43).
- **T-FOLLOW-4. A follow.** `follow` without evidence, from a `writer`,
  and from a session with an `acts-for` link and the widest scope is
  refused. A second `follow` replaces the first and changes the issuer.
  `unfollow` from a second owner commits with no evidence, and the same
  follow does not hold after a recovery to a position before it. A `save`
  and a recompilation of a followed lineage are refused with class `guard`
  and a `check` is not. A follow of a lineage the space lacks installs it
  with the first release. A source that shows another statement for the
  installed number, or none, gives `conflict` and installs nothing, also
  after the source is restored from a backup (FOLLOW-9 to FOLLOW-14,
  FOLLOW-20).
- **T-FOLLOW-5. Occasions and bounded work.** A space with three
  instances of a followed lineage and 100,000 rows is parked while four
  releases are published, one with a transforming migration. Waking it
  sends the first frame and commits an event within the bounds of a space
  with no follow, counted as reads, verifications, and rows migrated
  before the first frame: one read for each source and none of the other
  two. The space then reaches the newest release by at most four events,
  all three instances run each plan after its one event, and no command
  moves one instance alone. A release whose base is the release the space
  runs is reached in one event. No release wakes a parked space. While
  the space is in memory, a release published at the source is staged
  with no client message (FOLLOW-15 to FOLLOW-19, FOLLOW-23).
- **T-FOLLOW-6. One event, no sender.** Ten sessions of ten principals,
  among them a `reader` and a `sender`, wake a space together. One upgrade
  event commits. Its record names none of them, none is sent an outcome
  for it, and each is sent the frames any subscriber is sent. A pending
  event of one of them for a changed verb gets `plan-changed`. Paired
  runs that differ only in which of the ten arrived first write equal
  batch logs. A replay of the log on a server with no network installs
  the same plans (FOLLOW-16, FOLLOW-21, FOLLOW-30).
- **T-FOLLOW-7. Who it acts as.** The upgrade event's acting principal is
  the follow's issuer. Rows it migrates and defaults it writes carry no
  integrity of the issuer: a field that requires the issuer's authorship
  refuses a migration function's write to it. The event makes no binding,
  changes no member, and is refused where it is given evidence. After the
  issuer's role falls to `writer`, the next release is not installed, the
  follow is `suspended`, and a second owner's `follow` resumes it under
  that owner. The check that admits an upgrade is called from one site.
  The upgrade record's signature verifies with the server's key, and a
  record with another server's signature, with a release statement the
  publisher did not sign, or for a follow that the log shows withdrawn is
  reported by the inspector (FOLLOW-12, FOLLOW-27 to FOLLOW-30).
- **T-FOLLOW-8. Modes, holds, and refusals.** Under `auto` with a hold of
  one hour, a release is installed when the clock passes the source's
  recorded time by an hour and not before, whatever a statement was built
  to claim. A release retracted during the hold is not installed, and a
  space that runs it keeps it. Under `review`, nothing is installed until
  `apply`, which records the owner as the acting principal, and `apply`
  on a branch changes the branch alone. A release that one instance's row
  cannot pass is refused: every instance runs the earlier plan, the state
  is `refused` with the class, the source's log is unchanged, and the
  release is not submitted again on the next ten occasions. A later
  release that the row passes is then installed (FOLLOW-22, FOLLOW-24,
  FOLLOW-25, FOLLOW-26).
- **T-FOLLOW-9. Reach.** A release adds a sink, a verb that admits
  senders, a write through a reference, and a rule. Under a follow it is
  installed, and each is inactive: a request to the sink does not leave, a
  `sender` is refused by the verb and a `writer` is not, the write is
  refused at commit, and the rule does not fire. `accept` activates each.
  A second release sends one more field into a bound sink: it is
  `blocked`, the plan does not change, and `apply` with the change named
  installs it. A release that removes a sink is installed. An owner's
  `save` of the same plans accepts every item. The accepted reach is the
  same after a recovery to a position before the `accept`. `check` and
  `publish` report each difference (FOLLOW-31 to FOLLOW-35).
- **T-FOLLOW-10. What carries.** After an upgrade under a follow: each
  instance, row, name, input binding, and sink binding is as before, a
  consumer in a second space still reads, a release that breaks that
  consumer's contract was refused, a delegation whose scope names a verb
  by lineage and name still admits it and does not admit a new verb, and
  a stored pattern reference with the earlier hash makes an instance of
  the new plan. With `successor_trust` on, an endorsement that an owner
  issued in the space holds for the release installed under the follow,
  one that names the publisher for successions holds, and one by a third
  principal that names nobody does not. With it off, none holds until a
  statement names the new hash. Evidence signed against the earlier plan
  is refused after the cutover. After `unfollow`, a later release's
  statement links nothing (FOLLOW-36 to FOLLOW-38).
- **T-FOLLOW-11. Two servers.** Two processes with a socket between them
  and a stated delay. A release published on the first is staged on the
  second within the delay plus a stated bound while a following space is
  in memory, and at the next wake otherwise. The mirror of `releases` is
  released when the last following space parks. A material response whose
  bytes do not hash to the request is discarded. A retraction reaches the
  follower within the lease. Every message between the servers is
  captured: none names a following space or an instance, and for
  `everyone` none names a principal. For `members`, a request without the
  issuer's proof, and one whose proof lapsed, are refused (FOLLOW-39 to
  FOLLOW-43).
- **T-FOLLOW-12. A source that is gone.** With the source unreachable,
  deleted, and refusing the issuer in turn, the following space opens,
  runs its plan, and commits events, the state is `unavailable`, and a
  request for the source of a plan with no bundle is unavailable. A follow
  that keeps source returns the bundle. A follow recorded again with a
  second space that holds copies of the same statements and material
  installs the next release, and one whose statements another principal
  signed installs nothing (FOLLOW-44, FOLLOW-26).
- **T-FOLLOW-13. Crashes and restores.** A kill at each step of staging,
  at each migration batch, and at the cutover recovers to one plan or the
  other, and the next occasion completes the upgrade once. After a restore
  from a backup taken two releases earlier, the space installs both again
  in order under `review` with no new `apply`, and the accepted reach is
  as it was. An owner's `apply` and the follow's event for one release
  commit one upgrade (FOLLOW-45, FOLLOW-46, FOLLOW-48).
- **T-FOLLOW-14. Going back.** After `unfollow`, a `save` of the modules
  of the release before, with the present lock, commits as an upgrade,
  the fields the later release added are retired, and a `recover`
  restores rows. The same `save` while the follow is not withdrawn is
  refused (FOLLOW-47, FOLLOW-13).
- **T-FOLLOW-15. Deprecation.** After a deprecation with a pointer, the
  `follows` view shows the note and the pointer to owners and to no
  `writer`, the lineage still runs and takes a later release, the space
  holds no plan of the lineage pointed to, and a statement that names a
  plan of each lineage links nothing (FOLLOW-49, FOLLOW-50).
- **T-FOLLOW-16. Surfaces.** Each verb and view of FOLLOW-51 and
  FOLLOW-52 has a command that prints canonical addresses and exits with
  the status of its outcome. `publish` prints the difference in reach
  before it sends. The inspector shows a space's publications, follows,
  accepted reach, and upgrade records, equal to what the views return to
  an owner (FOLLOW-51 to FOLLOW-53).

## Interfaces to other modules

- [Lifecycle and migration](13-lifecycle-and-migration.md) defines the
  upgrade this module admits, its refusals, the succession, and the
  revision the event's condition names.
- [Labels and policy](08-labels-and-policy.md) holds the monotone plane,
  the acting principal of an event no session sent (LABEL-99), and
  succession statements (LABEL-97).
- [Data model](05-data-model.md) defines a pattern reference and its home.
- [Effects and agents](10-effects-and-agents.md) and
  [Queries, views, and rules](07-queries-views-and-rules.md) define the
  items of reach and enforce an inactive one.
- [Across spaces and servers](12-across-spaces-and-servers.md) carries
  the `releases` view and the material request.
- [Spaces and membership](21-spaces-and-membership.md) defines the space
  instance, the `owner` role, and evidence for a reviewed verb.
- [Identity and delegation](22-identity-and-delegation.md) defines the
  chain that signs a statement and the session that may not record a
  follow.
- [Surfaces](24-surfaces.md) lists which surface needs which part.

## Rulings needed

Every row is also in
[the tables of module 08](08-labels-and-policy.md#rulings-needed). Each is
built as proposed and marked. The only relaxation among them is LABEL-97,
which stays behind `successor_trust`.

| Item | Proposed here | Alternatives |
| --- | --- | --- |
| The acting principal of an upgrade under a follow | FOLLOW-27: the follow's issuer, with the publisher and the release in the record | The principal whose session was the occasion. A principal that stands for the space. The publisher |
| What a follow conveys | FOLLOW-28: the admission of one kind of event, and no integrity | The issuer's integrity for what the upgrade writes |
| A follow whose issuer is no longer an owner | FOLLOW-12: it is suspended | It goes on, as a member's entry outlives the owner who granted it |
| A release statement as a succession statement, and a follow as naming who states successions | FOLLOW-37, LABEL-97 | Every statement by hash is issued again for every release |
| Who reads a publication and its material | FOLLOW-7: the audience the publisher declared | Whoever may receive the plan in the source (LABEL-96) |
| What a follower's read tells the source | FOLLOW-43, under the ruling that a subscription across spaces is a flow to the source | A read that names the following space, so a publisher can count followers |
| The accepted reach as consent that only an owner gives | FOLLOW-32 to FOLLOW-34 | A follow that accepts every later reach. Every increase blocks |

## Open questions

- **Passing grants to a replacement pattern.** FOLLOW-50 carries nothing
  across lineages. A statement by which a publisher says that one lineage
  replaces another, with a map from the earlier identifiers to the later,
  would let bindings and accepted reach pass. It would also let a
  publisher turn trust in one pattern into trust in any other, since no
  lock ties the two. What an owner would have to review for that, and
  whether forwarding verbs and derived views of the earlier data are
  wanted beside it, is not designed.
- **A lineage that arrives by a pattern reference.** FOLLOW-14 gives it
  no follow, so a kind of row that members bring into a room is updated
  only after an owner follows it. Whether an owner may state once that
  every such lineage follows the publisher its home names is the owner's
  to decide. It trusts publishers the owner has not seen.
- **Whether `follow` needs a gesture.** FOLLOW-10 makes it a reviewed
  action, so a service that sets up a space for a person cannot make the
  space follow. The alternative admits it from any owner's session with no
  `acts-for` link.
- **A follow that accepts every reach.** A deployment may want its own
  system patterns to add a rule or a sink with nobody asked. FOLLOW-33
  and FOLLOW-34 never do that. A part of a follow that accepts every later
  reach would, and makes the publisher as trusted as an owner.
- **Releases for more than one execution profile.** A statement names one
  set of plans. A publisher that serves followers on two formats or
  profiles (PLAN-13) publishes two releases in turn, and a follower that
  cannot run one is refused (LIFE-12) until the next. Whether a statement
  should name a set of plans for each profile is not decided.
- **Waking a space for a release.** FOLLOW-17 wakes none, so a space that
  nobody opens keeps code with a known defect until it is opened. An
  operator's command that wakes the followers of a publication on its
  server would bound that, and its cost grows with the number of spaces.
- **A relay.** FOLLOW-44 lets a follow name another space that holds the
  same statements. How statements and material get there, and whether
  that is the place where patterns are published and found, is the open
  question of
  [Lifecycle and migration](13-lifecycle-and-migration.md#open-questions).
- **The viewer's proof for a follow.** FOLLOW-42 uses the proof of
  XSPACE-17, which is a parked row. How long such a proof may live when
  no client of the issuer is connected is not decided, and a follow of a
  `members` publication on another server stops reading when it lapses.
- **The numbers.** The least hold a deployment accepts, the default hold,
  and how long a staged release is kept in memory have no default.
