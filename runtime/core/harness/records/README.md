# harness-records

The Rust types of everything the agent harness writes down or sends: every
record of a run, every message of the control protocol, and every body of the
external tools protocol. Each type has a JSON Schema, and the schemas are
committed, so that a program in another language can read the records without
this crate (RUN-17 in
`docs/specs/compiled-row-runtime/28-harness-runs-and-records.md`).

## What the crate holds

| Module       | Types                                                                                                                                                          |
| ------------ | -------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `ids`        | Identifiers of sessions, turns, runs, requests, events, and calls; classes, digests, and times                                                                 |
| `label`      | A label in the kernel's serialized form, with a schema written by hand                                                                                         |
| `prompt`     | Prompt parts and the kernel's evidence for one                                                                                                                 |
| `profile`    | A profile and everything it holds                                                                                                                              |
| `snapshot`   | The snapshot of a session                                                                                                                                      |
| `tool`       | Tool descriptors, the context of a call, tool outcomes, trust kinds                                                                                            |
| `loop_tools` | The loop's tools: their descriptors and inputs, and the classes the loop gives a failure of a run, a refusal of a call or of a request, and a withheld outcome |
| `usage`      | Usage records and totals                                                                                                                                       |
| `run`        | Failures, decisions, model attempts and messages, tool call records, handles, child records, reports                                                           |
| `event`      | Stored events and notices                                                                                                                                      |
| `sent`       | What a caller is sent of a stored event and of a terminal report                                                                                               |
| `control`    | The control protocol: requests, responses, frames, and the parameters and result of each method                                                                |
| `external`   | The bodies of the external tools protocol                                                                                                                      |
| `export`     | The files of an export, the transcript, the usage of a session, and the record of a removed session                                                            |
| `worker`     | The worker's claim on a request and its result                                                                                                                 |
| `raw`        | JSON that is kept as the text that arrived, and the caller's record                                                                                            |
| `schema`     | The name and revision of a schema, and the stamp a record carries                                                                                              |

The crate holds no behavior beyond encoding and decoding. A type may refuse a
malformed value when it decodes, and may offer a constructor. What two crates
must agree on is stated here once: the order of the effect classes
(`EffectClass`), the descriptors of the loop's tools (`LoopTool::descriptor`),
the header and the scheme of a tool endpoint's secret, the digest of some bytes
(`Digest::of`), and which sources a report lists (`ReportedSources::add`). A
stored record converts to the form a caller is sent, and the conversion copies
members and decides nothing. A check, a decision, a default that depends on a
session, and anything that reads a file or a clock belong to the crate that uses
the record. No type is named for a product.

The crate is empty on WebAssembly. A label can hold the kernel's atom for prompt
influence, and the kernel defines that atom only in its native build.

## How a record is written

- A member of an object is written in snake case, and so is the key that selects
  a variant, as in `{"tool_endpoint": {...}}`.
- A value of an enumeration is written in kebab case, as in `enforce-strict`.
  Tool names are the exception: `submit_result`.
- A recorded terminal state is written `cancelled`.
- A time is a count of milliseconds since the Unix epoch.
- A label is the kernel's `Label` exactly as the kernel serializes it.
- A member that is absent is left out. It is not written as `null`. A member
  that holds any JSON value is the exception, such as the result a run
  submitted: there `null` is a value, and decoding keeps it apart from a member
  that is absent.
- A number with a stated range is refused outside it by the decoder and by the
  schema: a share is greater than 0 and at most 1, and a step and an attempt's
  number are counted from 1.

A protocol message and a record tolerate a member they do not know, so a reader
of one revision can read what a later one wrote (RUN-6). A profile and
everything inside one refuse an unknown member (T-RUN-14), and so does a label.
The object that selects a variant by its one key, as in `{"receipt": {...}}`,
holds that key and no other everywhere.

What a profile and a record both state has a type for each: `ProfileOwed` in a
profile and `Owed` in a failure and a tool descriptor, and `Limits`,
`NetworkPosture`, and `ContextReplacement` in a profile and `DescribedLimits`,
`DescribedNetwork`, and `DescribedContextReplacement` in the capability
description. The profile's type refuses an unknown member and the other skips
it. The schema test permits closed objects only in profiles, labels and command
sinks.

A provider can declare a `sink` on a `change` tool in `GET /tools`. The reader
also accepts `write` for this effect. A malformed sink, or one on another
effect, leaves the tool listed without a sink. The snapshot binds the sink
separately from the descriptor the model receives. A changed sink withdraws the
offer. See [the catalog example](examples/ToolList.notes.json).

An authorized submitter may declare `prompt_confidentiality` (also read as
`promptConfidentiality`) on `session.open`. The profile's declaration is fixed
across resumes. A request declaration must agree with any fixed label and be
repeated on `turn.start` and `turn.message`, including retries. A named profile
with a fixed label supplies it for every turn when the submitter leaves the
declaration to the deployment. The harness checks the declaration against the
ceiling even when `parts` is empty. A decision about the declaration has subject
`"prompt"`. An empty array declares public text. The reader rejects an explicit
`null`. An omitted declaration or an observation with `label_assumed` leaves the
input label incomplete. The harness carries this uncertainty across turns and
through delegation. When the harness replaces a view with a withholding notice,
the assumption stays on the held value. A write that references its handle has
an incomplete label. A provider's own `withheld` disposition still lets its view
enter the conversation.

A [tool outcome](examples/ToolOutcome.parts.json) can name a field by JSON
Pointer relative to `view.fields` or a span by its index in `view.text`. Each
entry in `parts` names one place and an index in `labels`. It can also give an
origin. The outer `label` covers membership, order, count and the rest of the
view. The loop checks enclosing parts first. It gives one handle to each
withheld subtree, including all nested parts and their references. A raw event
can carry the original view in `part_view` when its size requires a file.

For a tool with a sink, the [call request](examples/CallRequest.note.json)
carries the known label in `ifc`. A complete label includes the verified prompt
slots' influence in `integrity`. Only a direct command supplies command
authority. An incomplete label has `complete: false` and no integrity evidence.
The
[conformance statement](../../../../docs/specs/compiled-row-runtime/conformance-statement.md#deviations-and-retirement)
describes the host's obligations and the provisional gate.

A profile holds the secret of a tool endpoint, written `{"value": "..."}`. A
snapshot holds the profile it was opened from with the digest of each secret,
written `{"digest": "..."}`, and its type and its schema admit nothing else
there: the snapshot's profile is `SnapshotProfile`, which is
`Profile<SecretDigest>`. `Profile::map_secrets` makes one from a profile.

A request's parameters, a response's result, and the caller's record are kept as
the JSON text that arrived (`RawJson`). Decode a type that holds one from text
with `serde_json::from_str`, which keeps the bytes. Decoding one from a
`serde_json::Value` writes the text again, with the members of each object in
the order the `Value` holds them.

## What a caller is sent

The store and an export hold an `Event`, a `TerminalReport`, and the `Snapshot`.
A message of the control protocol holds none of them. It holds a `SentEvent`, a
`SentReport`, and a `SessionState`, which are types of their own with no member
for a label, a raw record, what a decision was made on, how a resource is found,
what a run read, the operator's detail of a failure, or a profile (RUN-10). A
`SessionState` holds the session's ceiling and no other label.
`ShownEvent::from(&event)` and `WithheldEvent::from(&event)` make the two forms
of a sent event from a stored one. Whether an event is withheld is the harness's
decision.

`tests/schemas.rs` walks the schemas that the messages reach and fails when one
reaches a record that an export alone holds, or a label in a place the test does
not list (T-RUN-6). A new member of a stored record that a caller may see is
added to the sent type as well, and the same test file fails until it is.

## An image of a prompt part

A prompt part that is an image carries the image's bytes in `data`, as base64,
unless the session holds the file already. A `RecordedPart` has no such member.

## An attachment of an external tool

On both `POST /calls` and `GET /calls/{id}`, a `ToolOutcome` with attachments
carries an `attachment_data` array. It holds one standard padded base64 string
per entry in `view.attachments`, in the same order. Omit it for a view without
attachments. The provider checks each decoded length against `bytes` and the
SHA-256 digest against `digest` before storing the files. Stored outcomes keep
only the attachment metadata. See the
[example](examples/ToolOutcome.attachment.json) and the
[standalone endpoint and schema release](../reference-endpoint/README.md).

## Schema names and revisions

Every top-level type implements `Record`, which gives it a name and a revision.
The name is the type's name and the key of its schema. The list of them is
`RECORDS` in `src/lib.rs`.

A record that is stored or exported as a document of its own carries a member
`schema`, as in `{"schema": {"name": "Snapshot", "revision": 1}}`. The field's
type is `Stamp<Self>`. Decoding refuses a document that names another schema,
and keeps the revision the writer stated. A profile carries no stamp, and
neither does a message of a protocol, with one exception: the result of
`describe` is a `CapabilityDescription`, which carries its stamp. It lists every
schema with its revision (`schema_revisions()`), and that list is what a caller
compares.

## The committed schemas

`schemas/harness-records.schema.json` is one JSON Schema document (draft
2020-12) with the schema of every type under `$defs`. `schemas/index.json` lists
the top-level schemas with their revisions, each method of the control protocol
with the schemas of its parameters and its result, each request of the external
tools protocol, and each file of an export.

The schemas are one bundle and not one file per type because most types are
shared: a label, an identifier, or a tool outcome is part of many records. In
one document each is defined once and every reference is a `#/$defs/...`
reference in the same file, so a reader needs no resolver across files.

The schemas use a small set of keywords. The validator in `tests/support` and
the reader in `read_examples.py` both stop at a keyword they do not implement,
so a new keyword must be added to both.

## Examples

`examples/` holds at least one document of every top-level schema. A file is
named `<Schema>.<what it shows>.json`, or `.jsonl` for one document per line.
The tests decode each example, encode it again, and compare. They also check
that the examples together use every member and every alternative of every
schema, so a new field needs an example that uses it.

The examples are records of the same few sessions, and the tests check that they
agree with each other:

- The events of a session have consecutive positions and times in order, and a
  report, a tool call, and a model attempt ended before the event that records
  it.
- A page of events and a follow hold consecutive positions, and `next` is the
  position after the last. A session's state in a connection is no older than
  the frames sent before it.
- A capability description lists the schemas, the methods, and the repeatable
  profile fields the crate defines.
- A snapshot describes every tool it offers, and offers the tools its profile
  allows of the providers that opened.
- A tool outcome names every referent it lists.
- A call request holds the caller's object of its tool endpoint.
- The totals of a usage ledger are those of its records.
- Every address is one the address parser of `commonfabric-core-address` reads.

## The reader in another language

`read_examples.py` uses only Python's standard library. It builds a decoder for
every schema from the two committed schema files, decodes every example, and
prints each mismatch with its file and its place. It reads no Rust source. From
`runtime/core`:

```sh
python3 -B harness/records/read_examples.py
```

## Regenerating the schemas

From `runtime/core`:

```sh
HARNESS_RECORDS_WRITE_SCHEMAS=1 cargo test --workspace --test schemas
```

That writes both files under `schemas/`. Without the variable, the same test
fails when the committed files differ from what the types generate.

## Adding a record, and changing one

To add a top-level type:

1. Define it in the module it belongs to, with `Serialize`, `Deserialize`, and
   `JsonSchema`, and a doc comment on the type and on every field. The comments
   become the descriptions in the schema.
2. Add it to `records!` in `src/lib.rs` at revision 1.
3. If it is stored or exported as a document of its own, give it the field
   `pub schema: Stamp<Self>`.
4. Add an example under `examples/`, regenerate the schemas, and run
   `cargo test -p harness-records` and `read_examples.py`.

To change a type, change it, raise the revision in `records!` of every top-level
type whose schema the change reaches, update the examples, and regenerate. A
change that adds an optional member to a protocol message or a record is one an
older reader tolerates. A profile, everything inside one, and a label refuse a
member they do not know, so an older reader refuses a document that has the new
member there. Any other change to what is written is one an older reader does
not tolerate either. The readers of the record change in the same commit as a
change they do not tolerate.

A new method of the control protocol is a line in `methods!` in
`src/control.rs`, and a new request of the external tools protocol is an entry
in `ENDPOINT_REQUESTS` in `src/external.rs`. Both reach `schemas/index.json`.
The schema of a `Request` states the parameters of each method the protocol
lists, and admits a request of any other method with an object as its
parameters, so a reader that checks a request against the schema can respond
with the class `unsupported` (RUN-6).

When the kernel adds an atom, `tests/schemas.rs` stops compiling until it holds
a sample of the atom, and then fails until the schema in `src/label.rs` admits
what the kernel writes.
