# Releases and following

Module 25 of [the runtime](README.md). It specifies how a new
version of a pattern reaches the spaces that run it: how a version is
published as a release, how a space follows a publisher's releases, which
event applies a release and which principal it acts as, what a release
brings with it, and what carries from a plan to its successor or to a
pattern that replaces it. Review it with knowledge of pattern updates, of
capability delegation, and of the Contextual Flow Control specification's
rules on the acting principal and on trust in code.
[Updating patterns and updating the runtime](../../common/concepts/updating-patterns-and-the-runtime.md)
says how this differs from an update of the runtime.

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
decides is a row of [Rulings needed](#rulings-needed). The owner has ruled
on some, and the others are built as proposed.

A space's own instances need nothing from this module to stay together: all
instances of a lineage in a space run one plan, and one event moves them
(LIFE-15). Following is between spaces.

## Design

### Four parties

| Party | Who it is | What it decides |
| --- | --- | --- |
| The publisher | The principal that publishes a lineage's releases, from the space that holds its source | Which plan is the next version |
| An owner of the following space | Any principal with the `owner` role there ([SPACE-12](21-spaces-and-membership.md#members-and-roles)) | Whether the space follows, and in which mode |
| The issuer of a follow | The owner whose event recorded the follow | Nothing more. Upgrades under the follow act as this principal, whatever role it holds later |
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
  publishing client builds and signs it. At startup the deployment acts as
  that client for its own system patterns (CONN-3). It publishes each changed
  plan with source to everyone. The receiving space checks these statements
  like any other. It builds and signs no evidence it then verifies
  ([LABEL-25](08-labels-and-policy.md#the-acting-principal-and-evidence)).
  A system pattern that does not compile over its installed lock, or whose
  save is refused, keeps its installed version, and the deployment serves. It
  logs the reason, and `/health` names the pattern and the rule that refused
  it. The start fails if a pattern without an installed version cannot be
  installed, if a release cannot be published, or if the storage fails.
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
  | Deprecation, with a note, an optional pointer, and an optional replacement map | `deprecate` | FOLLOW-49, FOLLOW-56 |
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
  | Issuer | The owner that was the acting principal of the `follow` that recorded it |
  | Mode | `auto` or `review` |
  | Hold | The time a release waits before `auto` installs it |
  | Keeps source | Whether each release's bundle is copied where the publication offers it |
  | Installed | The highest release number installed under it, and that release's statement digest |
  | Recorded by | The position of the `follow` event, and the delegate where its session acted for the issuer ([IDENT-16](22-identity-and-delegation.md#acting-for-a-principal)) |

  A space has at most one follow of a lineage that is not withdrawn. A
  follow covers a lineage in a space and never one instance (LIFE-15).
- **FOLLOW-10.** The verb `follow` of the space instance records a follow.
  It is admitted from an owner and needs no evidence of a gesture. The
  owner ruled this. A session with an `acts-for` link records one where
  the `owner` role and the verb are within its scope
  ([IDENT-14](22-identity-and-delegation.md#acting-for-a-principal)), so
  an agent does, and the command line does whether or not its input is a
  terminal. The command line's `follow` prints, before it sends, the
  source, the lineage, the publisher, the mode, the hold, that the
  publisher's later releases will be installed whole with no owner
  present (FOLLOW-32), that this goes on after the issuer leaves the
  space (FOLLOW-12), and what the source's server learns (FOLLOW-43). A
  surface that offers `follow` to a person shows the same. A `follow` for
  a lineage that has a follow replaces it, and its acting principal
  becomes the issuer. Tying a follow that an agent records to what the
  person asked for is the direction the owner set and is not specified
  here ([Open questions](#open-questions)).
- **FOLLOW-11.** The verb `unfollow` withdraws a follow. It is admitted
  from any owner and needs no evidence. A withdrawn follow never holds
  again. The lineage keeps the plan it runs, and a `save` to it is
  admitted again as LIFE-59 says.
- **FOLLOW-12.** A follow _holds_ while it is not withdrawn and no
  hand-over has changed the publication's publisher. Both are tested at
  every use and never remembered. The issuer's present role is not tested.
  The owner ruled this: a follow is the space's record once an owner has
  made it, and it goes on when that owner is demoted or leaves. Any owner
  withdraws it (FOLLOW-11) or replaces it (FOLLOW-10). The surface of a
  `revoke` that removes or demotes an owner
  ([SPACE-18](21-spaces-and-membership.md#the-space-instance)) shows the
  follows that owner recorded, and the `follows` view shows each issuer's
  present role. A follow that does not hold is _suspended_: nothing is
  installed under it, the cause is shown to owners (FOLLOW-51), and an
  owner's `follow` replaces it. A hand-over suspends every follow of the
  publication, so no space follows a principal its owner did not name.
- **FOLLOW-13.** While a lineage has a follow that is not withdrawn, a
  `save` to it and a recompilation that an owner asks for (LIFE-61) are
  refused with class `guard`, naming the follow. A `save` with `check`
  (LIFE-67) is not. The source of a followed lineage therefore changes only
  by a release. A recompilation of that same source for a runtime update
  (LIFE-90) is not refused and needs no release. An owner
  who wants to change the source withdraws the follow, or saves a copy
  (LIFE-57), which starts a lineage that follows nothing.
- **FOLLOW-14.** A follow may be recorded for a lineage the space does not
  hold. The first release installed under it installs the lineage, as the
  first case of LIFE-56. A lineage that a space installed because an
  instance was made from a pattern reference
  ([DATA-72](05-data-model.md)) has no follow until an owner records one,
  for that lineage or by a standing follow (FOLLOW-55).
- **FOLLOW-55.** A _standing follow_ is a record in the monotone plane of
  a space, made by the verb `follow` with no lineage. It is admitted as
  FOLLOW-10 says, and the command line prints that every pattern a member
  brings in by a reference will take its publisher's later releases. It
  holds an issuer, a mode, a hold, and whether source is kept. While it is
  not withdrawn, the installation of a lineage from a pattern reference
  (DATA-72) records, in the same transaction, a follow of that lineage:
  its issuer is the standing follow's issuer, its source is the
  reference's home, and its publisher is the publisher of the home's
  publication of that lineage. Where the home has no publication of the
  lineage that the issuer may read, the lineage gets no follow. When a
  standing follow is recorded, each lineage the space already installed
  from a pattern reference, and that has no follow, gets one the same way.
  Such a follow is a follow in every other respect, and `unfollow` of the
  lineage withdraws it alone. The owner ruled that an owner may state
  this once. It lets a member choose a publisher that the space then
  follows. What a member may bring in by a reference at all is decided
  where DATA-72 decides it.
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
  issuer, shared by its following spaces. A parked space holds none, and
  no release by itself wakes a space. The operator's command of FOLLOW-54
  does. A space does not park between an occasion and the end of the look
  that it asks for, nor while a migration of FOLLOW-23 runs or a further
  release can be installed at once. A release that waits for its hold or
  for an owner does not keep a space loaded, and neither does a source
  that cannot be read. A migration that a crash ends starts again at the
  next occasion, and until its event commits every instance runs the plan
  it ran.
- **FOLLOW-54.** Parking writes to the directory, beside the space's
  `next_due` ([SERVER-31](11-server-host.md#the-directory)), the source
  and the lineage of each follow of the space that holds. An operator's
  command of the server host names a source and a lineage and wakes each
  space on that server that follows it, as the timer wakes a space whose
  time has come, and no more at once than the configured workers. A wake
  is an occasion and nothing more. The release is installed by the event
  of FOLLOW-21 under the space's own follow, the operator is no principal
  of that event and is named in no record of it, and a space with nothing
  to install parks again. The owner ruled that an operator may do this.
  The command reaches the spaces of one server. The operator of a
  source's server learns no follower on another server (FOLLOW-43), so
  each server's operator runs it for its own spaces. The reply counts the
  followers on this server in each state of FOLLOW-51 and names no space.
  It reports success only if every one of them is `current`, and it counts
  apart those whose upgrades had not ended and those the server could not
  open. A space that moved to another host is not counted.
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
  derived from the follow's identifier, the release's number, and the
  lineage's revision that was read when the release was staged
  (LIFE-64). Any number of occasions that staged against one revision
  therefore give one event, and a second submission returns the recorded
  outcome
  ([CALL-8](20-invocation-and-outcomes.md#the-states-of-an-event)). A
  release staged again after the revision changed is a new event. The
  event holds the statements it relied on and the material, and the batch
  log records them, so a replay installs the release with no source and no
  network (LIFE-55).
- **FOLLOW-22.** Under the mode `auto` the event is admitted where, at its
  commit, the follow holds (FOLLOW-12), the release is not retracted in
  the source's state as the space last read it, the hold has passed since
  the time the source recorded for the release, the lineage's revision is
  the one read when the release was staged (LIFE-64). Under `review` no
  event is submitted until an owner sends `apply`.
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
- **FOLLOW-25.** The verb `apply` takes a lineage and a release number. It
  is admitted from an owner, with or without a follow. It installs the
  staged release as that owner's own upgrade: the owner is the acting
  principal, and LIFE-59 admits it. It may name a branch (LIFE-70), which
  is how a release is rehearsed before it is installed (LIFE-16).
- **FOLLOW-26.** The event's transaction raises the follow's installed
  number, writes the link of the succession
  ([LIFE-62](13-lifecycle-and-migration.md#saving-a-pattern)), and writes
  the upgrade record of FOLLOW-29. Where the follow keeps source and the
  statement names a bundle, the bundle is stored with its source record.
  The server compares the two afterwards
  ([LIFE-97](13-lifecycle-and-migration.md#saving-a-pattern)).
  Otherwise the plan is installed with no bundle (LIFE-58), and its source
  is requested from the source space.

### Which principal an upgrade under a follow acts as

- **FOLLOW-27.** The acting principal of an upgrade event that a follow
  admits is the follow's issuer. The owner ruled this. The decision of
  LIFE-59 admits an upgrade that brings new source in two cases and no
  other: its acting principal is an owner, or it is the event of FOLLOW-21
  and FOLLOW-22 holds. Both cases are decided in the one place LIFE-60
  names. The issuer is the acting principal also after it has left the
  space or holds a lesser role there (FOLLOW-12). The follow admits the
  event, and the acting principal says whose decision the follow was.
- **FOLLOW-28.** A follow conveys the admission of that event and nothing
  else. The event runs no handler. It writes rows only through migration
  functions and defaults, which carry no principal's integrity (LIFE-6,
  LIFE-7). It makes no binding, changes no member, carries no evidence of
  a gesture, takes no reviewed action, and issues no delegation. No
  session's principal, role, or access comes from a follow. The publisher
  holds no role and reads nothing in the following space because of one,
  and an issuer that has left the space is sent nothing about the event
  and reads nothing through it.
- **FOLLOW-29.** The event writes an _upgrade record_: the space, the
  lineage, the follow's identifier, the issuer, the publisher, the
  release's number and statement digest, the hashes of the plan replaced
  and the plan installed, the difference in reach between the two
  (FOLLOW-33), the position, and the server's identifier, signed with the
  server's key
  ([XSPACE-16](12-across-spaces-and-servers.md#messages-between-servers)).
  It is part of the succession (LIFE-62), readable where the succession
  is. It states which server installed which release under which follow.
  It is no proof that the issuer agreed: the `follow` event in the space's
  log is, and a server's signature admits nothing by itself.
- **FOLLOW-30.** The inspector checks each link of a succession that a
  follow admitted: the server's signature, the release statement against
  the follow's publisher, the plan's hash against the statement, unless
  the link records that the server compiled the release's bundle itself
  (LIFE-90), and that the space's log holds the follow, holding, before
  the link. It reports a link that fails any of these. The session whose
  message was the occasion is not recorded with the event, is sent no
  outcome for it, and is sent what every subscriber is sent when a plan
  changes (LIFE-14).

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
| Ends when | It expires or is revoked | It is withdrawn or the publisher changes. It does not end when its issuer leaves |

An upgrade under a follow is the narrower of the two. A session that acts
for a principal writes rows with that principal's integrity, which is why
[Identity and delegation](22-identity-and-delegation.md#open-questions)
keeps open an agent that acts as itself. An upgrade writes no such row, so
attribution is carried whole by the record and no policy has to tell the
two apart.

### What a release may add

A release under a follow is installed whole. The owner ruled this: an
owner who follows a publisher trusts that publisher for the lineage's code
as the owner trusts their own `save`. What a release adds past its own
rows is computed, recorded, and shown, and none of it is held back.

- **FOLLOW-31.** The _reach_ of a plan is computed by the core from the
  verified plan, and each item is named by its permanent identifier:

  | Item | What is compared |
  | --- | --- |
  | A sink the plan declares | The fields that can flow into a request to it ([EFFECT-7](10-effects-and-agents.md)) |
  | A verb that admits senders | That it does ([SHARE-22](23-sharing-and-invitations.md#sending-without-reading)) |
  | A reference the plan writes through | The fields it writes ([LABEL-45](08-labels-and-policy.md#writes-through-a-reference)) |
  | A rule | The relations its trigger reads, the principal it runs as, its budget, and its mode ([Queries, views, and rules](07-queries-views-and-rules.md)) |

- **FOLLOW-32.** An upgrade under a follow puts the whole reach of the
  plan it installs in force at the cutover, as an owner's upgrade does. No
  item is installed without effect, and no release waits because its
  reach grew. The follow is the owner's consent to the publisher's later
  reach, and the surface of `follow` says so (FOLLOW-10). The mode
  `review` is how an owner keeps that decision for each release.
- **FOLLOW-33.** The difference in reach between the plan replaced and
  the plan installed is written in the upgrade record (FOLLOW-29). The
  `follows` view shows it to owners for the staged release before it is
  installed and for each release installed. A hold (FOLLOW-9) is the time
  in which an owner can read it and act.
- **FOLLOW-34.** What limits every upgrade limits this one. A loosened
  label, an incompatible type, and a broken consumer are refused
  (LIFE-12). A sink the release declares sends nothing until a binding
  exists for it ([EFFECT-1](10-effects-and-agents.md)), an input reads
  nothing until it is bound, and an upgrade under a follow makes neither
  binding (FOLLOW-28). A sink's ceiling is checked at every request
  ([EFFECT-2](10-effects-and-agents.md)). A rule the release adds is
  checked at each firing
  ([VIEW-67](07-queries-views-and-rules.md)), with the follow in the
  place of whoever installed it: the check on the installer passes while
  the follow is not withdrawn, and the check on the principal the rule
  runs as is unchanged. An `unfollow` makes the owner who sent it the
  installer of each rule that the follow's releases installed. The owner
  ruled this.
- **FOLLOW-35.** A `save` with `check`, and `publish`, report the
  difference in reach between the release before and the plan offered. An
  incompatible type and a broken consumer are refused for every upgrade
  (LIFE-12), an owner's included, and so is a loosened label where the
  upgrade brings new source. For an owner's save, a label counts as
  loosened only where the source did it (LIFE-96). None of them is reach.

### What carries to a successor

Whatever names a pattern names it by one of three things: a permanent
identifier of the lineage, the space's own record, or the hash of a plan.
The first two carry through every upgrade. The third carries through a
recompilation of the same bundle (LABEL-126), and otherwise only by a
statement.

- **FOLLOW-36.** What is kept by identifier or in the space's record
  carries through an upgrade under a follow as it does through an owner's
  (LIFE-11), with the check named:

  | What | Named by | Carries | Check |
  | --- | --- | --- | --- |
  | An instance, its rows, its state, its address, and a name bound to it | The instance's identifier | Yes | LIFE-11 |
  | A binding of an input, and an override | The instance and the input's identifier | Yes | The contract, at the upgrade ([XSPACE-37](12-across-spaces-and-servers.md#contracts-at-binding)) |
  | A binding of a sink | The sink's identifier | Yes. The fields that flow into it may be more (FOLLOW-32) | The sink's ceiling, at each request (EFFECT-2) |
  | A consumer bound to an export, in this space or another, and a lease on it | The export's identifier | Yes | The contract. An upgrade that breaks it is refused (LIFE-12), and a follow never upgrades the consumer |
  | A verb reference, and a delegation's scope that names a verb | The lineage and the verb's identifier or exported name | Yes | [IDENT-14](22-identity-and-delegation.md#acting-for-a-principal), at each use. A new verb is covered only by a scope of every verb |
  | A pattern reference stored anywhere | The plan's hash and its home | It makes an instance of the version the space holds | [DATA-78](05-data-model.md) |
  | A member's role, an invitation, a redemption, a delegation, a consumed claim, and an egress record | Principals and the space | Untouched. None names a plan | [LABEL-52](08-labels-and-policy.md#grants-and-revocation), at each use |
  | A rule that keeps its identifier | The rule's identifier | Yes, with whoever installed it, or the follow (FOLLOW-34) | VIEW-67, at each firing |

- **FOLLOW-37.** A statement that names a plan by its hash, such as an
  endorsement ([CLIENT-70](09-client-and-rendering.md#trusted-actions))
  and a trust statement
  ([PLAN-59](03-compiler-and-plan.md#plan-identity)), carries through a
  recompilation as [LABEL-126](08-labels-and-policy.md#observations) says,
  and to any other successor only as
  [LABEL-97](08-labels-and-policy.md#observations) says. A release
  statement is a succession statement from the plan of the release before
  to its own, signed by the publisher. It links for a statement whose
  issuer named the publisher for successions. It also links for a
  statement that an owner of the following space issued in that space,
  from the time a follow of the lineage names the publisher, for the
  releases installed while that follow holds. It never links for a
  statement of any other principal: a follow speaks for the space's owners
  and for nobody else.
- **FOLLOW-38.** Three things do not carry. Evidence of a gesture made
  against the plan replaced is refused after the cutover
  ([CLIENT-66](09-client-and-rendering.md#trusted-actions)), because the
  person reviewed the earlier surface. A statement by hash whose issuer
  named nobody for successions holds for its plan and those that a
  recompilation of the same bundle put in its place (LABEL-126), until its
  issuer signs another. And no statement carries across two lineages
  except by a replacement map (FOLLOW-58).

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
  that follow. A follow of such a publication whose issuer no longer
  opens the space is therefore unavailable once the proof lapses, until
  an owner records the follow again.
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
  mode: the record of the owner's `apply` was kept as well. Where a record
  names a plan that the server had compiled from the release before (LIFE-90),
  the server installs that plan first. It keeps such plans for this.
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
  owner's `apply` is the owner's own event with its own identifier, also
  for a release that an event under the follow was refused for, so it
  runs the upgrade again and never returns that refusal. Where an `apply`
  and an event under the follow are queued for one release, the second
  to commit is refused by the revision it read (FOLLOW-22).

### A pattern replaced by another

A change too large for an upgrade is published as a new pattern. This
module specifies the record that says so and how grants pass to the
replacement. It specifies nothing that moves an instance or a row from one
pattern to the other.

- **FOLLOW-49.** A deprecation (FOLLOW-6) holds a note and, optionally,
  the source and the lineage of another publication. A following space
  shows both to owners in the `follows` view. The note is text for a
  person or an agent to act on. Without a replacement map (FOLLOW-56) a
  deprecation installs nothing. With or without one it makes no instance,
  moves no row, and suspends no follow: the deprecated lineage goes on
  running and goes on taking releases.
- **FOLLOW-50.** Without a replacement map, nothing of FOLLOW-36 or
  FOLLOW-37 carries to the pattern a deprecation points to. An owner
  installs it and binds its inputs and sinks as for any new pattern.
- **FOLLOW-56.** A deprecation may hold a _replacement map_. The owner
  ruled that this statement is wanted. The map names the replacement's
  source, lineage, and publisher, the number of one of its releases, and
  pairs of identifiers: a sink of the deprecated lineage with a sink of
  the replacement, and a verb with a verb. It is part of the deprecation
  statement, so the deprecated lineage's publisher signs it (FOLLOW-8).
  `deprecate` refuses a map that names an identifier neither plan
  declares, or that pairs a sink with a verb.
- **FOLLOW-57.** In a space that follows the deprecated lineage, a
  replacement map takes effect as a release does: by one event that the
  server submits, with the follow's issuer as its acting principal,
  admitted under the conditions of FOLLOW-22, with an ingress identifier
  derived from the follow's identifier, the statement's digest, and the
  revision read, as FOLLOW-21 derives a release's. It
  takes effect this way only where the replacement's publisher is the
  follow's publisher and the mode is `auto`. Otherwise it waits for an
  owner's `apply`. A publisher that an owner follows can already put any
  code in a release of the followed lineage (FOLLOW-32), so a map that
  this publisher signs gives it nothing more in that space. The owner
  ruled this requirement and the next.
- **FOLLOW-58.** The event installs the replacement's lineage where the
  space lacks it (FOLLOW-14), and records a follow of it with the issuer,
  the mode, the hold, and the keeping of source of the follow of the
  deprecated lineage. It passes what this table lists, for the pairs of
  the map, and nothing else:

  | Granted for the deprecated lineage | Holds for the replacement | Check |
  | --- | --- | --- |
  | A binding of a sink | The paired sink is bound to the same concrete sink | The sink's ceiling, at each request (EFFECT-2) |
  | A delegation's scope that names a verb | It admits the paired verb, and no verb without a pair | [IDENT-14](22-identity-and-delegation.md#acting-for-a-principal), at each use |
  | A statement that names a plan by its hash | The deprecation is a succession statement from the plan of the deprecated lineage's newest release to the plan of the replacement's release it names, with the limits of FOLLOW-37 | [LABEL-97](08-labels-and-policy.md#observations), behind `successor_trust` |

  The space may run a plan that its server compiled from that newest release
  (LIFE-99). The map then takes effect in the same way, and the link still
  starts at the release's plan. A space that has not installed the newest
  release installs it first, also if its server's plan is the same as that
  release's.

  A binding of a sink passes only if it names the release's plan. One that
  names the server's plan does not, so the operator binds the paired sink. This
  limit ends when a binding no longer names a plan (change 6.1 of [this
  plan](../../plans/runtime-layers/README.md)).

  A binding of an input, a consumer of an export, a name, and a stored
  pattern reference belong to an instance or name a plan of the
  deprecated lineage, and none passes. Evidence of a gesture never passes
  (FOLLOW-38).

### Views, verbs, and commands

- **FOLLOW-51.** The space instance exports these views beside those of
  [SPACE-16](21-spaces-and-membership.md#the-space-instance) and LIFE-68:

  | View | Rows | Readable by |
  | --- | --- | --- |
  | `publications` | Each publication of the space: the lineage, the publisher, the audience, and the number of its newest release | Owners |
  | `releases` | FOLLOW-7 | The audience |
  | `follows` | Each follow: its parts, its issuer's present role, whether it holds and why not, its state, the staged release with its changes and its difference in reach, the difference in reach of each release installed, the deprecation and its replacement map where there is one, and the standing follow where there is one | Owners |

  A follow's state is one of `current`, `staged`, `waiting`, `refused`,
  `unavailable`, `conflict`, and `suspended`.
- **FOLLOW-52.** The space instance exports these verbs:

  | Verb | Arguments | Admitted from | Effect |
  | --- | --- | --- | --- |
  | `publish` | A release statement, and the audience the first time | An owner who is the publisher, with no `acts-for` link | FOLLOW-4 |
  | `retract`, `deprecate`, `hand-over` | The statement | As `publish` | FOLLOW-6 |
  | `follow` | The source, the lineage, the publisher, the mode, the hold, and whether source is kept. With no lineage: the mode, the hold, and whether source is kept | An owner | FOLLOW-10, FOLLOW-55 |
  | `unfollow` | A lineage, or the standing follow | An owner | FOLLOW-11 |
  | `apply` | A lineage and a release number, or a lineage and a deprecation that holds a replacement map | An owner | FOLLOW-25, FOLLOW-57 |

- **FOLLOW-53.** The command line has one command for each verb and each
  view of this module, with the properties LIFE-75 gives every command.
  `publish` builds and signs the statement from the plan the space runs
  and prints the difference in reach before it sends. The inspector shows
  publications, statements, follows, and upgrade records, and runs the
  check of FOLLOW-30. The command of FOLLOW-54 is the server host's and
  an operator's. It is a verb of no space.

## Threats

Each row says what limits a threat and what is left. Nothing here is a
claim that a follower is safe from a publisher it chose to follow.

| Threat | What limits it | What remains |
| --- | --- | --- |
| A publisher turns hostile, or its key is taken | A release cannot loosen a label or break a consumer (LIFE-12). It binds no sink and no input, changes no member, and writes with no principal's integrity (FOLLOW-28, FOLLOW-34). Each release's difference in reach is recorded and shown (FOLLOW-33). A hold, `review`, `unfollow`, and FOLLOW-47. A hand-over suspends every follow (FOLLOW-12) | By the owner's ruling a release is installed whole, so a publisher is trusted for the lineage's code as an owner is. New handlers, views, verbs that admit senders, rules, and more fields into a sink already bound all run at a follower's first occasion after the hold |
| A release reads or sends more | A new sink and a new input have no binding until an owner makes one (FOLLOW-34). A sink's ceiling is checked at every request ([EFFECT-2](10-effects-and-agents.md)). The difference is recorded and shown (FOLLOW-33) | A release may send more fields to a sink already bound, within the sink's ceiling |
| A principal replays, races, or withholds the occasion | No principal sends the event. One ingress identifier for each follow, release, and revision staged against (FOLLOW-21). Any occasion serves, an owner's included | A release is installed no sooner than a space's next occasion |
| A server forges an upgrade record | A record admits nothing: the release statement is the publisher's and the follow is the owner's (FOLLOW-29). The inspector checks both (FOLLOW-30) | A server is trusted for the spaces it holds, here as for every event in their logs. Forgery by the holding server is found afterward and not prevented |
| The source's server forges, reorders, or hides a release | Statements are signed by the publisher and chained by digest (FOLLOW-3, FOLLOW-8). `conflict` (FOLLOW-20) | It can withhold the newest releases, which a follower cannot tell from none being published |
| A follower is brought back to an earlier, vulnerable release | Release numbers only rise, and the installed number is in the monotone plane (FOLLOW-20, FOLLOW-46) | A publisher may publish old code as a new release, which is the first row |
| A hold is skipped by a statement dated early | A statement holds no time. The hold runs from the time the source recorded (FOLLOW-5, FOLLOW-22) | A publisher that controls the source's server sets that time |
| Following tells the publisher who follows | FOLLOW-7, FOLLOW-43 | The source's operator sees which servers, and for `members` which principals, read a publication |
| An owner records a follow and is then removed | Any owner withdraws or replaces a follow, the surface that removes an owner shows the follows that owner recorded, and the removed principal gets nothing from it (FOLLOW-12, FOLLOW-28) | By the owner's ruling the follow goes on. A publisher that a removed owner chose installs releases until another owner withdraws the follow |
| A member brings in a pattern whose publisher is hostile, under a standing follow | Only an owner records a standing follow (FOLLOW-55). `unfollow` of the lineage. What DATA-72 lets a member bring in | Later releases of that pattern are installed with no owner having seen its publisher |
| A publisher maps the grants of a trusted pattern onto another pattern | Only the followed publisher's map takes effect with no owner, and that publisher could put the same code in a release (FOLLOW-57). What passes is the table of FOLLOW-58 | A sink binding and an owner's statement made for one pattern hold for a pattern the owner has not seen |
| An operator wakes spaces to force a release | A wake is an occasion and installs only what the space's own follow admits (FOLLOW-54) | An operator decides when the cost of a wake is paid, as it decides when a server restarts |
| An agent hands a space to a publisher | The agent's delegation has to hold the `owner` role and the verb `follow` in its scope (IDENT-14). The follow records the delegate (FOLLOW-9), shows in the `follows` view, and is withdrawn by any owner | By the owner's ruling an agent with that scope makes a space follow any publisher, whose releases are then installed whole. An agent with the `owner` role in scope can also `save` and `apply`, as LIFE-59 lets it. Tying the follow to what the person asked for is not specified |
| A revoked device publishes | `publish` needs a session, which a revoked chain does not open (IDENT-20) | A release published before the revocation stands until the publisher retracts it |

## Failure modes this design rules out

| Failure | Prevented by | Found by | Evidence |
| --- | --- | --- | --- |
| Whoever opens an instance first commits its update, as themself, with no check that they may | FOLLOW-21, FOLLOW-27, FOLLOW-30 | T-FOLLOW-6, T-FOLLOW-7 | F-031, F-032 |
| A principal who may read and not write opens an instance, and it stays on old code for them alone | FOLLOW-21: the server submits the event | T-FOLLOW-6 | F-033 |
| An instance nobody opens is never updated, while one beside it is | LIFE-15, FOLLOW-15, FOLLOW-23, FOLLOW-54 | T-FOLLOW-5 | F-021, F-022, F-023 |
| An update gives its successor the predecessor's write authority over every instance in the space, whoever made the update | FOLLOW-28, FOLLOW-37, LIFE-59 | T-FOLLOW-7, T-FOLLOW-10 | F-041, F-042 |
| A field an update adds is owned by whoever updates or writes first | FOLLOW-28, LIFE-6 | T-FOLLOW-7 | F-034 |
| An automatic update is checked against nothing, and a changed contract reaches every reader | FOLLOW-24, LIFE-12 | T-FOLLOW-8 | F-011 |
| An update that the stored data cannot pass is offered again at every open, and the instance never opens | FOLLOW-18, FOLLOW-24 | T-FOLLOW-8 | F-051, F-052 |
| The work of an update at open grows with the stored data, and past a size the update is refused for good | FOLLOW-18, FOLLOW-23, LIFE-8 | T-FOLLOW-5 | F-061, F-062 |
| Two hosts that serve two versions move an instance back and forth | FOLLOW-3, FOLLOW-20 | T-FOLLOW-4 | F-071 |
| A host that states no release time cannot move an instance that runs a release with a stated time, and nothing reports that it stayed on old code | FOLLOW-5, FOLLOW-44, FOLLOW-51 | T-FOLLOW-12 | F-072 |
| A refused update looks the same as an instance that follows | FOLLOW-24, FOLLOW-51 | T-FOLLOW-8 | F-053 |
| State is lost because an update moved a key, and the schema check passed | LIFE-1 to LIFE-5, LIFE-11 | T-LIFE-1, T-LIFE-4 | F-081, F-082, F-083 |
| A failed swap leaves the old code running under a record that names the new | FOLLOW-26, LIFE-13 | T-FOLLOW-13 | F-091 |
| Trust keyed by a code hash is re-pointed by nothing when the code changes, or is carried by a rule the owner never saw | FOLLOW-37, FOLLOW-38, FOLLOW-10 | T-FOLLOW-10 | F-043 |
| A pattern from another space is followed only where its schemas are byte-equal, so it can never change | FOLLOW-24, FOLLOW-31 to FOLLOW-34 | T-FOLLOW-8, T-FOLLOW-9 | F-012 |
| A later version changes what a pattern sends or admits, and nothing computes, records, or shows the change, and no time is left for an owner to act | FOLLOW-22, FOLLOW-31, FOLLOW-33, FOLLOW-34 | T-FOLLOW-8, T-FOLLOW-9 | F-044 |
| A pattern is replaced by another, and every grant made for it has to be made again by hand | FOLLOW-56 to FOLLOW-58 | T-FOLLOW-15 | F-102 |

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
- **T-FOLLOW-4. A follow.** `follow` from a `writer` is refused. With no
  evidence, `follow` commits from an owner's session, from the command
  line with its input not a terminal, and from a session with an
  `acts-for` link whose scope holds the `owner` role and the verb, and
  the record of the last names the delegate. From such a session whose
  scope does not hold the verb it is refused. The command prints what
  FOLLOW-10 lists before it sends. A second `follow` replaces the first
  and changes the issuer.
  `unfollow` from a second owner commits with no evidence, and the same
  follow does not hold after a recovery to a position before it. A `save`
  and an owner's recompilation of a followed lineage are refused with
  class `guard`
  and a `check` is not. A follow of a lineage the space lacks installs it
  with the first release. A source that shows another statement for the
  installed number, or none, gives `conflict` and installs nothing, also
  after the source is restored from a backup. With a standing follow that
  an owner recorded, a lineage that a `writer` brings in by a pattern
  reference gets a follow with that owner as its issuer and the home's
  publisher as its publisher, a lineage whose home has no publication
  gets none, and `unfollow` of the one lineage withdraws that follow
  alone (FOLLOW-9 to FOLLOW-14, FOLLOW-20, FOLLOW-55).
- **T-FOLLOW-5. Occasions and bounded work.** A space with three
  instances of a followed lineage and 100,000 rows is parked while four
  releases are published, one with a transforming migration. Waking it
  sends the first frame and commits an event within the bounds of a space
  with no follow, counted as reads, verifications, and rows migrated
  before the first frame: one read for each source and none of the other
  two. The space then reaches the newest release by at most four events,
  all three instances run each plan after its one event, and no command
  moves one instance alone. A release whose base is the release the space
  runs is reached in one event. No release by itself wakes a parked
  space. The operator's command for the publication wakes each space on
  the server that follows it and no other, no more at once than the
  configured workers. Each installs the release under its own follow,
  with a record that names no operator, and a space with nothing to
  install parks again. While the space is in memory, a release published
  at the source is staged with no client message (FOLLOW-15 to FOLLOW-19,
  FOLLOW-23, FOLLOW-54). With an idle limit shorter than one migration,
  one wake still brings the space to the newest release, and the space
  then parks.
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
  issuer's role falls to `writer`, and after the issuer is removed from
  the space, the next release is installed with the issuer as its acting
  principal, the removed principal is sent nothing and reads nothing, and
  the `follows` view shows the issuer's role. The surface that removes
  the issuer showed the follow. A second owner's `unfollow` stops the
  releases, and a second owner's `follow` makes that owner the issuer.
  After a hand-over the follow is `suspended` and nothing is installed.
  The check that admits an upgrade is called from one site.
  The upgrade record's signature verifies with the server's key, and a
  record with another server's signature, with a release statement the
  publisher did not sign, with a plan whose hash is not one the statement
  names, for a follow that the log shows withdrawn, or for a follow that
  the log records after the link is reported by the inspector (FOLLOW-12,
  FOLLOW-27 to FOLLOW-30).
- **T-FOLLOW-8. Modes, holds, and refusals.** Under `auto` with a hold of
  one hour, a release is installed when the clock passes the source's
  recorded time by an hour and not before, whatever a statement was built
  to claim. A release retracted during the hold is not installed, and a
  space that runs it keeps it. Under `review`, nothing is installed until
  `apply`, which records the owner as the acting principal, and `apply`
  on a branch changes the branch alone. A release that one instance's row
  cannot pass is refused: every instance runs the earlier plan, the state
  is `refused` with the class, the source's log is unchanged, and the
  release is not submitted again on the next ten occasions. After the
  row is corrected, an owner's `apply` of the same release runs the
  upgrade and commits, and does not return the recorded refusal. In a
  second run, a later release that the row passes is installed
  (FOLLOW-22, FOLLOW-24, FOLLOW-25, FOLLOW-26, FOLLOW-48).
- **T-FOLLOW-9. Reach.** A release adds a sink, a verb that admits
  senders, a write through a reference, and a rule, and sends one more
  field into a sink already bound. Under a follow in the mode `auto` it
  is installed whole when the hold has passed: a `sender` is admitted by
  the verb, the write commits, the rule fires, and the bound sink
  receives the added field. A request to the new sink does not leave
  until an owner binds it. The upgrade record and the `follows` view hold
  each of the five differences, and the view showed them for the staged
  release during the hold. A release that loosens a label is refused
  under a follow as under an owner's `save`. After the issuer leaves the
  space the rule still fires. After a second owner's `unfollow` it fires
  with that owner as its installer, and it stops when that owner loses
  access. `check` and `publish` report each difference (FOLLOW-31 to
  FOLLOW-35).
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
  runs its plan, and commits events, the state is `unavailable`, the space
  parks when idle, and a request for the source of a plan with no bundle
  is unavailable. A follow that keeps source returns the bundle. A follow
  recorded again with a second space that holds copies of the same
  statements and material installs the next release, and one whose
  statements another principal signed installs nothing (FOLLOW-44,
  FOLLOW-26).
- **T-FOLLOW-13. Crashes and restores.** A kill at each step of staging,
  at each migration batch, and at the cutover recovers to one plan or the
  other, and the next occasion completes the upgrade once. After a restore
  from a backup taken two releases earlier, the space installs both again
  in order under `review` with no new `apply`. An owner's `apply` and the
  follow's event for one release commit one upgrade (FOLLOW-45,
  FOLLOW-46, FOLLOW-48).
- **T-FOLLOW-14. Going back.** After `unfollow`, a `save` of the modules
  of the release before, with the present lock, commits as an upgrade,
  the fields the later release added are retired, and a `recover`
  restores rows. The same `save` while the follow is not withdrawn is
  refused (FOLLOW-47, FOLLOW-13).
- **T-FOLLOW-15. Deprecation and replacement.** After a deprecation with a
  pointer and no map, the `follows` view shows the note and the pointer to
  owners and to no `writer`, the lineage still runs and takes a later release,
  the space holds no plan of the lineage pointed to, and a statement that names
  a plan of each lineage links nothing. After a deprecation with a replacement
  map that the followed publisher signed, one event installs the replacement's
  lineage and records a follow of it with the first follow's issuer. A sink
  bound for the deprecated lineage is bound for its pair. A delegation whose
  scope names a verb admits the paired verb and no verb without a pair. With
  `successor_trust` on, an owner's endorsement of the deprecated plan holds for
  the replacement's plan and a third principal's does not, and with it off
  neither holds. No instance is made or moved, no row changes, no input is
  bound, and the deprecated lineage takes a later release. A map that names
  another publisher's publication, and any map under the mode `review`, changes
  nothing until an owner's `apply`. A space whose server compiled the newest
  release again (LIFE-99) takes the map too, and again after a restore from a
  backup. `deprecate` refuses a map with an identifier that neither plan
  declares (FOLLOW-49, FOLLOW-50, FOLLOW-56 to FOLLOW-58).
- **T-FOLLOW-16. Surfaces.** Each verb and view of FOLLOW-51 and
  FOLLOW-52 has a command that prints canonical addresses and exits with
  the status of its outcome. `publish` prints the difference in reach
  before it sends. The inspector shows a space's publications, follows,
  and upgrade records, equal to what the views return to an owner
  (FOLLOW-51 to FOLLOW-53).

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
  items of reach.
- [Server host](11-server-host.md) holds the directory that the
  operator's command reads.
- [Across spaces and servers](12-across-spaces-and-servers.md) carries
  the `releases` view and the material request.
- [Spaces and membership](21-spaces-and-membership.md) defines the space
  instance and the `owner` role.
- [Identity and delegation](22-identity-and-delegation.md) defines the
  chain that signs a statement and what a session that acts for an owner
  may send.
- [Surfaces](24-surfaces.md) lists which surface needs which part.

## Rulings needed

Every row is also in
[the tables of module 08](08-labels-and-policy.md#rulings-needed). A row
the owner ruled is built as ruled and is still filed with the CFC
specification. Every other row is built as proposed and marked. The only
relaxation among them is LABEL-97, which stays behind `successor_trust`
until it is ruled, and the link a replacement map makes between two
lineages is part of it. The owner ruled that the setting is removed when
LABEL-97 is ruled, so that no deployment decides it a second time.

### Ruled by the owner

| Item | Ruling | What was not taken |
| --- | --- | --- |
| The acting principal of an upgrade under a follow | FOLLOW-27: the follow's issuer, with the publisher and the release in the record | The principal whose session was the occasion. A principal that stands for the space. The publisher |
| A follow whose issuer is no longer an owner | FOLLOW-12: it goes on, and the issuer stays the acting principal | It is suspended until another owner records it |
| What a release under a follow may add | FOLLOW-32: it is installed whole, and a follow is consent to the publisher's later reach | What is new is installed without effect and what is wider waits for an owner. Any increase holds the whole release |
| Who records a follow | FOLLOW-10: any session of an owner, an agent's and the command line's included, with no evidence of a gesture | A reviewed action that only a person's gesture admits |
| Lineages that arrive by a pattern reference | FOLLOW-55: an owner may record once that each follows the publisher its home names | Each needs an owner's own `follow` |
| The installer of a rule that a release adds | FOLLOW-34: the follow, and after `unfollow` the owner who withdrew it | The follow's issuer, so the rule stops when that principal leaves while the follow goes on |
| A statement that passes grants to a replacement pattern | FOLLOW-56 to FOLLOW-58: a replacement map. The followed publisher's own map takes effect as a release does, and it passes sink bindings, verbs in a delegation's scope, and statements by hash. No instance and no row moves | Nothing carries across two lineages. Every map waits for an owner. Bindings of inputs and consumers pass too |
| The setting `successor_trust` | It is removed when LABEL-97 is ruled | It stays, so that an operator can turn the rule off for a deployment |

### Open

| Item | Proposed here | Alternatives |
| --- | --- | --- |
| What a follow conveys | FOLLOW-28: the admission of one kind of event, and no integrity | The issuer's integrity for what the upgrade writes |
| A release statement as a succession statement, and a follow as naming who states successions | FOLLOW-37, LABEL-97 | Every statement by hash is issued again for every release |
| Who reads a publication and its material | FOLLOW-7: the audience the publisher declared | Whoever may receive the plan in the source (LABEL-96) |
| What a follower's read tells the source | FOLLOW-43, under the ruling that a subscription across spaces is a flow to the source | A read that names the following space, so a publisher can count followers |

## Open questions

- **Moving a space to a replacement pattern.** FOLLOW-58 passes grants
  and moves nothing. Whether instances and rows are to move from a
  deprecated lineage to its replacement, and whether forwarding verbs and
  derived views of the earlier data are wanted beside the map, is not
  designed.
- **A follow that an agent records, and what the person asked for.**
  FOLLOW-10 admits `follow` from an agent's session with nothing that
  ties it to the person's request. The owner set the direction: an agent
  acts on what the person authorized in their own words, by the machinery
  a trusted surface uses for a gesture. The CFC specification has the
  parts: a value a person submits on a direct-command surface carries
  provenance that the runtime mints, and a trusted agent refines that
  root intent into narrower ones (§6.4 and the worked example of §13.6.1,
  with the atoms `UserSurfaceInput` and `PromptSlotBound`). How this
  engine carries such an intent from a person's words to a `follow`, and
  whether the reviewed actions of
  [SPACE-18](21-spaces-and-membership.md#the-space-instance) then take
  it in place of a gesture, is not designed.
- **A release whose plans the follower cannot run.** A statement names one
  set of plans, compiled for one format and profile (PLAN-13), and it also
  names the bundle and the lock they came from. A follower on another
  profile could compile that bundle itself under LIFE-90. A publication
  that offers no source leaves the follower waiting for another release
  (LIFE-12), and whether it should have to offer source to servers is not
  decided.
- **Waking followers on another server.** FOLLOW-54 reaches the spaces of
  one server. A publisher whose fix has to reach spaces on other servers
  has no way to ask for it, since no source knows its followers
  (FOLLOW-43).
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
  how many spaces the operator's command wakes at once, and how long a
  staged release is kept in memory have no default.
