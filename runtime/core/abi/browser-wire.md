# Browser CRAB v1 payloads

The four browser exports use the same owned buffers as the scalar ABI. A request
starts with `CRAB 01`. A reply starts with that header and a status byte. Status
zero introduces the payloads below. Status one uses the scalar ABI error
envelope.

## Primitives

Unsigned integers, signed 64-bit integers, and binary64 use little-endian bytes.
A blob is a u32 byte length followed by its bytes. Text is a u32 count of UTF-16
code units followed by those little-endian code units. An identifier is a blob
of one to 4,096 bytes. A list has a u32 element count followed by its elements.
An optional field has a flag byte and its value if the flag is one. Plan hashes
and row identities are 32 raw bytes unless specified as blobs. Text is limited
to 32,768 code units and lists to 65,536 elements. The value and instance codecs
limit nesting to 32 levels.

## Requests and replies

- `deliver` accepts a [server message](../../row-client/src/protocol/codec.ts)
  with two local changes. The host owns the transport sequence and correlates
  request IDs before dispatch. It replaces the sequence with a contiguous u64
  delivery number starting at one. The tag's high nibble identifies a live
  delivery (0), replacement first (1), deferred frame fragment (2), or window
  refusal (3). The reply echoes the applied number followed by a sorted list of
  plan hashes. If the core canceled events, a list of their identifiers follows
  the hashes. A gap or repeat fails the call. The host advances confirmed
  positions, settles events, and stops retries for canceled events on this
  acknowledgment, before the next paint.
- `submit` accepts a binary64 host time in milliseconds, an instance reference,
  a u32 binding index, its event type as text, a list of named handles, and a
  list of named payload fields. Each entry is text then a value. Payload values
  use tags 0, 1, 2, 3, 4, 5, and 8 below. Handles use tags 10, 21, and 22. The
  core resolves each reference against the mounted row or one of its reference
  fields. Missing or ill-typed arguments refuse only that gesture. The reply is
  a render batch followed by an optional u32 subscription number and a blob
  containing the complete CRAB `event` message. The event's `arguments` blob is
  a list of u32 field numbers and values. A reference target prefixes that list
  with u32 0xffffffff and one target — tag 0 with u32 handler and captured value
  list, tag 1 with a 32-byte verb handle, or tag 2 with row target and u32
  field. The session input blob is empty or a list of row target, u32 field, and
  value triples. An expected refusal succeeds with a Refused command and no
  outbound event.
- `tick` accepts only the binary64 host time and replies with a render batch.
  When a future stored deadline exists, the earliest one follows the batch as
  u64 seconds. The host schedules another paint at that deadline, even if the
  transport is idle.
- `unsubscribe` accepts tag 0 with a u32 subscription or tag 1 with a session
  identifier. It replies with a render batch.

An instance reference is tag 0 and a u32 explicit mount, or tag 1 and an
instance reference followed by a u32 region number. A list reference is an
instance reference followed by a u32 list number. The TypeScript adapter
represents binary identifiers as lowercase hex.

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
- A first or correlated delta carries the subscribe or window request ID it
  answers. Zero on a delta denotes an unsolicited update. The server checks the
  requested slice and the browser applies the same window to its confirmed query
  output. A window refusal retains the current image. Optional first changes
  encode a render batch in a fresh mount namespace. On delivery one the host can
  paint it immediately. The core checks the batch against the admitted image and
  adopts those mounts. Later deliveries use the session's existing mount
  namespace.
- First rows and support rows are lists of rows. A row is u32 relation, row
  identity, u64 version, u32 existence class, optional u64 occurrence position,
  optional i64 expiry in seconds, and a list of fields. At or after expiry the
  row is unavailable. Each field is u32 field number, u32 label class, and
  optional stored value. Handler support rows are excluded from view membership
  even when their relation is visible.
- A frame delta is a list of row edits. Tag 0 carries a row. Tag 1 carries a u32
  relation and a row identity to remove. Tag 2 carries a support row. A tag 0
  update preserves an existing row's support status. A zero-length blob leaves
  rows unchanged. To confirm a window change, the correlated delta appends an
  optional 32-byte cursor and a u32 count after the edit list, including an
  explicit zero edit count when the rows are unchanged.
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
is limited to 4,096 bytes and consumes its entire payload.

[The binary evidence codec](src/browser/evidence.rs) fixes field order and
variant tags. Atom tags 0 through 5 are user text, service text, display user
text, u64 expiry, u64 time to live, and runtime environment. Runtime tags 0
through 2 are local, confidential, and server. Witness and pattern tags 0
through 3 are policy certification, authorship, external ingest, and runtime
image. Pattern tag 4 is a concept URI. External ingest tags 0 and 1 denote a
channel and a pinned fetch. All tags are bytes.

## Render batch

A render batch is a list of template registrations then a list of commands. Each
registration carries plan hash, u32 template number, u32 view number, the root
node, a list of holes, and a list of constants. Each hole is u32 hole number,
u32 field number, u32 type number, and sink tag. Sink tags are 0 text, 1
attribute, 2 URL, 3 style, 4 trusted with u32 policy, and 5 component property
with property text. A constant is a u32 constant number and a value.

The template node tags follow the Rust IR:

| Tag | Payload                                                                         |
| --- | ------------------------------------------------------------------------------- |
| 0   | Element tag text, attributes, events, children                                  |
| 1   | Text                                                                            |
| 2   | u32 hole                                                                        |
| 3   | u32 selector hole, list of u32 tag and u32 template pairs, optional u32 default |
| 4   | u32 view, u32 item template                                                     |
| 5   | u32 sub-plan use                                                                |
| 6   | Children                                                                        |
| 7   | Component name text, properties, events, children                               |
| 8   | u32 member hole, u32 interface, u32 view                                        |

Children are lists of nodes. Attributes and properties are lists of name text
and attribute pairs. Attribute tag 0 carries a u32 constant and tag 1 carries a
u32 hole. Events are lists of event name text and bindings. A binding starts
with target tag 0 and u32 handler, tag 1 for verb reference, or tag 2 for field
reference. The target is followed by u32 argument row type, a list of argument
fields, a list of lookups, a list of session reads, and a prediction tag. Each
lookup is a u32 query and a list of u32 parameter numbers with tagged sources.
Each session read is a u32 relation and u32 field. An argument field is a u32
field number and a tagged source. Source tags 0 through 4 are column (u32),
compute (u32), handle (text), constant (u32), and payload (text). Prediction
tags are 0 confirmed only, 1 with a list of u32 hole numbers, and 2 session
local.

| Command    | Tag | Payload                                                              |
| ---------- | --- | -------------------------------------------------------------------- |
| Mount      | 0   | u32 instance, plan hash, u32 template, parent                        |
| Unmount    | 1   | Instance reference                                                   |
| SetHole    | 2   | Instance reference, u32 hole, value                                  |
| SetRegion  | 3   | Instance reference, u32 region, optional u32 arm                     |
| ListInsert | 4   | List reference, row identity, optional row identity before, u32 item |
| ListMove   | 5   | List reference, row identity, optional row identity before           |
| ListRemove | 6   | List reference, row identity                                         |
| Rekey      | 7   | List reference, old row identity, new row identity                   |
| Refused    | 8   | Optional event identifier                                            |

A parent is tag 0 for a root or tag 1 followed by a list reference. A refusal
carries the uniform reason. Value tags are 0 undefined, 1 Boolean byte, 2 i64, 3
binary64, 4 text, 5 blob bytes, 6 null, 7 u32 enum, 8 a list of values, 9 a list
of u32 field and value pairs, and 10 u32 relation and row identity.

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
| 22        | 32-byte verb handle                                                        |

A row target is a confirmed reference (10) or a provisional reference (20). An
allocation cause carries an event identifier blob, a 32-byte site and a u64
ordinal at that site. A provisional owning row uses that cause as the contents
of its identity blob. A confirmed owning row uses 32 bytes. A committed
outcome's allocation blob is empty or a list of 32-byte site, u64 ordinal and
32-byte confirmed identity triples. The enclosing outcome names the event.
Reconciliation matches site and ordinal independently of list order.

The [TypeScript codec](browser-codec.ts) implements `HostCoreCodec` for these
bytes.
