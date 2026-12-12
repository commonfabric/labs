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
and row identities are 32 raw bytes unless specified as blobs.

## Requests and replies

- `deliver` accepts the complete server message from
  [the row-client protocol codec](../../row-client/src/protocol/codec.ts). Its
  payload is a list of plan hashes sorted by their raw bytes.
- `submit` accepts a binary64 host time in milliseconds, an instance reference,
  a u32 binding index, its event type as text, a list of named handles, and a
  list of named payload fields. Each entry is text then a value. Gesture values
  use tags 0, 1, 2, 3, 4, 5, and 8 below. Its reply is a render batch followed
  by an optional u32 subscription number and a blob containing the complete CRAB
  `event` message. The event's `arguments` blob is a list of u32 field numbers
  and values.
- `tick` accepts only the binary64 host time and replies with a render batch.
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
- Labels are a list of u32 class number and canonical kernel label JSON blob
  pairs. Class zero denotes the public label.
- The first message's identifiers blob carries session identifier, principal
  text, space identifier, instance identifier, plan hash, u32 view number, a
  list of parameter values, optional row identity cursor, and optional u32
  count. The frame identifiers blob is reserved.
- First rows and support rows are lists of rows. A row is u32 relation, row
  identity, u64 version, u32 existence class, optional u64 occurrence position,
  and a list of fields. Each field is u32 field number, u32 label class, and
  optional stored value.
- A frame delta is a list of row edits. Tag 0 carries a row. Tag 1 carries a u32
  relation and a row identity. A zero-length blob leaves rows unchanged.
- A stream's hole blob carries an instance reference and a u32 hole number.

Stored value tags are 0 unit, 1 Boolean byte, 2 i64, 3 binary64, 4 text, 5 blob
bytes, 6 row identity, 7 u32 enum, 8 i64 decimal coefficient plus u32 scale, 9
list of u32 field number and stored value pairs, 10 list of optional stored
values, 11 u32 union tag and optional stored value, 12 list of binary32 bit
patterns in u32, and 13 opaque blob.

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
fields, and prediction tag. An argument field is a u32 field number and a tagged
source. Source tags 0 through 4 are column (u32), compute (u32), handle (text),
constant (u32), and payload (text). Prediction tags are 0 confirmed only, 1 with
a list of u32 hole numbers, and 2 session local.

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

The transport's `FirstMessage.changes` and committed outcome allocations are
reserved by the current adapter. It computes render changes from confirmed rows.
The host obtains defaults for template properties that only the executor
consumes from the renderer's IR.

The [TypeScript codec](browser-codec.ts) implements `HostCoreCodec` for these
bytes.
