# Sharing and invitations

Module 23 of [the runtime](README.md). It specifies how a
principal who is not yet a member of a space becomes one, how a principal
who is not a member sends something into a space, and which parts of
sharing the engine provides and which a product builds. Review it with
knowledge of the products that share spaces between people, and of the
Contextual Flow Control specification's rules on grants and references.

## Scope

[Spaces and membership](21-spaces-and-membership.md) lets an owner add a
principal it can name. [Data model](05-data-model.md#references) says that
a reference designates and grants nothing. Neither covers the two cases a
product has most often: inviting someone by a link before knowing which
principal will open it, and delivering an offer to a person whose space the
sender has no role in. This module adds what those need and no more: an
invitation that one event redeems, and the rules for the `sender` role.

For each addition it states the use that needs it and why an existing
primitive is not enough. Everything else that a product calls sharing is a
protocol over these primitives, and
[Product protocols](#product-protocols) lists each one.

## Design

### What gives access

- **SHARE-1.** Three things give a principal access, and nothing else
  does: a role in a space's member relation
  ([SPACE-10](21-spaces-and-membership.md#members-and-roles)), a grant to a
  named principal in the monotone plane
  ([LABEL-52](08-labels-and-policy.md)), and a delegation
  ([IDENT-5](22-identity-and-delegation.md#a-delegation)). An address, a
  link, a reference, a name, and an invitation's identifier give none
  ([DATA-8](05-data-model.md#references)). A follow gives the publisher
  it names none either: no role, no read, and no session
  ([FOLLOW-28](25-releases-and-following.md#which-principal-an-upgrade-under-a-follow-acts-as)). A link that carries a secret
  carries an invitation's secret, which is redeemed by an event and never
  followed as a reference.
- **SHARE-2.** The core and the server hold no relation, verb, view,
  route, or configuration key that names a product or a product's
  concept. An offer, an inbox, a roster, a person's list of spaces, a
  meeting room, and a standing share are rows of patterns.

### An invitation

A product has to let an owner bring in a person whose principal the owner
does not hold: the owner has an email address or a chat, not a key. A
`grant` cannot do this, because it names a principal. A grant to
`everyone` admits every principal and not the one person. A pattern cannot
do it either, because no stored plan writes the member relation
([SPACE-16](21-spaces-and-membership.md#the-space-instance)).

- **SHARE-3.** An _invitation_ is a record in a space's monotone plane
  with these parts:

  | Part | Meaning |
  | --- | --- |
  | Identifier | 16 random bytes, made by the issuing client |
  | Role | `reader` or `writer`. Never `owner` |
  | Addressee | One principal, or none |
  | Secret digest | For an invitation with no addressee: a digest over the space, the identifier, and the secret |
  | Uses | How many principals may redeem it. One when it has an addressee |
  | Expires | A time, within the lifetime the deployment's configuration allows |
  | Note | Text the issuer wrote for the person invited, of at most 500 characters |
  | Space name, inviter name | Optional claims the issuer writes, each at most 200 Unicode scalar values in UTF-8 |
  | Issuer | The owner that issued it |

- **SHARE-4.** An _addressed_ invitation names its addressee and is
  redeemed by that principal only. An _open_ invitation names none and is
  redeemed by any authenticated principal that presents its secret. The
  open form is proposed, behind the setting `invitation_by_secret`, and is
  a row of [Rulings needed](#rulings-needed). With the setting off, an
  `invite` with no addressee is refused.
- **SHARE-5.** The verb `invite` of the space instance issues an
  invitation. It is admitted from an owner, as a reviewed action
  ([SPACE-18](21-spaces-and-membership.md#the-space-instance)): its
  evidence is of a gesture on a surface that showed the role, the
  addressee or that there is none, the uses, the expiry, any supplied
  space and inviter names, and that whoever
  redeems it will read what the space's members can read.
- **SHARE-6.** The secret of an open invitation is at least 16 random bytes
  that the issuing client makes. The space stores the secret digest and
  never the secret. `invite` carries the secret digest, which the issuing
  client computes, and never the secret. `redeem` and the preview carry the
  secret. The server replaces the secret by the secret digest, computed with
  the space and the invitation the message names, when the message arrives
  and before the event or the read is queued, recorded, or logged. The
  handler, the event's record ([STORE-15](06-store-and-commit.md)), the
  batch log, and a replay of the log ([STORE-32](06-store-and-commit.md))
  therefore hold the digest and never the secret. A digest sent in place of
  a secret redeems nothing, because the server takes the digest of what it
  is sent. The server knows these fields because the verbs and the view are
  the space instance's, and no pattern's verb has a field of this kind. The
  secret is in no other part of any message, address, route, or log. A
  client this repository ships puts it in the fragment of a join link
  (SHARE-26), removes
  the fragment from the address bar and from history before it sends any
  request, and sends `redeem` only after the person asks to join.
- **SHARE-7.** An invitation stops holding when its expiry passes, when
  its uses are spent, when an owner sends the verb `withdraw` for it, and
  when its issuer stops being an owner. The event that removes or lowers
  the issuer's `owner` entry withdraws the issuer's invitations in the
  same transaction, so they do not hold again if the issuer becomes an
  owner later. `withdraw` needs no evidence.

### The link

An open invitation reaches a person as a link in an email or a chat, and
more than one product hands such links out through a public link domain
such as `https://fbrc.social`. A link that one page accepts and another
refuses, or that a carrier rewrites into something the shell refuses, is
an invitation the person cannot use. The link is therefore defined here
once, and every page that reads it reads it the same way.

- **SHARE-26.** A _join link_ is a URL on any origin with this path and
  query and a fragment:

  ```text
  /join?address=<address>&invite=<identifier>&instance=<instance>#<secret>
  ```

  | Part | Form |
  | --- | --- |
  | Path | `/join`, with nothing after it |
  | `address` | The canonical address of the space's `~space` instance, which the strict reader accepts ([ADDR-12](18-addresses.md)), with no token after it |
  | `invite` | The invitation's identifier (SHARE-3), as 32 lowercase hexadecimal digits |
  | `instance` | Optional. The identifier of the space instance the issuer saw, as 64 lowercase hexadecimal digits |
  | Fragment | The secret (SHARE-6) in unpadded base64url, at least 16 bytes long, and the text that encoding the decoded bytes again produces |

  The query holds these parameters and no others, each once, and a
  _redeemer_ (the page that previews and redeems the link: the shell, CFS,
  or a web client) refuses a link with any other parameter or with one
  repeated. `address` alone names the deployment that holds the space
  ([ADDR-3](18-addresses.md#the-authority)); the origin the link is
  written on names nothing. A page that is not the top-level page of its
  tab reads no join link.
- **SHARE-27.** A page that reads a join link removes its query and
  fragment from the address bar and from history before it checks the
  link, so a link it refuses leaves nothing behind either; the shell
  leaves `/join`. A redeemer refuses the whole link when any part fails
  SHARE-26, and every redeemer checks exactly what SHARE-26 says, no more
  and no fewer, so that a link one of them accepts the others accept. A
  _receiver_ passes a link on rather than redeeming it: a link-domain
  carrier (SHARE-28), or Weaver, to which iOS hands a universal link
  straight from a chat app with that app's own parameters, such as
  `fbclid`, added. A receiver drops every parameter SHARE-26 does not
  name, refuses a link with a parameter repeated, checks the rest as
  SHARE-26 says, and writes the query again with `address`, `invite`, and
  `instance`, when present, in that order. The shell and CFS redeem a link
  only for an address whose authority is their own server's host and port.
  A _web client_, such as Web Weaver, is a client on a fixed origin that
  serves `/join` for addresses on other hosts. It checks the same grammar,
  and redeems a link only for an authority it supports: for any other it
  says so and offers no way to continue (SHARE-28). Until the person
  joins, dismisses the invitation, or the copy's window ends, the shell
  keeps the link, with its secret, in the tab's session storage, so that a
  reload or the screens that make an identity do not lose it. The window
  is an hour, or the invitation's expiry once a preview has shown it,
  whichever ends first. The shell reads that copy only on a `/join` page
  that has no query and no fragment, and any other start of the shell in
  the tab removes it. A preview or a join that fails, for example because
  the network is lost, is none of these ends: the page says that it failed
  and that the invitation may have ended, keeps the link, and lets the person
  try again.
- **SHARE-28.** A _carrier_ is a page or server on another origin, such as
  a link domain, that brings a person from a join link to where it is
  redeemed. It is a receiver (SHARE-27), so a messaging app that adds its
  own parameters to a link does not break it. It sends the secret to one
  destination, fixed in its own configuration and never taken from the
  link: `/join` on a web client it names (SHARE-27), or `/join` at the
  origin of the address's authority. It may also hand the link to Weaver
  as `fbrc://join` with the same query and fragment. A carrier may serve
  the link on paths of its own beside `/join`, such as
  `https://fbrc.social/open`, by which the person has already asked for
  Weaver; each such path reads the same query and fragment. A carrier
  takes one of two shapes:

  - A _redirect carrier_ checks the query as SHARE-26 says and answers
    with an HTTP redirect to its destination. It serves no page that runs
    script, so the fragment never reaches it: the browser does not send a
    fragment, and keeps it across a redirect whose target has none.
  - A _page carrier_ reads the fragment in its page, which a static site
    such as `https://fbrc.social` needs because it cannot redirect on a
    query. The page sends nothing that carries the link: it makes no
    fetch, XMLHttpRequest, or beacon, and sends no referrer. Its content
    security policy blocks connections that script opens, and lets run
    only script that it names by its hash. It removes the query and the
    fragment from the address bar before it checks them, as SHARE-27 says,
    with one exception: in an in-app browser it cannot hand the link off
    from any other way, it may leave the link in the address bar so that
    the app's own "Open in browser" carries it out. It then says so, and
    offers to copy the link. It sends the secret nowhere but to its
    destination or to Weaver. It may ask the person before it continues,
    and does when continuing in the browser might spend a single-use
    invitation on an identity the person will not keep, such as one made
    in a browser beside an installed Weaver.

  Whatever connects to the address's host checks that host against a
  fixed list, and for a host not on it says the link is not one it
  carries and offers no way to continue. A carrier whose destination is
  the address's own origin therefore keeps a fixed list of authorities
  it carries for. A carrier whose destination is a web client leaves the
  check to that client, which refuses a host it does not support in the
  same way. A page that looks like a shell and asks for a recovery phrase
  is the threat this rules out: a lookalike host reached through a
  trusted link domain would collect the phrase. A carrier that refuses a
  link sends the person nowhere.
- **SHARE-29.** A _space link_ designates a space, or a row in it, and
  grants nothing ([ADDR-18](18-addresses.md)). Its path is `/`, or
  `/.embed/` for a page inside a host's, followed by the address in a form
  of [ADDR-21](18-addresses.md). A shell writes the form without the
  authority for an address of the deployment that serves it. When it opens
  a link that names that deployment, it replaces the path in the address
  bar with the short one and leaves the query and the fragment as they
  are. Its query holds at most `panel`, one of `members`, `history`, and
  `inspector`. Its fragment holds at most the parameters that the pattern
  at the address shares with the URL
  ([CLIENT-132](09-client-and-rendering.md#what-a-client-is-sent)), which
  no browser sends to a server. A page that reads it accepts only a path
  in one of the two forms, and a query that writing the same panel
  produces again, both compared after percent-decoding, so `~` and `%7E`
  are the same, and a carrier writes it again the same way. It refuses a
  repeated parameter, a name CLIENT-132 does not allow, and a fragment
  over 2,048 characters. The shell cannot tell which parameters the
  pattern reads until it has drawn it. It ignores the others and drops
  them the next time it changes the URL. It opens the space only for a
  principal that has a role there. A web client's counterpart is
  `/space?address=<address>`, whose one parameter is the canonical
  address, and which it reads by the same rule.

### Redemption

- **SHARE-8.** A principal with no role in a space may do two things that
  name it: send the verb `redeem` to its space instance, and read the
  view `invitation` of its space instance with an invitation's identifier
  and secret as parameters. Each returns, on any failure, the refusal a
  missing space gets, in equal bytes, so neither tells whether the space
  exists, whether the invitation ever did, or why it does not hold.

  When a link omits the space instance identifier, the client leaves the
  instance empty on the one-shot read of `invitation` (view 5). The server
  routes that read to the space instance. The first delivery of a successful
  preview identifies the instance to use for `redeem`. On a direct join the
  client first checks Home for a pending join for this space and invitation.
  A matching run supplies the instance even if redemption spent the last use.
  If the link supplies an instance, the run must match it. A fresh join with
  no known instance needs a preview before the client records the join.
  Ordinary address resolution still requires access ([ADDR-15](18-addresses.md)).
- **SHARE-9.** `redeem` takes an invitation's identifier and, for an open
  invitation, its secret. In one transaction it checks that the
  invitation holds at the event's time, that the acting principal is the
  addressee or that the digest matches, and that the session has no
  `acts-for` link. It then sets the acting principal's member entry to the
  greater of its present role and the invitation's role, records the
  _redemption_ (the invitation, the principal, and the position), counts
  one use, and records the membership change
  ([SPACE-20](21-spaces-and-membership.md#the-space-instance)). Its result
  is the role and the address of the space's root instance.
- **SHARE-10.** A principal redeems an invitation once. A `redeem` from a
  principal that has a redemption of that invitation commits, returns the
  same result, counts no use, and changes no entry. This holds after the
  invitation is withdrawn, spent, or expired, and after the principal's
  entry is removed: an invitation never adds a principal a second time.
  A redelivery returns the recorded outcome
  ([CALL-8](20-invocation-and-outcomes.md#the-states-of-an-event)).
- **SHARE-11.** The view `invitation` returns, for an invitation that
  holds and that the caller could redeem, its note, its role, its expiry,
  its issuer, and the space's root lineage. It shows any space and inviter
  names supplied at issue as claims beside the issuer's principal. It
  reads neither name from space rows or profiles. It consumes nothing and
  records nothing. Reads of it are counted against the principal's rate
  limit for the server, and not per space.
- **SHARE-12.** The space instance's view `invitations` returns every
  invitation with its state and its remaining uses and without its
  digest, and `redemptions` returns every redemption. Owners read both. A
  member who is not an owner learns nothing of either, including whether
  either changed.
- **SHARE-13.** Invitations and redemptions are part of the monotone
  plane. After a recovery or a restore, a redeemed invitation is still
  redeemed and its redeemer's later `redeem` still commits.

```rust
// Shown for illustration only.
struct Invitation {
    id: [u8; 16],
    role: Role, // Reader or Writer
    addressee: Option<PrincipalId>,
    secret_digest: Option<[u8; 32]>,
    uses: u32,
    expires: u64,
    note: Text,
    space_name: Option<Text>,
    inviter_name: Option<Text>,
    issuer: PrincipalId,
}

struct Redeem { invitation: [u8; 16], secret: Option<Vec<u8>> }

struct Redeemed { role: Role, root: Option<Address> }
```

### Sending without reading

A person has to be able to receive something from a person who has no role
in any space of theirs: an offer of a document, a request to start a
conversation. The sender cannot write to its own space and have the
receiver notice, because the receiver subscribes to nothing of the
sender's. Giving `everyone` the `writer` role in the receiver's space
lets every principal read and change what others sent. A service that
holds `writer` in every person's space would be an owner of everyone's
mail.

- **SHARE-14.** A space admits events from principals who read nothing by
  giving a subject the `sender` role
  ([SPACE-10](21-spaces-and-membership.md#members-and-roles)). An event from
  a principal whose role is `sender` is admitted only to a verb whose
  declared requirements ([PLAN-51](03-compiler-and-plan.md)) name the
  `sender` role. A verb that declares no role requires `writer`, and
  SHARE-22 is how a pattern declares one.
- **SHARE-15.** A principal whose role is `sender` is sent its own
  outcomes ([CALL-15](20-invocation-and-outcomes.md#what-the-sender-is-shown)),
  the interface of an instance it holds an address for, limited to the
  verbs it may call ([READ-6](19-interface-and-reads.md#describing)), and
  rows whose label names it. A subscription or a read of anything else
  gets the refusal of a row it may not read.
- **SHARE-16.** A write by a principal whose role is `sender` is refused
  at commit when its label is one that no owner of the space may read. A
  sender cannot leave in a space a row that its owners cannot see or
  remove.
- **SHARE-17.** Events from principals whose role is `sender` have a
  share of a space's queue and a rate per principal that the deployment's
  configuration sets apart from the members' ([SERVER-24](11-server-host.md)).
  When the share is full, such an event gets `busy`, and a member's event
  is not delayed by it.
- **SHARE-25.** The deployment bounds the live rows created by events whose
  acting principal held only the `sender` role at commit. Both row count
  and encoded bytes have a limit per space and a limit per principal
  ([SERVER-24](11-server-host.md)). An update charges the current size to
  the original sender, even after a role change. Removal releases the row
  and its bytes from both totals. Parking, restart, undo and recovery keep
  the attribution of the rows that are live after the operation.
  At commit, a sender event that would exceed any limit gets `budget` and
  none of its changes take effect. These limits never refuse events from
  readers, writers or owners, including calls to verbs that admit senders.
- **SHARE-22.** A pattern declares that a verb admits senders by wrapping
  the event type of the verb's handler in `AdmitsSender`, as the example
  below shows. `AdmitsSender` is declared beside the policy types and is not
  one of them. It states who may send the event, says nothing of a label,
  and changes neither the fields of the event type nor what the handler is
  given. It is written outermost on a handler's event type. On a field, on a
  state type, or inside another wrapper it is a compile error. The compiler
  resolves it to its declaration as [LANG-28](02-pattern-language.md)
  resolves a policy type, so a local alias means the same and a
  pattern-local type with the same spelling means nothing, and it writes the
  `sender` role into the handler's requirements in the plan's interface
  (PLAN-51). `RequiresOwner` (SHARE-23) is the one other declaration of
  a role. A verb for one principal alone is handler code
  ([LANG-30](02-pattern-language.md)). The server
  reads a handler's requirement from the interface and evaluates nothing of
  the pattern to decide admission, and no name among a pattern's exports
  changes who may call a verb. A person who can read a page can send the verb
  from the page if the page binds the handler application that the pattern
  exports. That person can also press a control whose handler can only call
  verbs of other instances and change session state, unless the handler requires
  the owner. Each called instance checks the role of the person in its own space
  (XSPACE-67). Any other handler that is bound in a page and not exported needs
  a `writer` when its event reaches the server, whatever its event type
  declares. A `sender` still sees no page.

  ```text
  const leaveNote = handler<
    AdmitsSender<{ flavor: string; note: string }>,
    Pick<TastingState, "notes">
  >(({ flavor, note }, s, { issuer }) => {
    s.notes.push({ from: issuer, flavor, note });
  });
  ```

- **SHARE-23.** A pattern declares that only an owner of the space may
  send a verb an event by wrapping the event type of the verb's handler
  in `RequiresOwner`. It is written, resolved, and recorded as
  `AdmitsSender` is (SHARE-22), and it writes the `owner` role into the
  handler's requirements in the plan's interface. The server refuses an
  event from a principal with a lower role when it admits the event and
  again when the event commits
  ([SPACE-15](21-spaces-and-membership.md#members-and-roles)). An event
  that a handler or a rule sends is admitted by the role of the principal
  it acts as. Both wrappers on one event type are a compile error. The
  declaration states who may send. It adds no integrity to what the
  handler writes, and a field that only that handler may change states
  so with a write policy ([LANG-120](02-pattern-language.md)). The
  spelling is a placeholder.

### Product protocols

Each row is something a product does, what it is built
from, and what the engine does not hold for it.

| Need | Built from | Held by the product |
| --- | --- | --- |
| Invite a person by a link | An open invitation (SHARE-4) and its join link (SHARE-26) | The link, and the page that previews and asks to join |
| Add a person whose principal is known | `grant`, or an addressed invitation the person accepts | The picker that finds the principal |
| Offer a person something in a space of mine | An addressed invitation or a grant, and an event to an `offer` verb of the person's home pattern, which admits senders. With `sender_role` off, an offer reaches only a person who shares a space with the offerer, and otherwise the product gives the offerer a link | The offer's rows, and the rule in the home pattern that lists them |
| A person's list of spaces | Rows in the home space, written after `create` and after `redeem` | The rows and their view |
| A roster shown in a room | `members()` for who has a role ([LANG-129](02-pattern-language.md)), joined with rows of the room's pattern for what the room keeps about each member | Those rows |
| A room in a space of its own, made from a pattern's view | The space control and the run of SHARE-24 | The row that holds the reference to the room's root, and the room's roster |
| Add or remove a room's member from inside the room | The space control's `grant` or `revoke` ([CLIENT-93](09-client-and-rendering.md#trusted-actions)), whose event then reaches a verb of the room that writes or removes the roster row and that only an owner may send (SHARE-23) | The roster rows |
| Rows that a room keeps for each member, in step with the member relation | A rule of the room's pattern that reads `members()` and writes or removes the room's row for each entry that was added or removed. A redemption, a `leave`, and a change made on another surface reach the rows this way | The rows |
| Tell a room's members something when none of them is connected | Each roster row holds a reference to an export of that member's home pattern, taken from a wish when the member joined ([DATA-95](05-data-model.md)). A handler of the room sends its verb an event, which the `sender` role admits (SHARE-14) | The rows each home pattern keeps |
| A room that was deleted, or that the person was removed from | The read through the room's reference is `refused` for both ([XSPACE-56](12-across-spaces-and-servers.md)). An owner who deletes a room first tells its members, as the row above says | The notice, and the control that removes the room's row from a list |
| Tell "joined" from "ready to show" | A committed `redeem` and a role in `me` (SHARE-20), then the first frame of a subscription to the root | Nothing |
| A room anyone with the link may enter | An open invitation with many uses, or a reviewed `grant` to `everyone` | The link |
| One room per meeting, whoever asks first | A pattern with a verb that records the first space registered for a key and returns it | The allocator's space and its rows |
| Share one row or one view with a person who is not a member | A grant to that principal, read through a mirror ([XSPACE-17](12-across-spaces-and-servers.md)) | The rows that list what was shared |
| Data from a connector visible to a space's members | A label that names the space | The record of what the person consented to |
| Leave | `leave`, then the removal of the row in the home space that records that membership (SHARE-21) | Nothing |
| An agent that works in a person's spaces | A delegation (IDENT-13) | Nothing |

- **SHARE-18.** A protocol this repository ships that takes several events
  in several spaces, such as redeeming and then recording the space in the
  home space, begins with an event in the person's home space that writes a
  row for the run: what is begun, the space, and the invitation's identifier
  where there is one, and never a secret. Each later step's client event
  identifier is derived from that row's identifier and the step's name. A
  run has a row of its own, and no row is used for a later run, so a second
  join or leave of one space sends events the first did not. Any client of
  the same principal that finds the row sends the same events, each step is
  redelivered or run once, and no step depends on the client that began it.
  No such protocol needs two spaces to commit together.
- **SHARE-19.** A rule that acts on what arrived in a person's space, such
  as listing a new offer, runs on the server as a rule of the home
  pattern ([VIEW-63](07-queries-views-and-rules.md#rules)). It does not depend
  on a client of the person being connected.
- **SHARE-20.** Each step of such a protocol may run again with the same
  effect, and has a read that shows whether it took effect, so a run that is
  resumed after the retry window
  ([CALL-22](20-invocation-and-outcomes.md#finding-an-outcome-again))
  completes by reading and not by redelivery. `redeem` is such a step
  (SHARE-10). A person has joined when `redeem` has committed and `me`
  returns a role. A person has left when `me` no longer returns the entry
  the run recorded, or the space gives the refusal a missing space gets. A
  client that resumes a run completes what those reads allow. A step that
  needs a secret the client does not hold, such as the redemption of an open
  invitation that the person opened on another device, is left as begun, and
  the client says so.
  The client does not ask again for a leave that the person has confirmed, and
  a result verb that is gone or refuses does not hold the leave up. A person
  can dismiss a leave that has not finished, and any interrupted action of a
  control ([CLIENT-93](09-client-and-rendering.md#trusted-actions)). That ends
  every run of the action and takes back none of its steps. The dismissal of
  a control's leave is recorded before those runs end, so that a client which
  is still resuming the leave stops, and another one can finish the dismissal.
- **SHARE-21.** The row in a home space that records a space records the
  membership as well: the identifier of the principal's own entry, read from
  `me` ([SPACE-16](21-spaces-and-membership.md#the-space-instance)). The
  step that removes the row names that identifier and removes only a row
  that records it. A removal that arrives after a later join therefore
  changes nothing, and a later join never leaves an earlier membership's
  identifier in the row.
- **SHARE-24.** Making a space from a pattern's view
  ([CLIENT-93](09-client-and-rendering.md#trusted-actions)) is a run
  (SHARE-18) with these steps, in this order:

  1. The client makes the space's key, signs a genesis that names the
     person as first owner and the lineage of the proposed root
     ([SPACE-2](21-spaces-and-membership.md#what-a-space-is)), and
     discards the key. It writes the run's row in the home space with
     the signed genesis, the proposed bindings, the subjects and their
     roles, and the instance and the verb that the last step sends to.
     A genesis is no secret.
  2. `create` with that genesis, which is idempotent by the space's
     identifier (SPACE-7).
  3. The installation of the root's pattern in the new space, and
     `instantiate` of the root with the bindings
     ([LIFE-69](13-lifecycle-and-migration.md#administration)). Where
     the lineage is published, the client records a follow and sends
     `apply` ([FOLLOW-25](25-releases-and-following.md)). Otherwise it
     sends a `save` of the bundle, which it holds only where the person
     may read the pattern's source
     ([LIFE-72](13-lifecycle-and-migration.md#administration)). Where it
     can do neither, the control begins no run and says why.
  4. A `grant` for each subject (SPACE-18).
  5. The row for the space in the home space (SPACE-24, SHARE-21).
  6. An offer to each subject, as the table above builds one, with a
     reference to the root.
  7. The control's event, with a reference to the root and the subjects
     that were granted. The new space can be on another server than the
     instance that receives the event. An answer that leaves the event
     unsettled ([XSPACE-66](12-across-spaces-and-servers.md)) has the client
     send the same event again under the same identifier, for a bounded
     time. After that the run stays in the home space to be resumed.

  Each step has a read that shows whether it took effect (SHARE-20). A
  client that resumes a run holds evidence for no grant, because evidence
  is produced only where the person acted (SPACE-25), so it shows the
  grants that remain on its own surface before it sends them. No step
  removes a space: a run that the person abandons after step 2 leaves a
  space that the person deletes or keeps. A binding of the root is an
  argument of the person's `instantiate` and is checked against the
  root's input types there. A binding that is a reference into the space
  the control is in is a reference into another space
  ([DATA-16](05-data-model.md#references)), which each member of the new
  space reads as itself.

## Failure modes this design rules out

| Failure | Prevented by | Found by | Evidence |
| --- | --- | --- | --- |
| An invitation lives in tables beside the store, so a backup, a restore, or a move can keep the member and lose the record that admitted it | SHARE-3, SHARE-13 | T-SHARE-8 | E-071 |
| A redemption grants access in one step and records it in another, and a failure between them grants twice or records nothing | SHARE-9 | T-SHARE-2 | E-071 |
| A person removed from a space enters again with the link they used before | SHARE-10 | T-SHARE-3 | E-071 |
| A retry after a lost response spends a second use, or is refused because the invitation was withdrawn in between | SHARE-10 | T-SHARE-3 | E-071 |
| A preview or a failed redemption tells a stranger that a space exists, or why an invitation does not hold | SHARE-8, SHARE-11 | T-SHARE-4 | E-072 |
| A secret appears in a route, a log, or an address | SHARE-6 | T-SHARE-5 | E-072, E-023 |
| An invitation outlives its issuer's ownership | SHARE-7 | T-SHARE-6 | E-073 |
| An agent issues an invitation, or redeems one for the person it acts for | SHARE-5, SHARE-9 | T-SHARE-7 | E-064 |
| A space that accepts messages from strangers lets every stranger read and change the others' messages | SHARE-14, SHARE-15 | T-SHARE-9 | E-075 |
| A stranger writes a row the space's owner cannot read or remove, or fills the queue or storage | SHARE-16, SHARE-17, SHARE-25 | T-SHARE-10 | E-075 |
| The steps after a redemption run in one client, and a second device or a restart leaves a member with no entry in their list of spaces | SHARE-18, SHARE-19 | T-SHARE-11 | E-074, E-076 |
| The server holds a product's state outside any space, with no owner and no label | SHARE-2 | T-SHARE-12 | E-078 |

## Tests

- **T-SHARE-1. An invitation.** An owner issues an addressed and an open
  invitation, and the `invitations` view lists both without a digest. An
  `invite` with the `owner` role, with a lifetime over the configured
  bound, without evidence, with evidence that showed another role, and
  from a writer is each refused. With `invitation_by_secret` off, an open
  `invite` is refused and an addressed one commits.
- **T-SHARE-2. Redemption is one transaction.** A principal with no role
  redeems: the member entry, the redemption, the use, and the membership
  change are at one position. The server is stopped at each durable step
  of that batch: after a restart either all four exist or none does, and
  a redelivery completes or returns the recorded outcome.
- **T-SHARE-3. Once per principal.** A redeemer sends `redeem` again with
  a new client event identifier: it commits, the uses are unchanged, and
  the result is equal. The same holds after the invitation is withdrawn,
  after its last use is spent by another principal, and after it expires.
  The redeemer's entry is revoked and it redeems again: it commits and
  the principal has no role. An invitation with two uses admits two
  principals and refuses a third, in every order of three events in one
  batch.
- **T-SHARE-4. Uniform refusal.** A principal with no role sends `redeem`
  and reads `invitation` in these worlds: no such space, a space with no
  such invitation, a withdrawn invitation, an expired one, a spent one,
  one addressed to another principal, and one with a wrong secret. All
  responses are equal bytes. A count of events and reads from another
  principal does not change them.
- **T-SHARE-5. The secret.** After an issue, a preview, and a redemption,
  the store with its batch log and its records of events, the server's log,
  the directory, every route the server serves, and every frame sent to any
  session are searched for the secret: it occurs nowhere. A replay of the
  batch log from before the issue reproduces the invitation and the
  redemption. A `redeem` that carries the secret digest read from the log in
  place of the secret is refused. The digest of one space's invitation does
  not redeem an invitation with the same identifier and secret in another
  space. In the shell, the address bar and the history hold no fragment
  after the join page loads, no request is sent before the fragment is
  removed and the person acts, and no `redeem` is sent before the person
  asks to join. A reload of `/join` before the person acts shows the same
  invitation, and after a join or a dismissal the tab's session storage
  holds no secret (SHARE-27).
- **T-SHARE-6. The issuer's ownership.** An owner issues an invitation,
  is lowered to `writer`, and is raised to `owner` again: the invitation
  does not hold at any later time, and a second owner's invitation is not
  affected.
- **T-SHARE-7. A session that acts for another.** A session with an
  `acts-for` link is refused `invite`, and its `redeem` of an invitation
  addressed to its issuer gets the uniform refusal.
- **T-SHARE-8. Recovery and restore.** After a redemption, a recovery to
  an earlier position and a restore of an earlier backup each leave the
  redemption, the use count, and the member entry as they were, and the
  redeemer's next `redeem` commits without a use.
- **T-SHARE-9. Senders.** A home space gives `everyone` the `sender` role.
  Two strangers each send an offer to a verb that admits senders. Each
  receives its own outcome, and a subscription by either to the offers gets
  the refusal of an unreadable row. In two worlds that differ only in the
  other stranger's offer, each stranger receives equal bytes for every
  message kind. An event from a sender to a verb that declares no role is
  refused. With `sender_role` off, a `grant` of `sender` is refused. A verb
  whose handler's event type is wrapped in `AdmitsSender` admits a sender,
  under a local alias of the type as well, and `describe` states the
  requirement. A pattern-local type with the same spelling admits no sender.
  The wrapper on a field of the event type does not compile. An exported
  constant that maps the names of verbs to roles changes nothing about who
  is admitted.
- **T-SHARE-10. What a sender cannot do.** A sender's write with a label
  that no owner may read is refused at commit. Senders fill their share
  of the queue: the next sender's event gets `busy`, and a member's event
  sent at that moment commits within the member's ordinary bound.
  For rows and bytes separately, one sender reaches its own limit and
  another reaches the space limit. The next write in each case gets
  `budget` with no partial change. The limits still hold after a restart.
  A member can write throughout. An owner removes the first sender's rows
  and both senders can write again. Restoring the rows restores their charges.
- **T-SHARE-11. A protocol repeats.** The shipped join protocol is cut after
  the redemption and before the row in the home space that records the
  space. A second client of the same principal, with no state from the
  first, finds the run's row and completes it: the redemption is not counted
  again, the home space has one row for the space, holding the entry's
  identifier, and the root's subscription opens. The same holds when the
  second client starts after the retry window. For an open invitation whose
  redemption did not commit and whose secret the second client does not
  hold, the run stays begun and the client reports it. A person joins,
  leaves, joins again, and leaves again, each leave cut between the target
  space and the home space and completed by another client: every step runs
  once, the first leave's removal arriving after the second join removes
  nothing, and at the end the person has no role and the home space holds no
  row for the space. An offer delivered while the receiver has no client
  connected is listed when a client first connects.
- **T-SHARE-12. No product in the engine.** The names of the relations,
  views, and verbs of the space instance, the server's routes, and its
  configuration keys equal the lists in this specification. The server's
  data directory holds the directory, one file per space, the monotone
  copies, and the journals of
  [Server host](11-server-host.md#configuration-deployment-and-backup),
  and nothing else.
- **T-SHARE-13. A verb for owners.** A verb whose event type is wrapped
  in `RequiresOwner` is refused from a writer at admission. An owner's
  event that is admitted, and whose sender is demoted before it commits,
  is refused at commit. A handler that a writer's event runs sends the
  verb an event, and that event is refused. A local alias of the wrapper
  means the same, a pattern-local type with its spelling means nothing,
  and both wrappers on one event type fail to compile. `described`
  states for a writer that it does not meet the verb's requirements.
- **T-SHARE-14. A room in a space of its own.** A person uses the space
  control of a list of rooms with a root, a title, and two subjects. The
  run makes one space with that root, grants both, writes one row in the
  home space, sends one offer to each subject, and sends the control's
  event once, and the list then shows the room. The client is stopped
  after each step in turn and a second client of the person resumes: the
  result is the same, and where grants remain the second client shows
  them on its own surface before it sends them. A pattern whose bundle
  the client cannot obtain begins no run. Inside the room, the owner adds
  a third member and removes one through the control, and the roster
  follows. A member who joined by a link is in the roster, which reads
  `members()`, with no act of an owner. A handler of the
  room sends a notice to each member's home through the reference in the
  roster row, with no client of those members connected, and each home
  lists it. The owner deletes the room: each member's list reads it as
  `refused`, in equal bytes with a room the member was removed from, and
  the notice sent before the deletion is what tells the two apart.

## Interfaces to other modules

- [Compiler and plan](03-compiler-and-plan.md) carries a verb's declared
  role in the interface.
- [Data model](05-data-model.md) says a reference grants nothing.
- [Labels and policy](08-labels-and-policy.md) holds grants, and decides
  what a sender's rows are labeled.
- [Server host](11-server-host.md) bounds the queue and the rates.
- [Across spaces and servers](12-across-spaces-and-servers.md) reads a
  shared row from another space.
- [Addresses](18-addresses.md) keeps a secret out of an address.
- [Invocation and outcomes](20-invocation-and-outcomes.md) gives `redeem`
  its outcome and its retries.
- [Spaces and membership](21-spaces-and-membership.md) holds the member
  relation and the space instance.
- [Identity and delegation](22-identity-and-delegation.md) is how an
  agent gets access without membership.

## Rulings needed

Each item is a row of
[Rulings needed](08-labels-and-policy.md#rulings-needed). The
specification says that a reference conveys no rights, that knowing a
string is not evidence, and that a grant's audience is a principal. It has
no invitation and no capability that admits a write without a read.

| Item | Proposed here | Alternatives |
| --- | --- | --- |
| An addressed invitation | SHARE-3, SHARE-9: a grant of membership to a named principal, used once, consumed in the redeeming transaction | The owner's `grant` plus the invitee's acceptance as two consents |
| An open invitation | SHARE-4: a secret binds the first principals that present it. Off unless `invitation_by_secret` is set | None: every invitation names a principal |
| What a preview shows | SHARE-11: the issuer's note and optional name claims, the role, the expiry, the issuer, and the root lineage | The note only |
| Redemption as the invitee's consent | SHARE-9 takes the event as the invitee's act and needs no gesture | A reviewed action |
| Sending without reading | SHARE-14 to SHARE-16: the `sender` role. Off unless `sender_role` is set | The sender writes to its own space and a trusted service stages a reference in the receiver's |
| The label a sender's row may carry | SHARE-16: one an owner may read | A maximum label declared by the receiving relation |
| A grant to `everyone` | SPACE-18 makes it a reviewed action that showed that every principal will read the space | Not allowed |

## Open questions

- **Preview before signing in.** SHARE-8 needs an authenticated session,
  so a person with no identity makes one before seeing who invited them.
  Whether a preview may be read with no principal is the owner's to say.
- **An invitation to a space on another server.** The link names the
  server ([ADDR-3](18-addresses.md#the-authority)), and the redeemer opens
  a session there. Whether the redeemer's own deployment should vouch for
  the other server is not specified.
- **The lifetime and the uses a deployment allows** are configuration
  with no default.
- **The bundle of a room's pattern.** Step 3 of SHARE-24 installs the
  root from a release or from source the person may read. A person who
  may use a pattern in one space and read neither cannot make a room of
  it in another. Whether a space may let its writers copy a pattern it
  holds into a space they create is not decided.
- **A member who is not an owner adds a member.** `grant` is an owner's
  reviewed act (SPACE-17). A product in which every member may add
  another either makes each member an owner, with everything an owner
  may do, or keeps requests as rows that an owner confirms. Whether a
  role between `writer` and `owner` should admit `grant` alone is the
  owner's to decide.
