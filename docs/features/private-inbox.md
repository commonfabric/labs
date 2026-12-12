# The private inbox

Every identity has one private inbox: a piece, in a space of its own, where
other principals deliver offers to the identity, such as a chat room to join.
Its offers are labeled readable by the owner alone. Anyone can append to it,
through its `receive` stream, which keeps an offer only when the offer names the
principal sending it as its sender. This document says where the inbox lives,
how Home comes to hold it, how a client such as a loom daemon asks Home for it,
what Home records when the host refuses one, how the owner replaces a refused
one, what access its space grants, what `receive` accepts, how the host admits
what it receives, and the limits on what it keeps private.

The pattern is `patterns/system/private-inbox/private-inbox.tsx`.

## Where it lives

- **The inbox piece** runs `private-inbox.tsx`, in a space created for it. The
  space is named `private-inbox` in the owner's Home space, so it is one space
  per identity, whichever device creates it and however many times. An inbox
  in that space is one Home made. An inbox Home did not make, such as one a
  loom daemon created, which lives wherever its creator put it, Home does not
  hold: it replaces it with its own, as "Creating or adopting it" says.
- **Home** holds a link to the piece in its `privateInbox` field, under the key
  `piece`. The field is empty until Home first ensures the inbox. The inbox
  Home created for itself, once it has needed one, is in its `ownPrivateInbox`
  field, under the same key, as "Creating Home's own" says. Links to the
  inboxes Home held before, if any, are in its `retainedPrivateInboxes` list,
  as "Creating or adopting it" says, and the host's refusal of an inbox a
  profile advertises, if there is one to report, is in its
  `privateInboxRefusal`, as "When the host refuses an inbox" says. The last
  refusal the owner had Home replace, if any, is in its
  `privateInboxReplacement`, as "Replacing a refused inbox" says.
- **Each of the owner's profiles** points at an inbox through its `inbox`
  field, which `profile-home.tsx` describes. A profile space is readable by
  anyone, so the pointer is how a sender finds the inbox.

A profile may point at an inbox other than Home's, set by something else. Home
points it at its own once Home has replaced or given up the inbox it points at,
as "Creating or adopting it" says; any other such pointer is left as it is.

## Creating or adopting it

An identity has one inbox, and Home's own program runs it. Home creates it, or
adopts one of its own that a profile already advertises. An inbox Home did not
make, such as one a loom daemon created, Home replaces with its own when it
holds that inbox, when the deciding profile advertises it and it is usable, or
both: it keeps reading each replaced inbox, and points every profile that
advertised one at its own. So the inbox senders deliver to keeps everything an
offer says, whatever program the replaced one ran. A client that would
otherwise create an inbox of its own, as a loom daemon does, asks Home for it
instead through Home's `requestPrivateInbox` stream when Home has that stream,
and adopts the inbox the profile it names then points at, as "Requesting it"
says.

A loom daemon that creates a share inbox of its own and points a profile at it,
because Home has no such stream or because the daemon does not ask, races Home
for the pointer. When both arrive together, as when a new person's Home and
daemon first come up, each can read the pointer before the other sets it, and
the one that sets it last decides what it names. Each side then settles by the
same profile, the one `#profile` answers with: Home replaces the daemon's inbox
that profile advertises with its own and points the profile at its own, and a
loom daemon adopts a pointer that moved; each keeps reading the inbox it held.
A loom daemon does its half as cfs #7300 describes.

The host gives Home its inbox, normally once per runtime worker, when it first
brings up the user's Home pattern: `PiecesController.ensurePrivateInbox()` in
`runtime/piece`, called from `RuntimeProcessor` in `runtime/runtime-client`,
which does it through `ensurePrivateInboxOf()` in
`runtime/piece/src/ops/private-inbox.ts`.

A worker brings up Home when a client asks it for any of three things, and the
first of them in a worker starts the ensure: to ensure Home is running
(`ensureHomePatternRunning()`), to create a space (`createSpace()`), or for the
root pattern of the identity's own Home space to run (`getSpaceRootPattern()`,
unless the request passes `start: false`). The shell asks for the last of these
when it shows Home. Whatever it shows, it also asks its worker, once per
runtime, to ensure an existing Home is running, as soon as the first piece
shown under that runtime is on screen and the view has settled: the worker is
idle, and what it rendered has reached the page. That request passes
`existingOnly`, so it brings Home up only where Home's root already records
the pattern it runs. Where Home has no root, or has one another writer is
still creating, which records no pattern yet, it creates nothing, starts
nothing, and starts no ensure. The share intake reads the inboxes Home holds
and registers offers in Home's catalog, so without Home it has nothing to do. So
any page of the shell that shows a piece starts the ensure for a user
whose Home exists, and Home's start stays off the path to that first piece. A
page whose view fails to load a piece starts none. None of these waits for the
ensure. A client's `idle()` does: the worker answers it once the ensure, the
adoption of name-only entries, the repair that makes each of the user's profiles
its space's root (see "Profile" in
[`HOME_SPACE.md`](../common/conventions/HOME_SPACE.md)), and the share intake's
start have finished, and the intake has taken up every change it has been told
of. A step that fails has finished too: its failure is logged, and `idle()`
resolves all the same. The ensure has finished once Home's handler has run on the event it sends
and that run has committed, which under server execution is on the server, after
the event itself has committed. The shell's
`commonfabric.viewSettled` waits for its own request to bring Home up as well,
from the moment it decides to make one, so a page that has settled has none of
this still running. A request for another space's root starts no ensure, nor does a read
of Home's root with `start: false`, which reads what the root exported
without running it. The `cf` CLI brings Home up through `PiecesController`
directly and never starts one.

The ensure decides by one profile: the first,
in the order `#profile` answers in, that points at an inbox. That order is
`orderProfileCandidates()` in `runtime/runner/src/profile-order.ts`, which the
`wish` builtin answers `#profile` by: Home's default profile first, then by rank
in its MRU list, then in `profiles` list order, leaving out a retired profile,
one whose document is absent, and one that is not the person's own by the one
rule for which profiles are a person's (`loadProfileCandidates()`), the person
being the identity the host acts for. A loom daemon reads `#profile` to find the profile it treats
as active, so the two decide by the same profile whenever it points at an inbox.
The host has Home replace the inbox Home holds when Home did not make it: when
it lies outside the space Home's space records under the name `private-inbox`,
or Home's space records no such space, which the host reads with
`Runtime.recordedInSpaceName()`, creating nothing. An inbox Home made that Home
holds, the host keeps when the deciding profile points at it, whatever the
other profiles point at, or when no profile points at an inbox. When the
deciding profile points at any other inbox, the host vets that one, whether or
not Home holds an inbox it did not make, as a loom daemon vets an inbox before
adopting it. When a profile ordered ahead of the
deciding one cannot be read, which profile decides is unknown, and the ensure
rejects, sending nothing. The inbox is usable when:

- its space is neither the Home space nor the deciding profile's own space;
- that space grants the identity `OWNER` and every principal, `"*"`, `WRITE`,
  as the host reads its access list; a list that is malformed or names no
  concrete owner grants neither;
- the piece holds a list of `offers` and a `receive` stream.

A failure to read the inbox's space that is not a refusal of access, such as a
lost connection, rejects the ensure, and the next time that worker brings up
Home it tries again.

The host then sends Home's `ensurePrivateInbox` stream. The event names, under
`replace`, each inbox Home is to replace: the inbox Home holds when Home did not
make it, and the deciding profile's inbox when it is usable and Home did not
make it, in that order. When the deciding profile's inbox is usable and Home
made it, the event names it as the inbox to adopt instead, and adopting it
retains the inbox Home holds, so the event names none to replace. When the
deciding profile's inbox is not usable, the event names the refusal, with its
reason and the refused inbox, beside the inbox Home holds when that one is to
be replaced. Each of these names the deciding profile. When the deciding
profile points at the inbox Home holds, the event names that profile, and that
inbox to replace when Home did not make it, and when no profile points at an
inbox the event names the inbox Home holds to replace when Home did not make it,
and nothing otherwise. A Home pattern without the stream is left alone.

The host sends no event when Home's handling of it would change nothing. For a
Home that keeps the inbox it holds, that handling does two things: it clears a
refusal Home records, and it has each profile in Home's list pointed at Home's
inbox that points at none or at one Home retains. So the host sends nothing when
Home holds an inbox it made, records no refusal, and every entry in its list is
a profile the host has read that points at that inbox, which holds at a later
bring-up for as long as the list and the pointers stand as Home left them. An
entry the host does not read, such as a retired profile or one whose document is
absent or failed to load, leaves that undecided, and so does a pointer the host
cannot read or one naming an inbox whose document fails to load: the host then
sends the event. Under server execution an event starts Home on the server, so a
bring-up that sends none leaves a Home the server is serving from its store as
it is.

Home's handler checks the host's decision rather than repeating it, against the
profiles' pointers as it reads them, so a pointer that moved after the host
vetted it is decided by where it now points:

- When the event names an inbox, Home adopts it if the profile the event names
  is in Home's list and still points at that inbox, comparisons of links that
  read only link shape in the inbox's space; if not, as when the pointer moved
  after the host vetted it or the profile is not one of Home's, Home is left as
  it is. When that adoption succeeds, an inbox Home held until then goes to the
  end of Home's `retainedPrivateInboxes` list. An event from a host that names
  no profile is checked against the first profile in the list that points at an
  inbox, and adopts only while Home holds none.
- When the event names inboxes to replace, Home replaces each that it holds, or
  that the profile the event names, in Home's list, still points at, and leaves
  any other as it is. Replacing, Home takes its own inbox, as "Creating Home's
  own" says, when it holds an inbox it replaces or holds none, and keeps the
  one it holds otherwise, and puts each replaced inbox at the end of
  `retainedPrivateInboxes`, unless the list holds it already. An event that
  names an inbox to adopt is not also taken as naming any to replace.
- Otherwise, when Home holds no inbox and no profile in the list points at an
  inbox, Home takes its own, as "Creating Home's own" says.
- Otherwise Home keeps the inbox it holds, or holds none. That is the case when
  the deciding profile advertises the held inbox, when nothing is advertised,
  and when the deciding profile advertises an inbox that failed vetting; for
  the last, the host logs a warning naming the reason, under
  `piece.private-inbox`, and Home records the refusal, as "When the host
  refuses an inbox" says. A loom daemon likewise leaves an unusable pointer
  alone and creates no inbox of its own.

It then has every profile in the list that points at no inbox, and every one
that points at an inbox in `retainedPrivateInboxes`, point at Home's, through
the profile's own `setInbox`, so that every profile advertises the inbox Home
holds once Home has given another up or replaced it. A profile pointing at any
other inbox keeps its pointer. Home gives up a held inbox when it adopts the
inbox the deciding profile points at instead, or replaces it; when the deciding
profile's inbox fails vetting, Home keeps the one it holds. While Home holds no
inbox, as after a refusal, a profile that points at none stays unpointed, until
a later ensure finds a usable advertisement or none. Sending the stream again
creates nothing, re-points nothing and retains nothing more. Creation is tested
by `patterns/integration/private-inbox-multi-runtime.test.ts`, with server
execution on and off, and creation in place of an inbox reached through a
pointer carrying the owner's label by
`patterns/integration/private-inbox-labeled-pointer-multi-runtime.test.ts`;
keeping, adopting, replacing and the pointing it leads
to, refusing and recording a refusal are tested there, by
`patterns/system/private-inbox/private-inbox.test.tsx` and, vetting rule by
rule, by `runtime/piece/test/ops/private-inbox.test.ts`.

`retainedPrivateInboxes` holds a link to each inbox Home gave up or replaced,
in the order it did so, and never the one it holds: adopting an inbox the list
holds, as when a profile is pointed back at it, takes it out, and so does
taking Home's own. It is there so
that the offers senders delivered to an earlier inbox stay readable, and the
share intake reads them, as "The share intake" says. Like `privateInbox`,
nothing clears it.

Home adopts or replaces again only when an ensure runs, which is at a runtime
worker's first bring-up of Home, and again at the worker's next bring-up of
Home if that ensure failed. So when a pointer moves away from the inbox Home
holds, as when a daemon writes the pointer last or the owner points a profile
elsewhere, Home goes on holding the earlier inbox while senders deliver to the
new one, until the next runtime worker to start brings Home up. Nothing watches
the pointers in between. A loom daemon instead reads its profile's pointer
again at intervals. A daemon that asks Home for the inbox, as "Requesting it"
says, writes no pointer of its own, so the pointer moves this way only for a
daemon that creates its own inbox, or when the owner points a profile
elsewhere.

Home opens without waiting for the ensure, which reads every profile's pointer
and loads inbox documents in other spaces. The ensure itself waits for Home's
handling of the event it sends, when it sends one, and for the creation of
Home's own inbox when it has Home take that step first, as "Creating Home's
own" says: it finishes once
each run has committed, on the server under server execution, and fails when
either fails, sending no event after a creation that failed. Either kind of
failure, one raised while sending an event, such as Home failing to come up, or
one inside a handler, is logged, and the next time
that worker brings up Home it sends the event again.

A profile is pointed in one of three ways:

- **When Home ensures the inbox**, as above: every profile in Home's list that
  points at no inbox, or at an inbox Home gave up or replaced.
- **When the profile is created.** Every way of creating one goes through
  `submitProfileCreation` in `profile-create.tsx`, whose queued
  `seedProfileName` step runs once the new profile's create has committed and
  points it at Home's inbox, if Home holds one and the profile points at none.
  That covers Home's own `createProfile` stream and the profile picker's create
  section, which Home hands its `privateInbox`, and the create surface a
  `#profile` wish opens, which the runtime hands the `privateInbox` of the
  demanding user's own Home, beside its `profiles`
  (`runtime/runner/src/builtins/wish.ts`). An embedder that hands no inbox
  leaves the profile to the next ensure.
- **When the owner replaces a refused inbox**, as "Replacing a refused inbox"
  says: every profile in Home's list that points at the refused inbox.

So a profile created before Home holds an inbox is pointed by the next ensure
after the inbox exists, and a profile created after Home adopted an inbox is
pointed at the adopted one. Pointing a profile with no pointer goes through
`pointAtInboxIfUnset()` in `profile-home.tsx`, and pointing one away from an
inbox Home gave up or replaced, or from a refused one, through
`pointAtInboxInPlaceOf()` beside it; both read the pointer as a typed link, as
the next paragraphs require.

The handler reads the profile list as a value, as `advertisedInbox()` in
`private-inbox.tsx` requires, so the runner holds the event until every profile
has loaded, and an unloaded profile is never taken for one that advertises no
inbox. Vetting reads the inbox's access list and two of its members in the
inbox's own space, which is why the host does it rather than Home's handler: an
access list is the host's to read, and a handler's read of a labeled inbox in
another space is the hazard the next paragraph describes. The pointing runs as a
second event, queued behind the one that gives Home its inbox, so that it points
the profiles at the inbox that event leaves Home holding, once that event's
transaction has committed. The handler queues it only when it would change a
profile: the event leaves Home holding an inbox, and a profile in the list
that has a `setInbox` points at none or at one Home retains. It reads the list
as a value too, for the same reason as the ensure. A profile of any vintage
with a `setInbox` is pointed this way; one predating `setInbox` drops the
event, and the runtime logs a warning that no handler took it.

The host, the handler, the pointing and re-pointing steps, the seed step and
the answers to requests for the inbox read each profile's pointer, and the
handlers read the inbox the event names to adopt, the inbox Home holds, the ones
it retains, the one its refusal record names and the one its replacement record
names, as a typed link,
`Cell<ShareInboxPiece>`; the host reads it through `inboxPieceLinkSchema` in
`runtime/piece/src/ops/private-inbox.ts`, the same type as a schema. A profile's
pointer, and Home's holder once Home has adopted an inbox, hold a link that
names the inbox's own result document, as `setInbox` and an adoption write it,
and the inbox labels its offers confidential to its owner. The link stores only
the label of the run that wrote it: the inbox's label stays on the inbox, and a
run joins it where it reads what the link reaches. Read as an untyped link,
`Cell<unknown>`, the pointer is followed into the inbox's result, `offers` among
it, and the reading run joins the owner's label from another space.
Writer-fit then refuses the run's own sends, whichever path delivered it. When
the event drain, rather than the wave that queued it, delivered the run, it also
refuses the run's record that it handled the event, and the event is lost. Read
as the typed link, the pointer names the inbox and reads nothing of it, so the
run joins only the label the link itself stores.

The handler reads the inbox an event names as refused through the same typed
link, for a narrower reason. That link travels in the event, which carries no
label of its own, so read untyped it joins nothing; with server execution on
and the event drain delivering the run, a handler reading it as
`Cell<unknown>` keeps its event. What the type bars is naming a labeled member
of the inbox's result through it, such as `offers`: read that way, the run joins
the inbox's label and the event is lost. The copy Home's refusal record stores
is a different matter: it names the refused inbox's result document, as an
adoption's link does, so a run that read the record's `inbox` untyped would
follow it into that inbox's result and join the label the refused inbox's owner
gives its offers. Any reader of the record's `inbox` reads it as the typed link.
The notice in Home's UI, as "When the host refuses an inbox"
says, reads the record's `reason` and `refusedAt` and never its `inbox`.

`private-inbox.pointer-type.test.ts` fails to compile if any reader's pointer
type, the host's, the ensure's and the pointing step's, the seed step's, the
profile's own, the event's refused inbox or Home's holder, retained list,
refusal record and replacement record, becomes unconstrained, or names a member
of the inbox's result other than its name. For the event's refused inbox, the
second of those is the one the measurement above bears out.

The read and the `setInbox` it leads to are two transactions, in Home's space
and then in the profile's, so the event carries `replacing` and `setInbox`
checks the pointer again in the transaction that writes it: holding
`undefined` from `pointAtInboxIfUnset()`, and holding a link to the refused
inbox from `pointAtInboxInPlaceOf()`. A pointer that something else sets
between the two,
such as a loom daemon pointing the profile at a share inbox it has minted, is
kept, and the profile goes on advertising it. Two senders racing to point the
same unpointed profile both read it unset, and the one that commits second
finds its commit stale, runs again, and leaves the first one's pointer. A
profile still running a `setInbox` that predates the condition ignores it
and sets the pointer as sent, so on such a profile a pointer set in between is
still replaced, until the profile runs the current handler.

A profile whose stored `inbox` is not an object holding a link, as a writer
bypassing `setInbox` can leave it, is repaired: the typed read takes it for no
pointer, so the owner's Home points the owner's profile at its own inbox, and
the host's vetting takes it for no advertisement. A loom daemon never writes
over such a pointer, and reports it instead, so the two converge on Home's
repair. The pattern test pins it with a profile whose stored `inbox` is a
string.

The link a profile receives names the inbox's own result document, the one the
typed pointer describes, rather than the cell Home's link reaches it through.
Home's own link to an
adopted inbox names that document too, rather than the profile's pointer, so
a later change to that pointer moves Home's inbox only through a later ensure,
by the rules above.

The inbox lives in a field of Home's root, as the shared-space catalog does, so
replacing Home's root would replace it: a new root holds no inbox and retains
none, and its first ensure gives it one by the rules above, from whatever
profile list the new root holds. Nothing replaces an identity Home's root:
`PiecesController.recreateDefaultPattern()` in `runtime/piece` refuses one,
absent or present, and a Home's source is changed in place, which keeps both
(`docs/common/conventions/HOME_SPACE.md`, "Custom Home Pattern").

### Creating Home's own

Home creates an inbox in one place only, `createOwnIfNone()` in
`private-inbox.tsx`, which records the inbox in Home's `ownPrivateInbox` and
creates one only while that field is empty. Two steps call it:
`createOwnPrivateInboxOnly`, which does nothing more, and
`createOwnPrivateInbox`, which then hands its event on to
`ensurePrivateInboxOnly`. The ensure and the replacement of a refused inbox
create none: they take the inbox that field holds, and the ensure has the step
create it first when Home may need it.

The reason is the inbox's confidentiality. A document a run writes takes on
the confidentiality of what the run has read, and the CFC write gate's
writer-fit check refuses a write to a document in another space that would
carry a label the document does not admit. The ensure reads the owner's labeled
state. A link stores the label of the run that wrote it, so Home's holder
carries the owner's label once a run that had read it adopted an inbox, and a
profile's pointer can carry a label too. The replacement reads the refusal
record, which the ensure writes. An
inbox created in such a run is refused, and an inbox that carried the owner's
label would pass it into the run of every sender that reads it. So the creating
step reads nothing before the creation but `ownPrivateInbox`, which only it
writes, and its event, which carries no label.

The host has Home take the step first. When Home has no inbox of its own and the
event the host is about to send names none to adopt and either names inboxes to
replace or Home holds none, the host sends Home's `createOwnPrivateInbox`
stream, which `createOwnPrivateInboxOnly` handles, and waits for that run to
commit before it sends the ensure, so a creation that fails fails the ensure and
the next bring-up tries again. For a sender of the ensure that has not had the
step taken first, such as `requestPrivateInbox`, or a host sending a Home
without that stream, the ensure takes it itself: in the same case it does
nothing but send its event to `createOwnPrivateInbox`, which creates Home's
inbox, records it, and hands the event on to `ensurePrivateInboxOnly`. That
handler decides as the list above says and binds no creating step to send to,
since a stream a binding leaves out is still a stream inside the handler, and a
send through it is dropped. Nothing waits for those two runs: the sender learns
only of the first ensure's. Whether the ensure sends depends only on the host's
event, `ownPrivateInbox` and whether Home holds an inbox, never on which inbox
Home's holder or a profile names. So Home creates its own at most once, and
sometimes takes it nowhere yet: when the host names an inbox to replace that
Home keeps, as when Home holds one it made and the deciding profile advertises
another, and when Home holds none while a profile advertises an inbox the host
refused or did not vet. The last is what the replacement of a refused inbox
relies on. A Home that adopts an inbox it made, or keeps the one it holds while
the host names nothing to replace, creates none, and a Home that has held an
inbox it made since before `ownPrivateInbox` may never need one.

The hand-off rests on an event carrying no label. The ensure decides to send
after reading Home's holder, so the event exists because of labeled state, and a
creating step whose event carried the label of the run that sent it would be
refused. The host's step does not rest on that, since the host reads and decides
outside any run.

Two runtimes ensuring at once both find `ownPrivateInbox` empty, and the one
whose commit lands second finds it stale, runs again and creates nothing. What
its first attempt wrote in the inbox's space, which commits before Home's, may
be left there: an empty inbox that no profile and nothing of Home's names.

## Requesting it

A client that reads the owner's offers, such as a loom daemon, gets the inbox
from Home rather than creating one, so that the inbox senders find through a
profile is the one Home and the client both read. It sends Home's
`requestPrivateInbox` stream an event naming the profile it finds the owner
by, the one `#profile` answers with, under `from`: `{ from: <profile> }`, where
the profile is a link to it. Event schemas are open, so a field the event
carries beyond that is dropped.

Home's handler, `requestPrivateInbox` in `private-inbox.tsx`, sends Home's
`ensurePrivateInbox` an event naming nothing. So Home keeps the inbox it holds,
takes its own when it holds none and no profile advertises one, and points every
profile in its list that points at no inbox at its own, as "Creating or
adopting it" says. It adopts nothing: adopting an inbox a profile advertises
waits on the host's vetting, at the next ensure the host sends.

The handler's result, which is its handling's receipt, is a link into Home's
answers. The handler records the profile the request names, by the space and
the entity of the profile's own document, in Home's `privateInboxRequests`, and
`PrivateInboxAnswering` computes, once for all of them, with
`privateInboxAnswersOf()`, an answer for each profile so recorded, filed under
that key, and one each for a request naming no listed profile and for one
naming a profile without `setInbox`. So a request leaves nothing running,
however many are sent, and the receipt reads whatever the answer it links to
reads now. A receipt answers for the profile it was sent for whatever else
leaves or joins Home's list, and once that profile leaves the list its
answer is `unlisted`. An answer holds `status`:

| `status` | The profile `from` names | Final |
| --- | --- | --- |
| `pending` | is in Home's list and points at no inbox, and Home is pointing it at the inbox it holds or takes | no |
| `ensured` | points at the inbox Home holds | yes |
| `unlisted` | is not in Home's list, or has left it since the request, or the event names none, so Home points it at nothing | yes |
| `unpointable` | has no `setInbox`, through which alone Home points a profile | yes |
| `not-held` | points at an inbox other than the one Home holds, as when something other than Home sets its pointer first, which Home never replaces, or points anywhere while Home holds none, or points at none while Home holds none and takes none, because another profile advertises an inbox that awaits the host's vetting | yes |

The profile is pointed in events after the handler's run, Home's pointing step
and then the profile's own `setInbox`, so `ensured` comes only once the
profile's pointer names Home's inbox, and every way that pointer can come to
name something else is a final status rather than a `pending` that never ends.
The handler reads whether the profile has `setInbox` from Home's list, bound
as a value, so it decides only once the profile has loaded.

One way the pointer can fail to come is not a final status: the profile's
`setInbox` run refused, as by Contextual Flow Control or a write policy. A
refused run records nothing, and the pointing step's send gives Home no word
of how the profile handled it, so Home cannot tell a refused pointing from one
still on its way, and the answer stays `pending`. A client's own abort is the
only way out of that wait. The answer holds no link to the inbox, which a run
reading Home's answers could follow, untyped, into the label the inbox's owner
gives its offers. Once a request is `ensured`, the client reads the inbox from
the
profile's pointer.

A client reads the answer without polling. It sends the event through
`sendEvent()` with a completion callback, reads `handlingReceiptLink` from the
transaction the callback receives, and subscribes to the cell at that address
until the answer is not `pending`, as the share intake reads the result of
Home's `registerSharedSpace`. The callback's transaction reports a failure of
the send or of Home's handling as an error status, and carries no receipt
address unless the runtime writes receipts, which it does with commit
preconditions or server execution on. For `ensured`, the client then reads the
profile's `inbox.piece`, through the typed link `inboxPieceLinkSchema` in
`runtime/piece/src/ops/private-inbox.ts`, for the reason every reader of the
pointer does, as "Creating or adopting it" says, and waits for the pointer to
name an inbox.

Under server execution, the serving runtime runs Home's handler, writes the
receipt and runs `PrivateInboxAnswering`, as part of Home, so it is the
serving runtime's answers the receipt links to. A client whose runtime runs
Home too computes them as well, as a speculative preview over its own view,
which shows the server's writes with that runtime's previews of Home's
handlers over them. That view can pair values from different moments, and an
answer computed over it can be one the server never gives: `not-held` for a
profile pointing at the inbox Home holds. So a client reads the answer, and
then the profile's pointer, past its own speculation, as `readDurable()` does
(see [Transaction Commit](transaction-commit.md)). It reads again on each
change its subscription to the receipt delivers, and once the speculation
layers over what it read have settled, since a write arriving beneath a layer
changes nothing the subscription sees. A client's runtime can also settle
before the served pointer write reaches it, so a read taken once that runtime
has settled can still find `pending` while the served answer is already
`ensured`, and the next read after that write arrives finds `ensured`. A
client subscribed to the receipt, as `requestPrivateInboxOf()` is, reads
again when that write arrives.

`requestPrivateInboxOf()` in `runtime/piece/src/ops/private-inbox.ts` is the
host's implementation of that client. It returns `ensured` with the inbox,
`unlisted`, `unpointable` or `not-held`; `unavailable`, sending nothing, for a
Home without the stream; and `abandoned` once the caller's signal aborts while
it waits. It rejects when the send or Home's handling fails, when the handling
writes no receipt, or when Home answers with a status the host does not know.

A client tells the cases apart by what Home has and what it answers:

- **No Home, or a Home without the stream**, as one whose source predates it:
  the identity's Home space has no root, or `requestPrivateInbox` at Home's
  root holds nothing. The client sends nothing, and goes on as it would
  without a Home: a loom daemon creates its own inbox, and the race in
  "Creating or adopting it" applies to it.
- **`ensured`**: the client reads the inbox the profile points at, which Home
  holds.
- **`unlisted`, `unpointable` or `not-held`**: Home will not have that profile
  advertise its inbox. The client goes on as it would without a Home, a loom
  daemon adopting the inbox the profile advertises, if it is usable, and
  creating its own when the profile advertises none.
- **A failure** of the send or of Home's handling: nothing about the inbox is
  decided. Sending the request again is safe, since the ensure it sends creates
  and re-points nothing more once it has run.

Two requests in flight at once over a Home holding no inbox send two ensures,
and with server execution off the second one's commit, across Home's space and
the inbox's, can find the first one's changes. The runtime logs that under
`storage.v2.multi-space-commit` as an error, and both requests still end at the
one inbox.

`patterns/system/private-inbox/private-inbox-request.test.tsx` tests the
answers, `runtime/piece/test/ops/requestPrivateInboxOf.test.ts` the host's
client, and `patterns/integration/private-inbox-multi-runtime.test.ts`, with
server execution on and off, requests through the receipt: two at once
answered with the one inbox both profiles point at, each linking to Home's one
answer for its profile; a receipt still answering `ensured` for its own
profile once an earlier profile leaves the list, and one for the profile that
left answering `unlisted`; one for a profile something else pointed elsewhere
answered `not-held`, one for a profile without `setInbox` `unpointable`, one to
a Home with no profiles `unlisted` while the Home creates its inbox, and one to
a Home without the stream sending nothing.

## When the host refuses an inbox

Home's `privateInboxRefusal` holds, under `refusal`, the host's refusal of the
inbox the deciding profile points at: `reason`, the host's code for why the
inbox failed vetting, as the event named it, trimmed and cut to
`REFUSAL_REASON_MAX_LENGTH` (64), which today is one of `InboxAdoptionRefusal`'s
codes in `runtime/piece/src/ops/private-inbox.ts`, such as
`inbox-adoption-acl-mismatch`; `inbox`, a link to the inbox refused; and
`refusedAt`, when Home first recorded this refusal, of this inbox for this
reason, by the handler's clock, which reads to the second. Home stores the code
as given rather than checking it against the host's list, so a newer host's code
needs no change to Home. The host's refusal codes don't map one for one onto
loom's: `inbox-profile-space` is the host's alone, loom has a code for a
malformed pointer that the host doesn't, and the host checks the access list
before `offers` and `receive` where loom checks them after, so an inbox failing
more than one check can get different codes from each. With no `refusal`, there
is no refusal to report. It is there so that the owner, and what acts for them,
can learn that shares may not reach them: senders deliver to the inbox the
profile advertises, which Home does not read.

Home's handler records the refusal an event names, in place of a different one
recorded before, under the check it makes of an adoption: the profile the event
names is in Home's list and still points at the refused inbox, and that inbox is
not the one Home holds once the event has been handled. A refusal beside a
replacement is recorded the same way. So an event that a moved pointer has
left behind, one
naming no profile, and one refusing the inbox Home holds, as a refusal that lost
a race to an adoption of the same inbox does, record nothing. A repeat of the
recorded refusal, of the same inbox for the same reason, keeps its time and
writes nothing. Otherwise the record is cleared when Home adopts an inbox or
takes its own, when it replaces the inbox the record names, when the profile an
event names is in Home's list and points at the inbox Home holds, and, on any
event that records no refusal, when no profile in Home's list points
at the refused inbox any longer, by the comparison the check uses. So once no
profile points at the refused inbox, whether its pointers moved to another inbox
or to none, the next ensure clears the record, or records in its place a refusal
it names. Like every other ensure, that runs only at a runtime worker's bring-up
of Home. Apart from the ensure, the record is cleared when the owner replaces
the refused inbox, as "Replacing a refused inbox" says.

The record is a field of Home's result, `privateInboxRefusal`, so `cf` and an
agent each read it as they read any other field of Home, at Home's root, the
link the `#default` wish answers with in the Home space
(`docs/common/conventions/HOME_SPACE.md`, "Custom Home Pattern"). Being a field
of Home, it lives in the owner's Home space. Home's `ensurePrivateInbox` is a
stream on its result, and its handler does not ask who sent an event, so the
owner's own code can record a refusal of any listed profile's inbox, with any
code, or clear the record, as it can move Home between two inboxes its profiles
advertise.

While the record holds a refusal, Home shows a notice above its tabs, whichever
tab is open, saying that what others share may not arrive. It shows the code,
with a sentence saying what the code means when it is one of the host's codes,
`INBOX_ADOPTION_REFUSALS` in `runtime/piece/src/ops/private-inbox.ts`, and
`refusedAt`, in UTC, with the zone named. Home's sentences are in
`patterns/system/private-inbox/private-inbox-refusal-text.ts`, and
`private-inbox-refusal-text.test.ts` beside it fails while one of the host's
codes has none. The sentence for `inbox-adoption-acl-mismatch` names the likely
case, a loom daemon of the owner's running as another identity, for which loom
shares still arrive at the daemon. The pattern sandbox formats a date given no
zone in UTC and one given a zone in that zone, while a date's local getters read
the host's zone, so the notice gives UTC explicitly. It reads the record's
`reason` and `refusedAt`, and its `inbox` only as a link, compared with Home's
own and never followed, so nothing the refused inbox's owner labels reaches
Home's rendering. A code Home doesn't know is shown as given, and an empty one
as `none given`. The notice carries a "Use a new inbox" button, as "Replacing a
refused inbox" says, and says that a loom daemon running as another identity
than the owner's stops receiving loom shares once the owner uses it. While Home
holds no inbox and the refused inbox is Home's own, which the button's click
never takes, the notice says so and offers no button. The notice goes when the
record is cleared. `patterns/system/home/home.test.tsx` tests it, and
`home-refusal-notice.test.tsx` beside it, with the refused inbox created by
another user, checks that `inspectConfLabel` reports no user's label on the
notice's sentence, where it reports one once the computed producing the notice's
text reads the refused inbox's offers. It covers the notice's text only: the
same read in the computed that decides whether the notice shows, in the one that
decides whether it offers the button, or in another computed the notice renders,
leaves the test green.

A Home of a vintage whose ensure takes no refusal is sent the same event. Event
schemas are open, so its handler is delivered the fields it declares, `adopt`
and `from`, and not `refused`, whose link it does not follow; it keeps what it
holds, as for an event naming nothing. A host of a vintage that names no
refusal sends a newer Home an event naming nothing, so Home records nothing,
and clears a record only when it adopts an inbox or takes its own, or when no
profile points at the refused inbox.

## Replacing a refused inbox

The owner can have Home replace the refused inbox, from the button on the
notice. Home's `replaceRefusedPrivateInbox` stream, which the button sends,
does nothing while the record holds no refusal. Otherwise it:

1. keeps the inbox Home holds, or, when Home holds none, takes Home's own, which
   the ensure has had created by then, as "Creating Home's own" says. While
   Home holds none and has none of its own, it does nothing more, and the
   refusal stays recorded for a click after the next ensure. While Home holds
   none and its own is the refused inbox, it does nothing either, and nothing
   else in Home replaces that inbox: the notice offers no button then;
2. clears the refusal record;
3. records the refusal it acted on in `privateInboxReplacement`, under
   `replacement`: the refused inbox, as a typed link; the refusal's `reason`
   and `refusedAt`; and `replacedAt`, when the owner acted, by the handler's
   clock;
4. queues a second event, as the ensure queues its pointing, so that it points
   the profiles at the inbox the first event leaves Home holding. That event
   has every profile in Home's list that points at the
   refused inbox, by the comparison the ensure uses, point at Home's inbox,
   through the profile's own `setInbox`, with the inbox's own result document.
   It reads the refused inbox from `privateInboxReplacement` rather than from
   its event.

A profile pointing at any other inbox, or at none, is left as it is, for the
ensure to decide. The refused inbox does not go into `retainedPrivateInboxes`:
Home never held it, and its offers carry the label its own owner gives them.
Once the deciding profile points at the inbox Home holds, the next ensure keeps
it, as "Creating or adopting it" says.

`privateInboxReplacement` is a trusted-action write. Only the replacement
handler may write it, and only for an event the renderer marks as a click on
the trusted surface the notice declares, `PrivateInboxRefusalSurface`, with the
action `ReplaceRefusedPrivateInbox`. So a send of the stream that no such click
marks is refused, together with everything else its run writes and sends: Home
takes no inbox, the refusal stays recorded, and no profile is re-pointed. The
mark certifies that the event came from Home's rendered surface, so no pattern's
code can replace the inbox. A principal holding the owner's key is trusted, and
may issue the event headlessly, as "Policy record: trusted-mark threat model" in
[`host-embedding.md`](host-embedding.md) says; keeping untrusted code from that
key is the system's job. The second event can be sent without a click, but it
only re-points profiles from the inbox the owner chose to replace.

When the refused inbox is one Home made, in the space named `private-inbox` in
Home's space, the inbox Home takes, the one it created for itself, is another
piece in that same space. The
refused piece keeps its offers as they were, and Home no longer reads them, as
it reads no refused inbox. Since the new piece is in the refused one's space,
replacing helps when what the host refused is the piece, as for
`inbox-offers-invalid` or `inbox-receive-missing`, and can't help when it is the
space's access list. Even then the replacement clears the record, and the notice
doesn't come back: the deciding profile now points at the inbox Home holds,
which the host keeps without vetting it again.

A loom daemon reads its profile's pointer again at intervals, and when the
pointer names another inbox it adopts that inbox if the inbox's space grants
the daemon's own identity `OWNER` and every principal `WRITE`, keeping the inbox
it had among those it reads. A daemon running as the owner's identity therefore
adopts Home's inbox at its next reading and goes on reading the refused one. A
daemon running as another identity refuses Home's inbox, which grants that
identity no `OWNER`, and leaves the pointer as it is. Senders then deliver to
Home's inbox, where the share intake registers loom offers in Home's catalog,
as "The share intake" says. That daemon reads the catalog of its own
identity's Home, not the owner's, so it stops receiving loom shares, which
reach the owner's Home instead, as the line beside the button says. The daemon
never re-points a profile that already points at an inbox, so the two don't
contend for the pointer.

The replacement never clears a profile's pointer, only replaces one, so it
doesn't depend on how a cleared pointer reads.

One case the replacement can't handle: the refused inbox is one the owner could
read when the profile was pointed at it, and its space has since revoked the
owner's `READ`. With server execution off, the default, a runtime of the owner's
started after the revocation can't replace it. `privateInboxReplacement` keeps a
typed link to the refused inbox, and CFC refuses the commit for want of that
inbox's label, so nothing changes: Home takes no inbox, no profile is
re-pointed, and the refusal stays recorded. The owner sees nothing happen. The
notice stays as it was, Home shows no error, and the refusal shows only as a
warning in that runtime's log. A runtime that loaded the refused inbox's label
before the revocation replaces it, and so does the serving loop with server
execution on; a runtime started after the revocation has no way to load it.
`private-inbox-multi-runtime.test.ts` pins the refusal, as a step marked to
change once the record keeps the replaced inbox without the typed link.

Replacing, refusing a send no click marks, re-pointing only the profiles that
pointed at the refused inbox, replacing an inbox whose space has revoked the
owner's `READ`, and replacing Home's own inbox without touching its offers are
tested by
`patterns/integration/private-inbox-multi-runtime.test.ts`, with server
execution on and off, and by
`patterns/system/private-inbox/private-inbox.test.tsx`.

## The access its space grants

The inbox's space grants its owner `OWNER` and every principal, `"*"`,
`WRITE`, whether server execution is on or off. The inbox asks for that
through `PatternFactory.inSpace()`'s `grants` option. With server execution
off, a sender's own runtime makes the sender's write; with it on, the inbox
space's server does. `WRITE` also lets a sender read the offers back to
confirm its own, past the label, as the next sections describe.

## What the offers carry

`offers` is a list, oldest first. The list and each offer in it are labeled
confidential to `User(CurrentPrincipal)`, bound to the owner who created the
inbox. An offer a sender appends is a document of its own, created in the
sender's transaction, and binds to the inbox's owner rather than to the sender;
[`current-principal.md`](current-principal.md) describes that binding. A
runtime holding the inbox refuses to let another principal's code copy the
offers anywhere. The label does not stop another principal's runtime reading
them, as the access section says.

An offer is the envelope a loom share inbox keeps, its nine fields, and two
more, `receivedAt` and, on a notice, `changes`:

- `kind`: what is offered, such as `loom` or `fabrichat-room`. A reader acts
  only on the kinds it knows.
- `id`: the sender's key for the offer, the same on every resend of it. No two
  offers in the inbox from one sender share one.
- `space`: the DID of the space the offered thing lives in.
- `host`: the origin of the host serving that space.
- `ownerOrigin`: the origin of the sender's own host, or empty.
- `title`: what the sender calls the offered thing, or empty.
- `from`: the DID of the sender, which `receive` requires to be the event's
  actor, from `currentPrincipal()`.
- `sharedAt`: when the sender shared the offer, in milliseconds since the
  epoch, by the sender's clock.
- `toProfile`: `{space}`, the recipient's profile the offer is for, by its
  space DID, when the sender named one, or `null` when the sender named none,
  so that the offer is to the person. Several profiles of one identity can
  point at one inbox, so this is what tells the recipient which of them was
  offered the thing. Like `from`, it is the sender's claim; a reader acts on
  it only for a profile that is its own and that points at this inbox. The
  inbox writes it on every offer it keeps, except one whose sender named a
  profile by something other than a well-formed DID, so an offer with no
  `toProfile` at all is one whose recipient the inbox could not say: such a
  sender's, or one an earlier inbox that kept no `toProfile` received. A
  reader that shows the person's profiles apart asks the owner about such an
  offer rather than take it for the person's; the share intake below
  registers it naming no profile.
- `receivedAt`: when the inbox received the offer, by its own clock. A
  handler's clock reads to the second, so two offers can share it.
- `changes`: on a notice that the offered thing changed, rather than an offer
  of it, the kinds of thing that changed, each set to `true`, such as
  `{ title: true }`; absent on an offer. A notice carries none of the thing's
  data, so its `title` is typically empty, and a reader that acts on one reads
  what changed from the thing itself. A room's notice keeps the room space's
  `kind`, `fabrichat-room`, and is keyed `changed:` followed by the room's
  space DID, so the inbox holds one per sender and room. Like `from`, the
  change set is the sender's claim.

## Sending one

A sender appends with the inbox's `receive` stream, reached through a
profile's `inbox.piece`, from a handler of the sender's own. With server
execution on, that handler is served, and the append reaches the inbox space
as a stream event the space's server runs.

The sender reads the pointer through `profile-home.tsx`'s own types, where
`inbox.piece` is the typed link `Cell<ShareInboxPiece>`, for the reason the
pointing step does: read as an untyped link, the pointer joins the offers'
label into the sender's run, and the run's sends are refused.

`receive` decides what it keeps from the event alone, as a loom share inbox
does, and then checks the sender:

- Every string is trimmed, then cut: `kind` to `OFFER_KIND_MAX_LENGTH` (32),
  `id` to `OFFER_ID_MAX_LENGTH` (320), `title` to `OFFER_TITLE_MAX_LENGTH`
  (200), and `space`, `host`, `from` and `ownerOrigin` to
  `OFFER_ADDRESS_MAX_LENGTH` (256).
- The event is dropped unless `space` and `from` are well-formed DIDs, as
  `isWellFormedDID()` decides (DID Core syntax), and `host` is an `http` or
  `https` origin written as its own canonical origin: it parses as a URL whose
  origin is exactly the string, so it holds no user information (`@`), path,
  query (`?`) or fragment (`#`), no backslash, no default or out-of-range
  port, and is lowercase. A loom share inbox admits more on both counts, so
  this inbox is the stricter. Each of the four addresses is cut before it is
  checked, so one longer than the limit is kept cut, and a cut `space` is a
  different DID.
- What a sender leaves out is filled in: `kind` with `OFFER_DEFAULT_KIND`
  (`loom`), `sharedAt`, unless it is a positive number, with the time the
  inbox received the offer, and `id` with `<space>@<sharedAt>`, so a resend
  with neither `id` nor `sharedAt` in a later second is kept again. An
  `ownerOrigin` that is not an origin is kept empty. A `toProfile` naming a
  well-formed DID as its `space` is kept as `{space}`, trimmed and cut. One
  that is absent or `null`, or whose `space` is absent, `null` or empty once
  trimmed, is kept as `null`. Any other `toProfile`, one that is not a record
  or whose `space` is not a string naming a well-formed DID, is not kept,
  since the inbox cannot read it as naming no profile. A `changes` that is a
  record is kept as the first `OFFER_CHANGES_MAX_KEYS` (8) of its keys that
  are camelCase identifiers of at most 32 characters, opening with a lowercase
  letter, and set to `true`; one that is absent or `null` is not kept; and any
  other is kept as a record naming no change, so a notice the inbox cannot
  read stays a notice rather than becoming an offer. Any other field the
  envelope does not name is not kept.
- The event is dropped when its `from` is not the principal sending it, or
  when an offer in the inbox already has its `from` and `id`. So a resend of
  one offer is kept once, the first one kept stays as it was, and no sender
  can take another sender's `id` first. A loom share inbox keys on `id` alone,
  so this inbox is the stricter of the two. A notice is the exception: one
  whose sender already has a row in the inbox under its `id` replaces that
  row where it stands, whatever the `sharedAt` of either, so the inbox holds
  each sender's latest notice of each thing and the rows never accumulate. A
  reader tells a replaced notice from the one it acted on by its `sharedAt`.

The sender is not told of a drop, but it can read the offers back and look
for a row with its offer's `id`, `from` and `space`, as a loom sender does.

## Offering a social space from the host

`offerSocialSpace()`, in `runtime/piece/src/ops/social-space-membership.ts`,
is the host's act of offering a social space to one of a person's profiles,
and `removeFromSocialSpace()` its act of removing a principal from one. Each
acts as the principal its runtime acts as, which has to hold `OWNER` in the
space, and nothing in pattern code reaches either. They are for a host that
manages a space's members on its user's behalf, outside every pattern.

Both refuse the acting principal's own Home space (`home-space`), and a space
declaring a kind other than `fabrichat-room` or `loom`, the kinds the share
intake admits (`space-not-social`), and a space this runtime is refused
(`recipient-access-refused`). They refuse an entry that is not a principal's
DID, the space's own, or the acting principal's. An offer also
vets the space as the share intake vets an offered one, as the acting
principal, so it refuses a space declaring no kind whose root is not a Loom's
as `space-not-social` too, and returns a refusal vetting gives, such as
`space-root-missing` for a room without its root, as it is. A removal reads
the kind from the space's genesis commit and nothing of its root, so an owner
can take someone's access away from a social space whatever state its root is
in, one whose root fails the checks an offer makes among them. A runtime acting as a person holds `OWNER` in spaces that
are theirs alone, their Home, their profiles and their inbox among them, where
a grant would expose everything they hold, so these refusals are in the
functions themselves rather than left to their callers.

An offer takes the access to grant, the offer's `id` and `title`, and one
destination: a principal and its profile. It then, stopping at the first step
that fails:

1. reads whom the profile represents, as its label's `represents-principal`
   claims say (`representedPrincipalsOf()`, the reading a profile space's root
   repair makes too), and refuses a profile whose label does not name the
   principal and no one else as `profile-principal-mismatch`, and one in a
   space this runtime is refused as `profile-unavailable`, with nothing
   granted, so the access and the offer cannot go to two different people;
2. reads the inbox from the profile's `inbox` pointer, so that a profile
   pointing at none is answered `no-inbox`, and one whose pointer cannot be
   read `inbox-unavailable`, with nothing granted. The inbox is always the one
   the profile points at now, never one the caller names;
3. grants the principal at least the access, by its own entry, through
   `ACLManager.change()`, leaving a higher level as it is, and writing that
   entry at no less than the grant to every principal (`"*"`) gives, since the
   principal's own entry overrides that grant (`grant` when this fails, or when
   the acting principal holds no `OWNER`, whether or not the list needs a
   change);
4. adds the profile to the roster through the space root's `addParticipant`
   (`roster` when that fails, or when its outcome is withheld, which leaves
   whether the profile was listed unknown though `listed` reads `false`), or,
   for a root that has no `addParticipant`, leaves the profile unlisted
   (`listed: false`) and goes on;
5. sends the offer to the inbox's `receive`, with the space's social kind, the
   one it declares or `loom` for a Loom space declaring none, this host's
   origin as `host` and `ownerOrigin`, the acting principal as `from`, and the
   profile's space as `toProfile`, or `null` when the destination says so
   (below), and reads the inbox's offers back for a row with its `id`,
   `from`, `space` and `toProfile` (`deliver` when the send or its handling
   fails, `unconfirmed` when no such row is there). An inbox whose `receive`
   takes no `toProfile`, as one still running a program from before offers
   named a profile does, is sent the offer without one, since `receive`
   refuses a whole event carrying a field it does not declare, and the row is
   read back without one.

A `receive` whose handling's outcome is withheld from the acting runtime, as
the handling of a handler that reads data the space does not admit is, may
have delivered the offer, so the offer goes on to read the inbox's offers
back, as for any delivery, and only a row found there counts as delivered.

It returns whether the principal is granted, the profile listed and the offer
delivered, the inbox, and the step that failed, if one did. Each step leaves
what it does as it is when it has been done already, so an offer made again
resumes one that failed partway.

A destination may also say:

- `grant: false`, for an offer made again after the answer to an earlier one
  was lost. The access list is then read, through the same
  `ACLManager.change()` call, which still requires `OWNER`, and never written.
  A principal whose own entry holds the level is listed and offered to as
  above. One whose entry does not, because an owner removed it after the
  earlier grant, is answered `granted: false` with no error, and nothing is
  listed or delivered, so a retry never restores access someone removed. The
  profile and its inbox are read first, as for any offer, so a profile that
  fails those steps is answered with their error, whatever the access list
  holds.
- `toProfile: null`, for an offer naming no profile, an offer to the person,
  where the sender knows them by a principal several of their profiles share
  and chose none. The profile is still checked as the principal's, listed on
  the roster, and read for the inbox. A `toProfile` naming a profile other
  than the destination's own is refused as `profile-principal-mismatch`.

A removal takes the principal's entry out of the space's access list through
`ACLManager.change()`, which refuses it as `not-owner` when the acting
principal holds no `OWNER` there, and as `no-concrete-owner` when it would
leave no concrete `OWNER`. It writes nothing to the roster: a profile the
roster lists whose principal holds no access is no member.

`offerSocialSpaceToProfile()` makes an offer to a destination named by a
profile's space alone: it reads the principal the profile represents, as
`profileAddressee()` below does, refuses a space that names none as that
function refuses it, and then offers as `offerSocialSpace()` does, naming the
profile. `socialSpaceOf()` is the vetting both acts share, which returns a
space's root and its social kind, or why it is no social space.

An invitation addressed to a profile is the third act, and the invitation
service holds it
([the service contract](../../runtime/toolshed/README.md#space-invitations)).
`profileAddressee()`, beside the other two, reads the addressee to name: the
profile that is the root of a profile space, and the one principal its label
represents, by the same reading an offer makes. It returns `not-a-profile` for
a space with no root there, or one whose root does not represent one principal
alone, and `profile-unavailable` for a space this runtime is refused. The
service admits that principal alone, so an issuer reads the pairing from the
label rather than naming a principal of its own.

### The shell's people panel

The labs shell makes these acts from its own chrome, in a people panel the
header's menu opens for the space in view. The panel lists the members the
space's root derives for its reader (its `members`, `memberSet()` in pattern
code), as the worker shows them to the page, with the name each member's first
profile shows, and so reads one space's members and never another's. To an `OWNER` of the space it offers
adding someone by their profile's space, removing a member, and making an
invitation link, open or addressed to a profile, admitting `READ` or `WRITE`
for a week, whose preview names the space's kind, and its title where the
root shows one a preview can carry. Each act is a
request to the shell's worker (`RuntimeClient.offerSocialSpace()`,
`removeFromSocialSpace()` and `inviteToSocialSpace()`), which makes it as the
user, through the functions above. Nothing in pattern code reaches those
requests, and the panel makes one only when its reader presses its button:
nothing it does follows from a navigation, which a pattern can cause. The
panel takes its runtime only from the shell's root, so a copy a pattern mounts
does nothing.

### Joining with an invitation link in the shell

A page of the labs shell opened on an invitation link, `/join?…#code=…` as
the panel makes one, takes the link out of the address before anything else
runs, and, once its user is signed in, offers the invitation in a dialog: what
its preview says (the space's title and kind, who sent it, the access it
admits), read without redeeming it (`RuntimeClient.previewSpaceInvite()`).
Nothing is redeemed until the user presses Join, since anyone can send a
person to an address, a pattern's navigation and an agent's open among them.
A page opened on the link inside a frame offers nothing. An invitation the
service refuses is said in words: one no longer usable, expired, used up or
withdrawn, as `invite-unavailable`; one still usable that is addressed to
another profile's principal as `not-addressee`, since the service answers that
only while the invitation could still be redeemed, and `invite-unavailable` to
anyone once it cannot; and one of another service than the shell's as
`invite-foreign-host`.

Join (`RuntimeClient.joinSpaceInvite()`) redeems the invitation on the open of
a memory session on its space, unless the user is a member of the space
already, through an entry of their own in its access list, in which case the
dialog offers the space to open and redeems nothing. The grant to every
principal (`*`) admits a user without making them a member, so a user it
admits alone is offered the invitation to join, and redeeming it gives them
an entry of their own wherever that grant is no stronger than the invitation's
access, as `runtime/toolshed/README.md` says of redemption. For a
user with a Home it then joins the space by the path the share intake takes
for an offered space of the kind the preview names, or as a Loom's where it
names none (`joinSocialSpaceOf()` in
`runtime/piece/src/ops/join-social-space.ts`): it vets the space as that kind,
has Home register it with its title and the profile joined with, has Home's
chat manager accept a room Home holds, newly, already, or with a registration
result the worker cannot read yet, which includes a room a `conflict` over
the profile registered all the same, and adds the profile joined with to the
space's roster. That profile is the one the invitation is addressed to, or
else the one Home's `#profile` puts first; with neither, no roster entry is
written. A link has no sender to write the roster, as an offer's sender does,
so the join writes it. A registration whose outcome is withheld from the
worker is reported as failed, and nothing after it is done.

Unlike the intake's, the join's acceptance does not set `keepArchived`:
joining by a link is the person's own choice to have the room listed, so a
room they archived is listed again. A Home whose chat manager has no `accept`
leaves the room registered and unlisted, and the join reports that as its
`accept` being `missing`, where it is `sent` for a room the manager was sent.
The dialog opens the space and puts itself away once a join is done, except
that a registration that failed, a `conflict` that registered nothing, or an
`accept` that is `missing` is said in words, with the space offered to open.

What the join does not do: a user with no Home is joined to nothing beyond the
redemption, with no catalog entry and no roster entry; and an invitation that
admits only `READ` is joined to nothing either, since the share intake's
vetting, which the join applies, admits only a space the user can write to.
Either way the shell opens the space.

## Reading them

The owner reads `offers`. Nothing marks an offer as read or removes it, so a
reader keeps its own record of the offers it has handled, keyed by `from` and
`id`, wherever it keeps its own state, and a notice by its `sharedAt` too,
since a later notice from the same sender takes the earlier one's row. Two
senders may choose the same `id`, and the inbox keeps an offer from each.

A row's `from` is the sender's claim, not a fact the inbox vouches for.
`receive` keeps an offer only when `from` is the principal sending it, but
`receive` binds only an honest runtime, and any principal may write `offers`
without it, naming any `from`. So a reader checks `from` itself before
trusting a row. A loom reader checks that `from` holds its own `WRITE` or
`OWNER` entry on the offered `space`, and the share intake checks the same.

## The share intake

The host reads the owner's offers and registers the ones it admits in Home's
shared-space catalog, which
[`shared-space-catalog.md`](shared-space-catalog.md) describes. The intake is
`ShareIntake` in `runtime/piece/src/ops/share-intake.ts`, which
`PiecesController.startShareIntake()` starts over the identity's Home, and
`RuntimeProcessor` starts it beside the ensure, the first time a runtime
worker brings up Home. Home opens without waiting for it; a failure to start
it is logged, and the worker's next bring-up of Home starts it again. It runs
until the processor is disposed. The shell brings an existing Home up on any
page that shows a piece, once that page has settled, as "Creating or adopting
it" says, so an offer is taken up while any such page of the user's is open,
and not only while Home is. A Home pattern without a `registerSharedSpace`
stream is left alone.

It subscribes to Home's `privateInbox` and `retainedPrivateInboxes`, and to
the `offers` of every inbox they name, so an inbox Home comes to hold or
retain, and an offer arriving in any of them, is taken up as it lands, with no
restart. It reads the pointers through `inboxPieceLinkSchema`, as the ensure
does. It reads each inbox's `offers` as stored, every row whatever it holds,
so a row that is not a record, which any principal can write there, is passed
over and hides none of the offers around it.

An offer whose `from` and `id` already key a receipt in the catalog is
skipped, unless it names a `toProfile` and Home's `sharedSpaces.profiles` says
Home records no profile for its space, as for a space a registration naming no
profile admitted first. Any other offer is registered when:

- its envelope is well formed: `space` and `from` are well-formed DIDs, `host`
  is an origin, as `normalizeSpaceHost()` reads one, `ownerOrigin` is empty,
  as `receive` keeps one it was not given or could not read, or else such an
  origin, a `toProfile`, when there is one other than `null`, names a
  well-formed DID as its `space`, every string fits the length `receive` cuts
  it to, and `sharedAt` is a nonnegative integer;
- its `kind` is one the intake admits, which `ADMITTED_SPACE_KINDS` in the
  intake's module lists: `fabrichat-room` and `loom`, kinds of space as
  [`space-kinds.md`](space-kinds.md) lists them. An offer of any other kind is
  refused, and stays in the inbox for a reader that knows it;
- its `host` is the origin of the host the intake runs against, the one whose
  memory it can read, with both normalized as `normalizeSpaceHost()` normalizes
  a host, so a default port or a trailing slash makes no difference;
- `from` holds a `WRITE` or `OWNER` entry of its own in the access list of
  `space`; a grant to every principal, `"*"`, does not count, since any
  principal holds that;
- the owner can open `space` and holds `WRITE` or `OWNER` there, through an
  entry of its own or the grant to every principal;
- `space` declares the offer's `kind` as its own, in its genesis commit, as
  `Runtime.spaceKind()` reads it, or, for a `loom` offer, declares no kind;
- `space` has a root, its space cell linking a piece in `space` itself, and
  that piece is what the kind's contract asks for. For a `fabrichat-room`
  offer, it is at the address the space's genesis commit reserves for a root
  `inSpace()` makes with `root: true`: the address `inSpaceRootCause(space)`
  derives in `space`. For a `loom` offer, its stored result schema is a Loom's
  composition: `panels`, an array, and the `addPanel` and `removePanel`
  streams.

The kind check reads the kind the space's creator declared, which nobody can
change afterward, so it is the creator's claim and no more; the intake loads
and runs none of the space's code to read it. A space created without a kind
never has one, so a `fabrichat-room` offer of it is refused, whatever its
root, while a `loom` offer of it is held to the same root check as one of a
space declaring `loom`, since a Loom space created before the kind was
declared declares none. The root check is what each kind's contract asks of a
reader beyond the claim, as "What a kind does not vouch for" in
[`space-kinds.md`](space-kinds.md) says: a member with `WRITE` can link
another document as the space's root, and the intake refuses an offer of the
space while what it links is not what the kind asks for. The Loom check reads
the result schema the root's setup stored, as `readResultSchemaMeta()` reads
it, and loads none of the root's code; a schema stored as a reference whose
documents have not reached the host is a failure to read, which leaves the
offer to be vetted again. A consumer of the catalog reads the live root when
it opens the space.

FabriChat's manager creates each room as its space's root, at that reserved
address, in a space that declares itself a `fabrichat-room`, so an offer of a
room it creates passes both checks while the space's root stays at that
address. A room in a space created without a kind is refused, as above,
however it was made. A loom daemon's sidecar creates each Loom as its space's
root, at the Loom's publication cause, in a space that declares itself a
`loom`, so a `loom` offer of a Loom it creates passes while the space's root
is a Loom, at that address or another.

Each refusal has a reason of its own, which its log entry names. A final one
decides its row for good, and any other leaves the row to be vetted again, as
the paragraph below on deciding rows says:

| Reason | The offer | Final |
| --- | --- | --- |
| `offer-malformed` | has an envelope that is not well formed | yes |
| `offer-kind-unknown` | is of a `kind` the intake does not admit | yes |
| `offer-foreign-host` | names another host | yes |
| `sender-not-member` | names a `from` holding no `WRITE` or `OWNER` entry of its own | no |
| `recipient-access-refused` | names a space the owner cannot open, or holds no `WRITE` or `OWNER` in | no |
| `space-kind-undeclared` | names a space declaring no kind, as a kind other than `loom` | yes |
| `space-kind-mismatch` | names a space declaring another kind | yes |
| `space-root-missing` | names a space whose root is no piece of the space | no |
| `space-root-misplaced` | names a `fabrichat-room` space whose root is not at the address its genesis reserves | no |
| `space-root-mismatch` | names a `loom` space whose root's result schema is not a Loom's composition | no |

The intake sends Home's `registerSharedSpace` the offer's `space`, its `host` as
normalized, its `kind`, its `title` unless it is empty, `{ from, id }`, and, as
`profile`, the space its `toProfile` names, when it names one; a `toProfile` of
`null`, like none at all, sends no `profile`, so the space is registered to the
person. It
sends no `since`, so Home's handler records the time it admits the entry, as the
catalog's `since` requires, rather than the sender's `sharedAt`. The handler
reads only Home's own catalog, never an inbox pointer, so the hazard an untyped
pointer read carries, above, cannot reach it. Registration is insert-if-absent,
so an offer of a space already in the catalog under the same host and kind,
archived or not, adds a receipt and leaves the entry as it is; one under another
host or kind is a `conflict`, which writes nothing. Home records the offer's
`profile` as the profile acting in the space when it records none for the space
and the profile is one of the person's live profiles, one that is their own by
the rule "Profile" in
[`HOME_SPACE.md`](../common/conventions/HOME_SPACE.md) states. An offer naming another profile than the one Home records, or a profile
that is not one of the person's live profiles, is registered all the same, with
its receipt's `profileConflict` saying why its profile was refused, and Home
returns a `conflict` the intake logs, as "The profile acting in a space" in
[`shared-space-catalog.md`](shared-space-catalog.md) describes. Such an offer of
a `fabrichat-room` is accepted when it admitted a new entry, as any offer that
does is. A receipt carrying `profileConflict` also keeps the intake from
registering its offer again for a space Home records no profile for, unless the
conflict is `unknown-profile` and `sharedSpaces.profiles` now lists the
profile as `live`: the intake subscribes to that view, and a change there has
it consider again every offer in every inbox it follows, so an offer refused
while its profile was not yet the person's own, or was retired, is sent again
once it is one of their live profiles, and Home records it and clears the
receipt's `profileConflict`. Nothing but the change sends it again.

When Home's handler returns `registered`, a new entry, or a `conflict` over the
offer's profile whose `registration` is `registered`, for a `fabrichat-room`
offer, the intake then accepts the room on the owner's behalf: it sends the
space's root, the one vetting read, to Home's `chatManager.accept`, when Home
has that stream, with `keepArchived` set. A `loom` entry gets no acceptance;
the catalog entry is the whole of the Loom's arrival, which Home's shared-space
collection lists under its kind and a loom daemon reads from the catalog. The
manager records the room as an acceptance from the room itself would.
A direct room goes in its `direct` under the room's creator, unless `direct`
already holds a room with that creator, which stays; either way, the owner's
later start of a chat with that creator finds the room `direct` holds rather
than creating another. The acceptance writes nothing in the room's space: a
sender who offered the room through one of the owner's profiles put that
profile on the room's roster as they offered it, and a visit to the room lists
the owner there where the roster misses them, as one offered the room by
principal alone is missed, as
[joining a space the user visits](#joining-a-space-the-user-visits) says.
`keepArchived` leaves the entry archived if the owner has archived it since the
registration, so an acceptance the owner didn't make never lists a room they
forgot. An entry that was already there, archived or not, gets no acceptance
(see
[`ChatManagerOutput`](../specs/fabrichat/ChatManagerOutput.md)). A send to the
manager that throws is logged under `piece.share-intake`.

Each row of an inbox is decided by its whole content, so a row that names
another offer's `from` and `id` decides nothing about that offer. A row the
intake sent and Home handled, skipped for its receipt, or refused for something
in the row itself (its envelope, its `kind` or its `host`) or for the kind its
space declares, which never changes, is decided for the life of the runtime
worker; a row whose send fails is not, as below. A row
refused for the state of its space (the access list, the root, or the result
schema the root stores) is vetted again when that state changes, such as a grant
to the sender, a room linked back at its reserved address, a Loom linked back as
the root, or a root's schema rewritten as a Loom's: the intake follows the
access list, the root link and the linked root's schema of each space a row in
an inbox it follows waits on, and stops once none does, as when the row is
decided, or its inbox no longer holds it or is no longer held or retained. A row
refused because the host denies the owner access to its space is also vetted
again when the host's verdict on that access changes, since a space the owner
cannot read may say nothing of its state until then. Any row is also vetted
again the next time the offers of its inbox change. A refusal is logged once per
row, as a warning under `piece.share-intake`, with its reason. When Home's
handler returns a `conflict` for a row it was sent, as for a space the catalog
already holds under another kind, the intake logs that once too, with the
reason. A failure to read what vetting needs, other than a refusal of access, is
logged and leaves the row undecided, and so does a space whose kind the host
cannot tell, as when it does not report kinds. Such a row waits on its space's
state as a refused one does: it is vetted again as the intake begins following
that state, which takes up a failure that has passed, and then each time the
state changes, with the connection to the host up or not. A send to Home that
fails, whether the send throws or Home's handling of it fails, is logged
(`send-failed`), and it and a failed read of Home or of an inbox before the row
is reached leave the row undecided too. A change that arrives while Home handles
a send finds the row decided, so when the send then fails the intake considers
the row's inbox again at once; a failed send with no such change waits for the
next one, so a send that keeps failing is not retried in a loop. When a lost
connection to the host comes back, the intake reads again which inboxes Home
holds and retains and considers every row of each, so a row left undecided
while it was down is taken up then, or when its inbox next changes or Home's
profile records do. A lone offer
is so taken up once what kept it waiting changes, with no other offer, profile
change or restart. A catalog that cannot be read is taken to hold no receipts,
since Home's handler refuses a duplicate in any case, and to list no rooms, so
every notice that a room changed is ignored. The intake removes and marks
nothing in an inbox, so every offer stays in its inbox, and another reader,
such as a loom daemon, reads them all.

### A notice that a room changed

A row carrying `changes` is a notice that a room changed, not an offer: the
intake never registers one, whatever else it holds, so a notice can add no
room to the person's list. A notice carries no room data. It says only which
kinds of thing changed, and the person's host reads what changed from the room
itself, under the person's own access. The envelope is an offer's: `kind` is
the room space's kind, `fabrichat-room`, `id` is `changed:` followed by the
room's space DID, so there is one row per sender and room, `title` is empty,
and `changes` is a record of the kinds of change, such as `{ title: true }`.
The intake acts on a title change, and ignores every other key.

The intake acts on a notice when its envelope is well formed and its `host`
is the intake's own, as an offer's must be, its `kind`, `id` and `changes` are
as above with `title` set to `true`, Home's catalog lists its space as a saved
`fabrichat-room`, Home's chat manager has a `joinRoom`, and the space passes
the vetting a room's space does, the sender included: `from` holds a `WRITE`
or `OWNER` entry of its own in the space's access list, the owner can open it,
it declares `fabrichat-room`, and its root is at the reserved address. Acting
on it sends the space's root to the manager's `joinRoom`, with the notice's
`from`, `id` and `sharedAt` as `notice`. For a room the person's chats list as
saved, the manager brings the title the catalog lists the room under up to the
room's own, where the two differ, as it does the activity its membership holds
([`ChatIndexEntry`](../specs/fabrichat/ChatIndexEntry.md)), and marks the
notice acted on in the catalog's `notices`, under its sender and `id`, in the
same transaction (see
[`shared-space-catalog.md`](shared-space-catalog.md#notice-marks)). It does
nothing for any other room, so a notice never restores an archived entry, nor
records a membership.

The intake reads that mark before it acts: a notice whose `sharedAt` is the
one the catalog marks is decided as acted on, and its room is not read. So the
catalog, not the runtime, holds which notices were acted on, and a runtime
that starts with many notices in the inbox reads only the rooms of those not
yet marked. A row holding a `sharedAt` other than the marked one, an earlier
one included, is acted on again. Any other notice is ignored, its room unread,
for the life of the runtime worker. A row holding the same sender, `id` and
`sharedAt` as a notice the intake has already sent is decided as acted on,
since the first one's mark covers it. While Home's catalog cannot be read, a
notice is left undecided, and taken up when its inbox next changes or a lost
connection to the host comes back. A notice whose vetting fails other than by
a refusal waits on its space's state, and one whose send fails is left
undecided, as an offer is.

Anyone can append to an inbox, so a notice proves nothing about its sender. A
forged one can make the intake read again the title of a room the person's
catalog already lists, under the person's own access, and no more: it cannot
list a room, restore one, reach a room the catalog does not list, or give a
room a title the room does not hold. A forger naming a `from` that is no
member of the room costs the intake the read of the room's access list; one
naming a member's DID costs one read of the room per row, as a forged offer
costs one vetting of its space.

## Joining a space the user visits

The labs shell counts a visit to a social space's page, a FabriChat room's or
a Loom's, as joining the space, and a visit to a page declaring a room as
joining the room. Each time a runtime shows a piece of a space other than the
last one it showed, the shell waits for Home's bring-up to answer and for the
view to settle, and then asks the worker, through
`RuntimeClient.joinVisitedRoom()`, to join the user to that space
(`joinVisitedSpaceOf()` in `runtime/piece/src/ops/join-social-space.ts`). The
worker does nothing for a user with no Home, and creates none. A visit takes
two steps.

First, where Home's shared-space catalog holds no entry for the visited space,
saved, archived or otherwise, and Home has `registerSharedSpace`, the visit
joins the space as joining it by an invitation does (`joinSocialSpaceOf()`,
above), once it finds that the user can write to the space: by the kind the
space declares, or as a Loom's where it declares none, with the profile Home's
`#profile` puts first. So Home registers a room or a Loom, and has its chat
manager accept a room, restoring an entry the person archived; where Home
lists a profile, that profile goes onto the space's roster. A space of a kind
the share intake does not admit, or one vetting refuses as that kind, is
registered nowhere. Of Home's catalog, the worker reads only the entry for the
visited space, which loads no other space the catalog lists.

A space the catalog holds an entry for, archived included, is not joined again:
Home registers nothing for it. Instead, once the space passes the same vetting,
the visit lists the user on its roster where none of their profiles is there.
It reads the participants the space's root offers (`participants`, a link to
the roster the root stores) as links, and compares each with the profiles Home
lists, so it loads none of the profiles the roster names, each in its owner's
space, and nothing outside the visited space. Where the roster lists one of the
user's profiles, which is every visit after the first that lists them, this
step sends nothing and writes nothing in the space. Otherwise the profile
Home's `#profile` puts first goes to the root's `addParticipant`, as it does
when the space is joined, and that add, as every add to the roster does,
loads each profile the roster lists to compare it; a Loom's declared
conversation keeps no roster of its own, so visiting it lists the user on the
Loom's. A user who can only read the space, or whose Home lists no profile, is
listed nowhere. So a member the roster misses, such as one a room was offered
to by principal alone, is listed the next time they open the space. What the
second step writes is said below.

Second, the visit tells Home's chat manager of the room the space declares. If
Home has no `chatManager.joinRoom` stream, this step returns `no-chat-manager`
without vetting. Otherwise it requires write access to the visited space,
through the user's own entry or the grant to every principal, and uses the
space's declared kind to select its locator:

- A `fabrichat-room` uses the same strict vetting as a share offer
  (`vetSpace()` in `runtime/piece/src/ops/space-vetting.ts`): its root is a
  document of that space at the address its genesis commit reserves.
- Every other kind, including an undeclared kind, uses the root's explicit
  `chatRoom` link. The root must be a document of the visited space; its
  address need not be reserved. The link may follow aliases, and must resolve
  to a room document in that space or to the root of a foreign standalone
  `fabrichat-room` space that passes strict vetting, including write access.
  Inline objects and links to paths inside a document are refused. A missing
  declaration yields `chat-room-missing`; a malformed one yields
  `chat-room-invalid`. The host infers nothing from room-like fields.

A passing visit sends the room to Home's `chatManager.joinRoom`, when Home has
that stream, with no `requestId`. A declaration-based join also sends the
root as `container`; the manager verifies that its `chatRoom` names the same
room (`joinVisitedRoomOf()` in
`runtime/piece/src/ops/join-visited-room.ts`). Visiting a container counts as
visiting its declared chat. A placement with no declaration is outside this
locator contract. The share intake still requires a standalone room.

For a room the first step had the manager accept, or one the person's chats
list already, the manager brings the title and activity it records up to
date, writes nothing in the room's space, and records nothing for the join
(see
[`ChatManagerOutput`](../specs/fabrichat/ChatManagerOutput.md#joinroomrequestid-string-room-cellchatroomoutput)).
Any other room it makes one of the user's chats, again writing nothing in the
room's space: a Loom's declared conversation, which Home lists through the Loom
unless the Loom's catalog entry is archived, a room the user forgot, which it
lists again, and a direct room the user created, which accepting does not
list. So a person who opens a joinable group's link, a Loom they were admitted
to, or a room they were admitted to and offered nothing, finds it in Home
without a step of their own. Which visits count as joining is the shell's
choice: another host makes its own, and neither the room pattern nor the Loom
makes any. Writing in a room lists it nowhere: the `joinRoom` a room sends
for each message, reaction or retitle is marked `ifListed`, and only brings a
room the user's chats list up to date: it adds no unlisted room to Home's list,
and restores no forgotten one.

## What it does not protect

- **The inbox is readable by anyone.** `WRITE` implies `READ`, and the label
  binds only an honest runtime, so anyone holding a memory client can read the
  offers, titles included, and can rewrite or remove them.
- **Anyone can flood it.** Nothing limits how many offers arrive, and
  `receive` reads every offer before it appends, so a flood slows every later
  delivery.
- **Anyone can corrupt it.** A writer bypassing `receive` can add rows naming
  any `from`, as "Reading them" says. It can replace `offers` with something
  other than a list: while it is one, `receive` keeps nothing and leaves the
  value as it is, so delivery stops until something puts a list back. It can
  also add an entry `receive` cannot read, such as a link into a space no
  sender may read, which can make every delivery fail. A loom share inbox
  grants the same access and has the same problems.
