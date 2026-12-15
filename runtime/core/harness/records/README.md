# harness-records

The Rust types of everything the agent harness writes down or sends: every
record of a run, every message of the control protocol, and every body of the
external tools protocol. Each type has a JSON Schema, and the schemas are
committed, so that a program in another language can read the records without
this crate (RUN-17 in
`docs/specs/compiled-row-runtime/28-harness-runs-and-records.md`).

## What the crate holds

| Module     | Types                                                                                                |
| ---------- | ---------------------------------------------------------------------------------------------------- |
| `ids`      | Identifiers of sessions, turns, runs, requests, events, and calls; classes, digests, and times       |
| `label`    | A label in the kernel's serialized form, with a schema written by hand                               |
| `prompt`   | Prompt parts and the kernel's evidence for one                                                       |
| `profile`  | A profile and everything it holds                                                                    |
| `snapshot` | The snapshot of a session                                                                            |
| `tool`     | Tool descriptors, the context of a call, tool outcomes, trust kinds                                  |
| `usage`    | Usage records and totals                                                                             |
| `run`      | Failures, decisions, model attempts and messages, tool call records, handles, child records, reports |
| `event`    | Stored events and notices                                                                            |
| `sent`     | What a caller is sent of a stored event and of a terminal report                                     |
| `control`  | The control protocol: requests, responses, frames, and the parameters and result of each method      |
| `external` | The bodies of the external tools protocol                                                            |
| `export`   | The files of an export, the transcript, the usage of a session, and the record of a removed session  |
| `worker`   | The worker's claim on a request and its result                                                       |
| `raw`      | JSON that is kept as the text that arrived, and the caller's record                                  |
| `schema`   | The name and revision of a schema, and the stamp a record carries                                    |

The crate holds no behavior beyond encoding and decoding. A type may refuse a
malformed value when it decodes, and may offer a constructor. A stored record
converts to the form a caller is sent, and the conversion copies members and
decides nothing. A check, a decision, a default that depends on a session, and
anything that reads a file or a clock belong to the crate that uses the record.
No type is named for a product.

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
- A member that is absent is left out. It is not written as `null`.

A protocol message and a record tolerate a member they do not know, so a reader
of one revision can read what a later one wrote (RUN-6). A profile and
everything inside one refuse an unknown member (T-RUN-14), and so does a label.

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
the operator's detail of a failure, or a profile (RUN-10). A `SessionState`
holds the session's ceiling and no other label. `ShownEvent::from(&event)` and
`WithheldEvent::from(&event)` make the two forms of a sent event from a stored
one. Whether an event is withheld is the harness's decision.

`tests/schemas.rs` walks the schemas that the messages reach and fails when one
reaches a record that an export alone holds, or a label in a place the test does
not list (T-RUN-6). A new member of a stored record that a caller may see is
added to the sent type as well, and the same test file fails until it is.

## Schema names and revisions

Every top-level type implements `Record`, which gives it a name and a revision.
The name is the type's name and the key of its schema. The list of them is
`RECORDS` in `src/lib.rs`.

A record that is stored or exported as a document of its own carries a member
`schema`, as in `{"schema": {"name": "Snapshot", "revision": 1}}`. The field's
type is `Stamp<Self>`. Decoding refuses a document that names another schema,
and keeps the revision the writer stated. Messages of a protocol and profiles
carry no stamp: the capability description lists the schemas with their
revisions (`schema_revisions()`), and that is what a caller compares.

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
HARNESS_RECORDS_WRITE_SCHEMAS=1 cargo test -p harness-records --test schemas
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
change that adds an optional member is one an older reader tolerates. Any other
change to what is written is not, and the readers of that record change in the
same commit.

A new method of the control protocol is a line in `methods!` in
`src/control.rs`, and a new request of the external tools protocol is an entry
in `ENDPOINT_REQUESTS` in `src/external.rs`. Both reach `schemas/index.json`.

When the kernel adds an atom, `tests/schemas.rs` stops compiling until it holds
a sample of the atom, and then fails until the schema in `src/label.rs` admits
what the kernel writes.
