# Browser CRAB v1 payloads

The browser exports use the same owned buffers as the scalar ABI. A request
starts with `CRAB 01`. A reply starts with that header and a status byte. Status
zero introduces the payloads below. Status one uses the scalar ABI error
envelope.

The detail of a `limit_exceeded` error from `deliver`, `submit` or `tick` can
name the bound that the page reached, as a limit name, a space and a decimal
value. `plans 256` bounds the number of plans one page can hold and
`plan-bytes 33554432` bounds their combined size. `fuel 1048576` and the other
limits of an evaluation appear only when the viewer may see every row that the
evaluation was given, with all of its contents. Otherwise the detail is empty.

## Primitives

Unsigned integers, signed 64-bit integers, and binary64 use little-endian bytes.
A blob is a u32 byte length followed by its bytes. Text is a u32 count of UTF-16
code units followed by those little-endian code units. An identifier is a blob
of one to 65,536 bytes. A list has a u32 element count followed by its elements.
An optional field has a flag byte and its value if the flag is one. Plan hashes
and row identities are 32 raw bytes unless specified as blobs. Text is limited
to 1,048,576 code units and lists to 65,536 elements. The value and instance
codecs limit nesting to 32 levels.

## Session envelope (CONN-2, CONN-6)

Each binary session frame contains exactly one message. After the five-byte
`CRAB 01` header come a one-byte kind and a little-endian u32 body length. The
body contains the kind's required payload followed by a u32 count of tagged
fields. Each field contains a one-byte tag, a u32 byte length, and exactly that
many bytes. An empty list has count zero. The body length includes the count and
all fields. The complete frame is limited to 16 MiB plus 64 bytes.

Readers check the body length against the frame even for an unknown kind, whose
body they skip whole. For a known kind they skip unknown fields by length and
require the list to end exactly at the body boundary. The session sequence of a
sequenced delivery starts at byte offset ten. The browser host dispatches only
recognized view messages to the core.

The [view and event vectors](../server/tests/protocol-vectors.hex) cover
subscribe (0), window (1), unsubscribe (2), event (3), first (4), frame (5),
refusal (6), stream (7), and designateRoot (12). The
[source vectors](tests/source.hex) cover the four kinds below.

The first u32 in `welcome` tag 5 gives the message limit in bytes. Optional u32
tags 10 and 11 give the event budget in sequencer input bytes and the value
limit, respectively. For text, the value limit counts UTF-16 code units. Each
unit occupies two wire bytes in addition to the field's four-byte count. A
missing tag leaves that budget unspecified.

The client uses the presence relay only when the authenticated `welcome` offers
`presence` in tag 9 and supplies its limits in tag 12. With limits alone, the
editor continues to send carets over the collaborative text transport.

### Several sessions on one connection (CONN-24)

`welcome` tag 7 holds a 3,321-byte `COSE_Sign1` in the encoding of the proof of
an `open`: twelve bytes of structure, then the deployment's 3,309-byte
signature. The signature covers the `Sig_structure` whose payload is
`cf-row/welcome-v2`, a zero byte, the client's nonce and the session's
principal. Refuse a `welcome` whose tag 7 is the signature alone. A `renew` is
signed over the `Sig_structure` of `cf-row/renew-v2`, a zero byte and the
renewal nonce, and its tag 1 holds the 3,309-byte signature alone. Tag 15 holds
the deployment's 1,952-byte public key in the first `welcome` of a connection
and is absent from a later one. Keep that key for the connection: a later
session on it verifies its `welcome` with the same key. The server description
holds the same key as the `jwk` of its `header` member, beside the `protected`
and `signature` members of a JSON Web Signature.

A `welcome` may state the positive u32 session limit in tag 8. Without it the
client uses one session. To open another session, send `further` (kind 30, empty
field list, `43524142011e0400000000000000`). Only one handshake can be pending.
The challenge and open carry fresh proofs as for the first session. Open tag 11
holds the encoded `reads-for` grant separately from the acting chain in tag 7.
Both are encoded without their issuers' public keys. Open tag 16 holds the
1,952-byte public keys of the issuers they name that the connection has not
presented, one after another in increasing byte order, and is absent when there
are none. Where the connection has presented the signing key, open tag 5 holds
the key's 32-byte thumbprint in place of the key: the SHA-256 digest of its
`COSE_Key` with the required members alone (RFC 9679). A refusal ends only the
pending handshake.

Open tag 6 holds a `COSE_Sign1`: the twelve bytes
`d2 84 44 a1 01 38 30 a0 f6 59
0c ed` and the 3,309-byte signature. The
signature covers `84 6a`, the ASCII text `Signature1`, `44 a1 01 38 30`, `40`,
and the statement as a byte string whose head takes its shortest form, under the
empty ML-DSA context. The statement is `cf-row/open-v2`, a zero byte, the
challenge's nonce, the deployment's identity and the authority.

Open tag 18 holds how many firings of rules lead from an act of a person to the
request that a harness run works on, as a four-byte little-endian u32 that is
not zero (VIEW-70). A client that works on no such request omits it. The
signature does not cover it.

Tag 13 carries the connection-local session number as a four-byte little-endian
u32. The first session uses no tag. A further welcome assigns a nonzero number.
Each session message repeats its number, including renewals, closings and
sequenced deliveries. A frame's deltas, refusals and outcomes share its session.
The tag occurs at most once and follows the other known fields in canonical
order. An explicit zero is invalid.

A client lists `release-session` in `open.understands` and may require it in
`open.requires`. When `welcome.offers` includes the feature, `release` (kind 44)
ends one session. It carries only the route in its field list. For the first
session the whole message is `43524142012c0400000000000000`. Rust callers use
`session::release(number)`. The server processes earlier requests on the
session, drops the lease and replies with a routed `closing` (`restart`, no
retry delay). A client ending its last session has five seconds after the server
sends the acknowledgment to request another challenge with `further`. A closed
connection requires a fresh handshake. The server discards late messages for a
retired slot. This keeps a late renewal on slot zero from producing a refusal
during a new handshake.

Rust callers use `session::Further` for the connection request and
`session::Routing` to read or attach these fields alongside the payload codecs.
The TypeScript codecs expose `session`, `maxSessions` and `readsFor` on the
corresponding messages. The [shared vectors](vectors/messages.json) include the
canonical envelopes.

## Requests and replies

- `guest_can_write` takes two kernel evidence label blobs (observed and
  destination) and a byte indicating whether the destination requires integrity.
  Each confidentiality clause contains one or more users (tag 0, text) or a
  single expiry (tag 3, u64). The reply contains one byte, 1 for an allowed
  write and 0 for a refusal. Guests supply no integrity witnesses.
- `deliver` accepts a [server message](../../client/src/protocol/codec.ts) for a
  view with two local changes. The host owns the transport sequence and
  correlates request IDs before dispatch. It replaces the sequence with a
  contiguous u64 delivery number starting at one. The tag's high nibble
  identifies a live delivery (0), replacement first (1), deferred frame fragment
  (2), window refusal (3), first without a paint (4), frame that reuses mounts
  (5), or frame answering an outcome query (6 without mount reuse and 7 with
  it). The host also uses 6 for receipts whose deltas it dropped after a
  sequence gap. Kinds 6 and 7 put a list of bytes after the delivery number, one
  per outcome in order. A 1 marks a recovered receipt and a 0 a live answer. A
  new baseline can already include the stored writes of a press whose receipt
  the page recovered (CLIENT-144). The reply echoes the applied number followed
  by a sorted list of the hashes of the plans that the core holds. After a
  first, this list has no other version of the pattern that the view shows, and
  the host sends it when it continues that view. If the core canceled events, a
  list of their identifiers follows the hashes. A gap or repeat fails the call.
  The host advances confirmed positions, settles events, and stops retries for
  canceled events on this acknowledgment, before the next paint.
- Before delivering views from a new authenticated session to a retained core,
  the host calls `deliver` with a local reconnect control. Its CRAB header is
  followed by kind `0x47` and a zero u32 body length. When one view subscribes
  again in the same session, for example because its pattern has a new version,
  the body has the u32 subscription number, and the reply concerns that view
  alone. The control consumes no delivery number. Its success payload is empty,
  or it is a list with a u32 subscription number and two blobs for each
  subscription whose view reads values that the tab gave to its own fields. The
  host puts the first blob, encoded as the session values of an event, into the
  `subscribe` and names no positions there. The blob is empty if none of the
  values can be sent. The second blob is the
  [provenance](#where-the-values-of-an-event-are-from) of these values, for
  tagged field 12 of the same `subscribe`. The host omits field 12 when the
  first blob is empty. Each subscription must resume through a catch-up or a
  fresh baseline before a live resync can reuse its confirmed request. The first
  accepted baseline names the new session.
- The host says whether the server of a connection offers `called-values` and
  `unanswered-events` (CLIENT-53) with a local control of kind `0x48`. Its body
  is one byte and an empty list of optional fields. The byte is 0 for neither
  feature, 1 for the first and 3 for both. The host calls `deliver` with it
  before the first message on a connection whose offer differs from the last
  one. A new core expects no offer. The control consumes no delivery number, and
  its success payload is empty.
- `submit` accepts a binary64 host time in milliseconds, an instance reference,
  a u32 binding index, its event type as text, a list of named handles, a list
  of named payload fields, a u32 with the number of Baseline commands that the
  page applied after the person made the gesture, and a u32 with the number of
  the press that has waited, or zero. The first of these numbers counts all
  views. The core finds out which of them concern the view of the gesture. It
  keeps the values of a control while a gesture made on it can still arrive.
  Each entry of a list is text then a value. Payload values use tags 0, 1, 2, 3,
  4, 5, and 8 below. Handles use tags 10, 21, and 22. The core resolves each
  reference against the mounted row or one of its reference fields. Missing or
  ill-typed arguments refuse only that gesture. The reply is a render batch
  followed by an outcome byte. Outcome 0 has no payload. After 1 come a u32
  subscription number and a blob containing the complete CRAB `event` message,
  then the list of identifiers of pending events that this event can run before
  (CLIENT-139). After 2 come a u32 subscription number, the u32 number of the
  press, a blob with the identifier that its event would have, a byte that is 1
  if the press repeats an earlier one, and a list of blobs with the identifiers
  of the presses that it waits for (CLIENT-141). When each of these has ended,
  the host submits the same gesture again with the number of the press. The core
  checks the control and its displayed arguments separately from the values the
  handler reads. On retry the handler reads the tab as it was at the press, with
  the changes from the earlier answers. Typing after the press does not change
  those inputs. The optional publications extension can follow any of the three
  outcomes.

  The instance identifier names the durable event target. Tagged field 1 carries
  the 32-byte hash of the plan that supplied the binding. The field may occur
  only once. Tagged field 12 holds a
  [statement](#where-the-values-of-an-event-are-from) without a delivery number,
  which the host fills in. Outcome tag 4 (`plan-changed`) has no payload and
  cancels prediction for the stale event. The event's `arguments` blob is a list
  of u32 field numbers and values. A reference target prefixes that list with
  u32 0xffffffff and one target — tag 0 with u32 handler and captured value
  list, tag 1 with a 32-byte verb handle, or tag 2 with row target and u32
  field. The session input blob is empty or a list of row target, u32 field, and
  value triples. The value tag 18 with byte 2 names a field of a called instance
  whose value the browser holds and may not send (CLIENT-53). If the event
  carries lists of the tab, a list of them follows: each is a u32 relation and a
  list of its rows in order, which can be empty, and each row is its 32-byte
  identifier and a list of u32 field numbers and values. If the event names
  lists of called instances, a list with one item for each of these instances
  follows, and the list before it can then be empty. An item has the 32-byte
  identity of the instance and a list of its lists: the u32 relation, a byte
  that is 1 if the rows follow, and the rows. The byte is 0 if the browser may
  not send the rows or they do not fit. If a called verb wrote fields in this
  tab, a list of the instances in which it did so follows. An item has the
  32-byte identity of the instance and a list of these fields, each a u32
  relation and a u32 field. If the event names earlier ones that the page has no
  answer to, a list of them comes last. Each list before one that is present can
  be empty. An item has the identifier of the event, a list of the fields that
  it can still change, each a u32 relation, a 32-byte row and a u32 field, and a
  list of the lists that it can still change, each the 32-byte identity of the
  instance and a u32 relation. After the list of the events that the new one can
  run before comes a byte that is 1 if the event names earlier ones, else 0. An
  expected refusal succeeds with a Refused, a Threw, or an Outdated command and
  no outbound event.
- `submit` with a u64 of `0xfffffffffffffffd` in place of the time, followed by
  a list of instance references, asks where the painted templates belong. The
  reply is a list with one optional entry for each: the u32 subscription, the
  space and the instance as identifiers, a list of the nested patterns of the
  instance around the template (a u32 template, a 32-byte row and a u32 slot,
  from the outside), the 32-byte plan hash, the u32 view, the u32 template and
  its optional 32-byte row. The instance is empty in the entry of a subscription
  that names no instance. A template that is no longer painted has no entry. An
  event of the template goes to the same instance. The entry has everything in
  the address of an editor in the template except two numbers that the host
  adds: the hole of the editor in the template, and the number that the host
  gave the editor when it mounted it. The mount number distinguishes two editors
  even when every other part of their address is the same.
- `tick` accepts the binary64 host time and an optional u32 counting the
  Baseline commands since the oldest queued gesture (zero by default). It
  replies with a render batch. When a future stored deadline exists, the
  earliest one follows the batch as u64 seconds. The host schedules another
  paint at that deadline, even if the transport is idle.
- `unsubscribe` accepts tag 0 with a u32 subscription or tag 1 with a session
  identifier. It replies with a render batch.

An instance reference is tag 0 and a u32 explicit mount, or tag 1 and an
instance reference followed by a u32 region number. A list reference is an
instance reference followed by a u32 list number. The TypeScript adapter
represents binary identifiers as lowercase hex.

### Presence in render replies

A `submit` or `tick` reply can end with a list of all subscribed rooms. Before
that list, `tick` writes the deadline or u64 maximum if none exists. An omitted
list leaves membership unchanged. A list of length zero removes every
subscription from the relay bridge.

Each item contains the u32 subscription, 32-byte space, 32-byte instance, u32
field, a channel byte (0 for a field, 1 for a caret), a label blob and an
optional value blob. An empty label blob keeps the room readable and carries no
write. For a field with a label, an absent value clears the entry. The editor
supplies caret values separately.

### Where the values of an event are from

A statement (CLIENT-140) is tagged field 12 of an `event` and of a signed
invocation. It has these parts:

- The u64 number of the delivery that the page showed, or zero. The core writes
  zero and the host writes the number. The host writes zero again before it
  signs the event for another connection.
- A byte that is 1 if a control follows, else 0. The control is the u32
  subscription, the u32 number of the event binding, and the address of its
  template: the 32-byte space and instance, a list of the nested patterns around
  the template (a u32 template, a 32-byte row and a u32 slot, from the outside),
  the 32-byte plan hash, the u32 template, an optional 32-byte row, and a u32
  mount number from the renderer. The control omits the view number. Its plan
  and template identify the view. The template lookup for an editor also returns
  the view number, and the host assigns the editor its own mount number and adds
  the hole number.
- The provenance. It starts with a list of confidentiality clauses, each a blob
  of [policy evidence](#policy-evidence). The limits of a value are a list of
  u32 positions in it. The limits of the event itself follow, then a list of the
  arguments in strictly increasing order of their u32 field numbers, and a list
  of the session values in the order of the event. A value is a byte of flags
  and what they announce: 1 if the person entered the value, 2 with the u32
  column that it was copied from, and 4 with its limits.

Tagged field 12 of a `subscribe` holds only the provenance of its session
values. When each value is given its own copy of its clauses, they may take 1
MiB for one message. Above this limit the server refuses an event with
`event-bytes`. An oversized or malformed provenance field on a subscription is a
protocol error and ends the session.

## Source on demand

The [Rust source codec](../protocol/src/payload/source.rs) and the
[session codec](../../client/src/protocol/codec.ts) exchange complete CRAB
frames. Each request payload starts with a positive u32 request ID and a space
identifier. Each reply payload starts with the session's positive u64 sequence
number and the request ID. These replies consume no core delivery number. Only a
requested bundle reply can carry source or debug data to the client (CLIENT-86).

| Tag | Message                     | Fields after the request or reply prefix                                        |
| --- | --------------------------- | ------------------------------------------------------------------------------- |
| 8   | SavePattern (`save`)        | Bundle, lock mode byte (0 check, 1 init, 2 update), optional expected plan hash |
| 9   | FetchSource (`source`)      | Plan hash                                                                       |
| 10  | SavePatternResult (`saved`) | Save result                                                                     |
| 11  | SourceReply (`bundle`)      | Requested plan hash, source result                                              |

When the server offers `lock-edits`, a save in update mode can carry tag 14. Its
payload is a nonempty list of decisions. Each decision has section text, old
name text and an optional new name (a presence byte followed by text when
present). All names are nonempty. A new name keeps the ID. Its absence retires
the ID. Omit the field for an ordinary save. The resulting lock records the
decisions in the saved bundle.

A bundle carries entry path text, a list of path text and UTF-8 source blob
pairs, and an optional lock blob. At most 4,096 paths appear in strictly
increasing UTF-8 byte order. Each is relative, at most 1,024 UTF-8 bytes long
and contains no empty, dot, or dot-dot segment. The entry names a listed module.
The host preserves all source bytes including line endings. Text fields in these
four messages use nonempty, well-formed UTF-16. The lock and debug blobs are
opaque. The bundle hash denotes the PLAN-92 manifest.

A source result starts with a byte. Tag 0 (found) carries the bundle hash,
bundle, compiler version text, optional declaration (module and export text) and
optional debug blob. Tags 1 (no source) and 2 (the uniform reason `refused`) end
the required payload. The server decides access under LABEL-96.

A save result starts with a byte. Tag 0 (accepted) carries the root plan hash, a
list of sub-plan hashes, the updated lock blob and the diagnostics. Tag 1
(rejected) carries diagnostics including at least one error. Tag 2 (busy)
carries a u32 delay in milliseconds. Tag 3 (mismatch) carries the expected hash,
compiled hash and compiler version text. Tags 4 (refused) and 5 (fault) end the
required payload. Diagnostics are a list of file text, one-based u32 line and
UTF-16 column, rule text, severity byte (0 error, 1 notice) and message text.

A successful `check` uses result tag 4 with the check flag and a report
containing a plan hash and no refusal. The reply has no install receipt.
Optional field 17 carries a nonempty list of diagnostics in the same format, all
with severity 1. A reader that skips this field still sees a preview. An
installing save includes its notices in the accepted result. A receipt recovered
without compiling can omit the notices. If the notices exceed the reply limits,
the server substitutes a short notice when it fits. The server reserves nine
bytes for session routing. To fit a committed receipt without notices, it can
omit the change report and then the bundle ID and echoed client event ID. The
receipt retains its revision, lock and plan hashes.

`RowClientHost.fetchSource(planHash, space?)` and
`RowClientHost.savePattern({ entry, modules, lock?, lockMode?, expectedPlanHash?, space? })`
infer a single subscribed space. Otherwise the caller supplies the space.
Modules are a map from paths to byte arrays. Save initializes a missing lock or
updates a supplied one by default. The host retries a busy save with the same
bytes after the given delay. A disconnect, sequence gap or close rejects
outstanding requests and cancels retries.

## Server message blobs

The dictionaries and row payloads live inside the blobs that the TypeScript
transport carries unchanged.

- Plans are a list of digest and executable blob pairs. Executables use the
  canonical IR codec. New plans are verified together with their imports.
- Labels are a list of u32 class number and binary label blob pairs. Class zero
  denotes the public label. The server encoder takes checked batches. Release
  checks visible rows and support rows with the current authenticated access and
  the subscribed view's verified projection before encoding either list. Each
  recipient retains the admitted images, label dictionary, and originating
  subscription of each pending event. Frame checks apply edits to a copy of that
  state, check removals against the prior image and references and allocations
  against the resulting image, and return the successor for the sender to retain
  after delivery.
- The first message's identifiers blob carries session identifier, principal
  text, space identifier, instance identifier, plan hash, u32 view number, a
  list of parameter values, optional row identity cursor, and optional u32
  count, then the policy record. A nonempty frame identifiers blob is a list of
  u32 subscription and policy record pairs. A split frame carries the full
  dictionary. Each fragment installs only its subscriptions' policy records.
  Behind the floors, a policy record can carry a list of 32-byte row identities
  in ascending order, marked by the reserved u32 0xFFFFFFFB. Optional references
  in the values of the page name these rows, and this reader does not find them
  (DATA-15). Only a session that understands `removed-rows` gets the list
  (CONN-5). A session that another server routes gets no such list, even if it
  understands `removed-rows`. A list of u32 view numbers marked by 0xFFFFFFFA
  names the views that the page computes, for a session that understands
  `computed-views`. A list marked by 0xFFFFFFF9 has the addresses of the links
  in these views, for a session that understands `computed-links`. Each address
  is a blob with a list of the rows that links name, and one that lacks its row
  ends with `cfrow1:`. A blob marked by 0xFFFFFFF8 has the values that the
  server looked up for these views and for the handlers of the page, for a
  session that understands `looked-up-values`: a list with the values of wishes,
  then a list of instances with the values of their fields. A value that says
  why it is missing has exactly one label. Every first message of one session
  names the same session identifier, whichever space and instance it is for.
  When a policy carries child slots or member bindings, their tables follow the
  policy records in subscription order. If any child has a durable event target,
  one more table per policy follows in the same order. Each entry pairs a
  32-byte child plan hash with a 32-byte instance ID.
- A first or correlated delta carries the subscribe or window request ID it
  answers. Zero on a delta denotes an unsolicited update. The server checks the
  requested slice and the browser applies the same window to its confirmed query
  output. A window refusal retains the current image. Optional first changes
  encode a render batch in a fresh mount namespace. On delivery one the host can
  paint it immediately. It decodes the whole batch before it applies a command.
  If it cannot, it paints nothing and gives the core the message without the
  changes. The core's first tick then contains the whole render. With changes,
  the core renders the admitted image and compares the result with the batch. If
  they are equal, its first tick is empty. If they differ, its first tick begins
  with an Unmount of instance 0 and contains the whole render. The core ignores
  the changes in later deliveries, which use the session's existing mount
  namespace.
- First rows and support rows are lists of rows. A row is u32 relation, row
  identity, u64 version, u32 existence class, optional u64 occurrence position,
  optional i64 expiry in seconds, and a list of fields. At or after expiry the
  row is unavailable. Each field is u32 field number, u32 label class, and
  optional stored value. Handler support rows are excluded from view membership
  even when their relation is visible.
- Each field of a view row update is its u32 field number and a presence byte.
  Presence 0 removes the field, and nothing follows. Presence 1 is followed by a
  state byte. After state 0 or 1 comes an optional stored value, which is a
  presence byte and then the value if there is one. State 1 marks that the value
  is inside an optional field. After state 2 comes a reason byte and no value (0
  pending, 1 syncing, 2 refused, 3 error, 4 obsolete). After each state come the
  list of labels and the list of row references. A field with a reason has
  exactly one label, which is the label of the reason.
- With `compact-views`, view edit tag 6 carries an ordinary update (tag 2)
  without the row identifier. The immediately preceding edit in the same window
  must be a placement (tag 1) of that row. A field with one label and no
  references can use presence 2, the same state and value as presence 1, and the
  single label index with its definition on first use. Presence 3 (text) and 4
  (wrapped text) carry a UTF-8 blob and the same single label. All three omit
  the two list counts. Each text is encoded independently and the limit still
  counts UTF-16 code units. Unpaired surrogates travel as UTF-16. These forms
  apply to checked view edits, including mounted windows. Stored rows and the
  edits of a tab use their own encodings.
- A frame delta is a list of row edits. Tag 0 carries a row. Tag 1 carries a u32
  relation and a row identity to remove. Tag 2 carries a support row. A tag 0
  update preserves an existing row's support status. Tag 3 carries the edits of
  the views. Tag 4 carries a blob with the values that one event of this session
  left in the session fields of its own instance: the identifier of the event, a
  plan hash, and a list of values. A value is a u32 relation, a u32 field, the
  state and value of a view field, a list of label blobs, and a list of row
  references, each with its u32 relation. Tag 5 carries a blob with the changes
  that the event made in the tab. The same identifier and plan hash precede a
  byte that is 1 if a list of lists follows and 0 otherwise. The lists have
  ascending relations. Each is a u32 relation, a label blob that says who may
  know its rows, a byte that is 1 if the tab may not learn the changes and 0
  otherwise, and its steps in order. A list with flag 1 has zero steps. A step
  is a byte and the 32-byte identifier of a row. After 0, which removes the row,
  nothing follows. After 1 the row stays in its place. After 2 it is new and the
  last one, and the 32-byte site and the u64 number of its creation follow, as
  in a receipt. After 3 it goes behind the row whose identifier follows. Then 1,
  2 and 3 have a strictly ascending list of u32 field numbers. Each number is
  followed by a byte that is 0 if the tab may not learn the value, or 1 followed
  by the field state and value, label blobs and row references of tag 4. The
  relation and field numbers do not repeat here. In both tags the references
  ascend strictly by row identifier. After the optional lists comes a list of
  the fields whose values the tab keeps, each a u32 relation and a u32 field.
  Both this list and the fields of tag 4 ascend strictly by relation and field.
  The server sends tag 5 only to a session that names `tab-list-changes`. A tag
  5 blob always begins with the event identifier and plan hash.
- Tag 6 carries what the event left for an instance if a handler of the event
  called its verb and the verb changed the tab (CLIENT-54). That instance can be
  the event's own. The tag has a blob with the 32-byte identity of the instance,
  a byte 4 or 5, the blob that this tag has, and a list of the fields that
  called verbs wrote, each a u32 relation and a u32 field. The server sends tag
  6 only to a session that understands `called-values`.
- A zero-length frame delta blob leaves rows unchanged. To confirm a window
  change, the correlated delta appends an optional 32-byte cursor and a u32
  count after the edit list, including an explicit zero edit count when the rows
  are unchanged.
- A stream's hole blob carries an instance reference and a u32 hole number.

Stored value tags are 0 unit, 1 Boolean byte, 2 i64, 3 binary64, 4 text, 5 blob
bytes, 6 row identity, 7 u32 enum, 8 i64 decimal coefficient plus u32 scale, 9
list of u32 field number and stored value pairs, 10 list of optional stored
values, 11 u32 union tag and optional stored value, 12 list of binary32 bit
patterns in u32, and 13 opaque blob.

## Policy evidence

A policy record carries u64 policy position, u64 grant position, u64 time in
seconds, u32 partition, an access blob, a list of u32 policy and class pairs,
and a list of u32 policy and integrity floor blob pairs. An access blob is a
list of principal facts, a list of display facts, then a list of required
integrity patterns. A floor is a list of patterns. A label is a list of clauses
(each a list of atoms), then a list of integrity witnesses. Each evidence blob
is limited to 65,536 bytes and consumes its entire payload.

[The binary evidence codec](src/browser/evidence.rs) fixes field order and
variant tags. Atom tags 0 through 5 are user text, service text, display user
text, u64 expiry, u64 time to live, and runtime environment. Runtime tags 0
through 2 are local, confidential, and server. Witness and pattern tags 0
through 3 are policy certification, authorship, external ingest, and runtime
image. Pattern tag 4 is a concept URI. External ingest tags 0 and 1 denote a
channel and a pinned fetch. All tags are bytes.

After the floors come the parts that not every policy has, in this order. Each
starts with a u32 that no count can have:

| First u32    | Part                                                                                                                                                                                      |
| ------------ | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `0xfffffffe` | The role of the viewer as a byte: 0 sender, 1 reader, 2 writer, 3 owner                                                                                                                   |
| `0xfffffffd` | The members of the space: a list of 32-byte identifier, role byte, and subject byte. Subject 0 is everybody, 1 has a 32-byte principal, and 2 has the name of a group as text             |
| `0xfffffffc` | The places whose embedded pattern is not drawn: a list of u32 parent, u32 template, 32-byte row and u32 slot                                                                              |
| `0xfffffffb` | The removed rows that the rows of the page refer to: a list of 32-byte rows                                                                                                               |
| `0xfffffffa` | The views that the page computes: a list of u32                                                                                                                                           |
| `0xfffffff9` | The addresses of links: a list of UTF-8 blob and list of 32-byte rows or instances. An address that ends in `cfrow1:` lacks the identifier of its row, which the reader adds for each one |
| `0xfffffff8` | The looked-up values, in a blob                                                                                                                                                           |
| `0xffffffff` | The windows of instances and patterns that the server draws inside the page, as listed below                                                                                              |

A window is a u32 parent, u32 template, 32-byte row, u32 slot, 32-byte instance,
32-byte plan hash, u32 view and its view changes. Parent 0 is the page, and n is
the nth window of this list. In a frame that reuses windows, a parent of
`0xffffffff` stands for a whole window of the preceding policy and is followed
by its u32 index. A parent of `0xfffffffe` does the same with a new u32 parent
before the index.

A list of u32 input, u32 relation and u32 field ends the record.

The blob of looked-up values is a list for the wishes, then a list of instances.
An instance is a 32-byte identifier, a u32 interface and a list. Each entry of
these lists is a u32 input or export field, and a byte. 0 says that the page no
longer has the value. After 1 and 2 come the field state and value of a view
field and a list of labels. With 2, the last label is that of the fact that the
person may read the field. A label is its u32 number, with its definition on
first use. In a frame, this part and the addresses have only what changed, and
an address without text is gone.

## Render batch

A render batch is a list of template registrations then a list of commands. Each
registration carries plan hash, u32 template number, u32 view number, the root
node, a list of holes, a list of constants, and a list of case names. Each hole
is u32 hole number, u32 field number, u32 type number, and sink tag. Sink tags
are 0 text, 1 attribute, 2 URL, 3 style, 4 trusted with u32 policy, and 5
component property with property text. A constant is a u32 constant number and a
value. A case name is u32 hole number, u32 tag, and name text, for each case of
a hole whose type is a string literal union. The host uses it to compare a
confirmed tag with the name a person read.

The browser ABI uses these template node tags.

| Tag | Payload                                                                         |
| --- | ------------------------------------------------------------------------------- |
| 0   | Element tag text, attributes, events, children                                  |
| 1   | Text                                                                            |
| 2   | u32 hole                                                                        |
| 3   | u32 selector hole, list of u32 tag and u32 template pairs, optional u32 default |
| 5   | u32 sub-plan use                                                                |
| 6   | Children                                                                        |
| 7   | Component name text, properties, events, children                               |
| 8   | u32 member hole, u32 interface, u32 view                                        |
| 9   | Guest frame and events                                                          |
| 10  | List with u32 view, u32 item template and u32 projection window ID              |

The core assigns each list a positive window ID with `views::window_id`. The
host uses this ID for review bindings. Zero identifies the subscription. Tag 4
is reserved. Optional first changes use the same render encoding as a tick. The
core compares the supplied bytes with its own rendering.

Children are lists of nodes. Attributes and properties are lists of name text
and attribute pairs. Attribute tag 0 carries a u32 constant and tag 1 carries a
u32 hole. Tag 2 carries a u32 hole and the shape of its value. A shape is a name
text, a kind text and a list of shapes, as in a guest binding. Record fields and
union cases are in plan order, and each child of a `literal` shape names an enum
case. The client uses the shape to restore field and case names before it sets
the property. Kind `value` marks a part that it passes on unchanged. Only a
component's property can carry tag 2, and its hole must have the component
property sink. The verifier refuses a plan that uses the tag on a native element
or for another sink, whose shape does not match the type of the hole, or whose
shape has more than 32 levels. An optional record field counts as two levels.
The client does not set a property when the value does not match the shape. It
reports a `sink-violation` instead. Events are lists of event name text and
bindings. A binding starts with target tag 0 and u32 handler, tag 1 for verb
reference, or tag 2 for field reference. The target is followed by u32 argument
row type, a list of argument fields, a list of lookups, a list of session reads,
and a prediction tag. Each lookup is a u32 query and a list of u32 parameter
numbers with tagged sources. Each session read is a u32 relation and u32 field.
An argument field is a u32 field number and a tagged source. Source tags 0
through 4 are column (u32), compute (u32), handle (text), constant (u32), and
payload (text). Prediction tags are 0 confirmed only, 1 with a list of u32 hole
numbers, and 2 session local.

| Command     | Tag | Payload                                                              |
| ----------- | --- | -------------------------------------------------------------------- |
| Mount       | 0   | u32 instance, plan hash, u32 template, parent                        |
| Unmount     | 1   | Instance reference                                                   |
| SetHole     | 2   | Instance reference, u32 hole, value                                  |
| SetRegion   | 3   | Instance reference, u32 region, optional u32 arm                     |
| ListInsert  | 4   | List reference, row identity, optional row identity before, u32 item |
| ListMove    | 5   | List reference, row identity, optional row identity before           |
| ListRemove  | 6   | List reference, row identity                                         |
| Rekey       | 7   | List reference, old row identity, new row identity                   |
| Refused     | 8   | Optional event identifier and the event reply reason                 |
| Threw       | 11  | Text with the message of a handler that refused in the browser       |
| Outdated    | 12  | Nothing. See below                                                   |
| Baseline    | 13  | Nothing. The batch replaces a view or what a control stands for      |
| TextLost    | 15  | Nothing. See below                                                   |
| ViewRefused | 16  | u32 subscription whose view is withheld                              |
| Ended       | 17  | u32 subscription ended by the server                                 |
| Unreturned  | 18  | Event identifier. See below                                          |
| Restated    | 19  | Blob with an `event` message. See below                              |

An Outdated command answers a gesture that lacks evidence for what it would act
on. Its element is gone or stands for another row, template, handler or view. A
binding the element never offered gives a Refused command. Both outcomes use a
successful reply envelope.

A TextLost command follows the first paint of a new version of the pattern that
has no place for a text that the person typed (CLIENT-26).

An Unreturned command names an event that was saved without telling the page
what it changed in the tab. The core could not find it out itself. The host
shows a message if it had to ask for the outcome (CLIENT-144).

A Restated command has the new message of a pending event. The server had
answered the first one with `rejected` and the reason `dependency`, because it
lacked what an earlier event left in the tab (CLIENT-53). The host keeps the
event pending after that answer. It replaces the message, keeps the evidence,
the branch and the number of the delivery that it had added, and sends it. A
Refused command for the event says that the answer is final.

No view has instance 0. An Unmount of it is only the first command of the core's
first tick. It tells the host to remove everything that it painted from the
changes of the first message, with the templates, before it applies the other
commands.

A parent starts with a one-byte tag. The slot number in tag 3 also identifies
the slot of the application step. The step extends the path inherited from the
parent instance.

| Parent                        | Tag | Payload                                                        |
| ----------------------------- | --- | -------------------------------------------------------------- |
| Root                          | 0   | u32 subscription                                               |
| List item                     | 1   | List reference                                                 |
| Slot                          | 2   | Instance reference, u32 slot                                   |
| Slot with an application step | 3   | Instance reference, u32 slot, u32 owner template, row identity |

A Refused command carries the class and detail of an action. The host reads the
code and bound of a subscription refusal from the server message. Ended tells
the renderer which subscription to retire. A window refusal keeps the current
drawing and produces no action notice. Value tags are 0 undefined, 1 Boolean
byte, 2 i64, 3 binary64, 4 text, 5 blob bytes, 6 null, 7 u32 enum, 8 a list of
values, 9 a list of u32 field and value pairs, and 10 u32 relation and row
identity.

| Value tag | Payload                                                                    |
| --------- | -------------------------------------------------------------------------- |
| 11        | List of text keys and values                                               |
| 12        | u32 union tag and payload value                                            |
| 13        | i64 decimal coefficient and u32 scale                                      |
| 14        | i64 time                                                                   |
| 15        | i64 date                                                                   |
| 16        | List of key and value pairs                                                |
| 17        | Optional 32-byte model digest and list of binary32 bits in u32             |
| 18        | Reason byte, from zero in order pending, syncing, refused, error, obsolete |
| 19        | Trusted u32 policy and text                                                |
| 20        | u32 relation and allocation cause                                          |
| 21        | Row target, u32 field and writable flag                                    |
| 22        | 32-byte verb or same-space instance handle                                 |
| 29        | Event argument with a 32-byte target space and a 32-byte instance ID       |

A row target is a confirmed reference (10) or a provisional reference (20). An
allocation cause carries an event identifier blob, a 32-byte site and a u64. The
u64 holds the place of the row (CLIENT-46) in bits 24 to 62 with bit 63 set, and
the ordinal at that site below them. It is the ordinal alone for a row without a
place. A provisional owning row uses that cause as the contents of its identity
blob. A confirmed owning row uses 32 bytes. A committed outcome's allocation
blob is empty or a list of 32-byte site, u64 ordinal and 32-byte confirmed
identity triples. The enclosing outcome names the event. Reconciliation matches
site and ordinal independently of list order. The server finds a named row by
event, site and place, and does not compare the ordinal beside the place.

The [TypeScript codec](browser-codec.ts) implements `HostCoreCodec` for these
bytes.
