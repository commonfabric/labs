---
status: historical
created: 2026-09-16
archived: 2026-12-14
reason: "Superseded by the compiled row runtime at cutover."
superseded-by: docs/specs/compiled-row-runtime/08-labels-and-policy.md
---

# The stored CFC envelope

A document carries its Contextual Flow Control labels in an envelope stored
at a reserved member of the document root, `["cfc"]`, beside the `value` the
document holds. The envelope names the schema its labels were derived
against and carries a label map: one entry per labeled path, each entry
holding the path and the label that applies there. Its stored shapes are
`StoredCfcMetadata` in
[types.ts](../../../runtime/runner/src/cfc/types.ts), version 2's
content-addressed labels are
[content-addressed-cfc-labels.md](content-addressed-cfc-labels.md), and
version 3's label map, which holds the same entries as a tree, is
[the tree form](#the-tree-form) below.

This document says what a reader of that envelope does with a value it
cannot interpret.

## The rule

**A transaction that consumed a document whose stored envelope this build
cannot interpret fails closed.**

Failing closed means the read raises a `StoredCfcMetadataError` rather than
producing labels, and every consumer of that error refuses rather than
continuing. The reading it rules out is the one a labeled document must
never get: the document read as an unlabeled one, its confidentiality
absent from the flow join that decides what the transaction may write.

The rule is about what this build can interpret rather than about what is
wrong with the stored value, and those differ. An envelope written by a
later build, whose format is correct and whose version this build does not
know, is as uninterpretable here as a corrupted one. So is an envelope whose
labels live in documents this replica does not hold. Neither is damage, and
both fail closed.

The rule does not reach a document that stores no envelope: nothing stands
at the reserved position, the document carries no labels, and reading it as
unlabeled is correct. What separates that case from the others is the whole
of the classification below.

## Reading the reserved position

[metadata.ts](../../../runtime/runner/src/cfc/metadata.ts) is the only module
in the runner that produces labels from what stands at `["cfc"]`. Its
`interpretStoredEnvelope` is the one place that decides which of three
outcomes a stored value gets. Which envelopes it reads is decided by the
checks of
[cfc-stored-envelope.ts](../../../runtime/memory/v2/cfc-stored-envelope.ts) in
Memory, the one definition of a readable envelope. The store's labeling of
the anchors an edit moves
([cfc-anchors-label.ts](../../../runtime/memory/v2/cfc-anchors-label.ts)) reads
a field's envelope through the same checks, and refuses the edit for every
envelope that fails them. Resolving the labels an envelope names stays with
each reader; §7.7.4 of the Memory v2 operations spec says which ones the
store resolves.

- **Nothing stored.** The position holds `null`, a scalar, or nothing at
  all. The reader returns `undefined` and the document carries no labels.
- **An envelope.** The position holds a record whose `version` this build
  interprets, holding a label map in the form that version holds one in.
  For versions 1 and 2 that is a map of version 1, whose every entry
  carries a path of strings and a label a consumer can read clauses out of.
  For version 3 it is a tree, a map of version 2, whose every row names a
  label the tree holds, and whose every label is one a consumer can read
  clauses out of, held under a name its content gives it. The reader
  resolves the labels and returns them.
  Both versions are checked: the envelope's and the label map's own, which
  the format carries so the map can rev on its own.
- **Fail closed.** Everything else, as a `StoredCfcMetadataError`:
  `UnknownCfcMetadataVersionError` for a `version` outside the list this
  build knows, `UnreadableCfcMetadataError` for a label map it cannot walk,
  and `UnresolvableCfcLabelDocumentError` for a version-2 entry, or a label
  of a version-3 tree, naming a label document nothing can back.

Three consequences of that classification are worth stating, because each
one is a place a looser reader would read a labeled document as unlabeled:

- **The position qualifies a value, not its field names.** Any record a
  document stores at `["cfc"]` is an envelope for the purpose of this rule,
  including one carrying no `version` and one carrying none of today's
  members. A future format may rename every member; requiring today's names
  would read exactly those envelopes as unlabeled. `cfcMetadataPresent()`
  is this half of the classification on its own, which is what the
  label-map-erasure guard below asks.
- **One entry decides the whole envelope.** An entry no label can be
  produced from makes the envelope unreadable rather than being walked
  past. A reader that skipped it would drop that path's policy while
  reporting the document as labeled, which is the same under-labeling one
  path at a time.
- **A label carrying a member this build does not know is not a label.**
  Every label this build writes carries `confidentiality` and `integrity`
  alone, so a third member is a format this build postdates, and reading
  the two it knows would drop whatever the third carries. A version-2 label
  document is held to the same shape for a second reason: its content hash
  is its identity, so the shape check is what stops a record that merely
  hashes correctly from registering as a label.
- **A label is a plain object.** A stored value can decode to a class
  instance, such as `FabricBytes` or `FabricEpochNsec`, and one keeps its
  state in private fields, so it shows no members of its own. A check of
  members alone would read one at a label position as a label with no
  clauses. So a label, inline or in a label document, is refused unless its
  prototype is `Object.prototype` or `null`, and the store refuses a commit
  naming a label document that is not one. The other records an envelope
  holds each need a member a rule names (`version`, `entries`, `path`,
  `$ref`), which none of those classes defines, so no instance passes
  there, and their prototypes are not checked.
- **A template-origin entry that is not keyed and classed as a template is
  not an entry.** The `label-metadata` origin marks an entry as keyed
  against the stored document rather than against `value`, and a reader
  decodes every entry of that origin out of the payload entries (spec
  §4.6.4). An entry of that origin keyed outside `["cfc", "labels"]`, or one
  whose observation class a payload read consumes, would be a payload label
  that decoding drops, so it makes the envelope unreadable.

The levels enclosing the label go the other way. An envelope, its label map,
and an entry may each carry a member this build does not read, and the
envelope stays readable. The version is how the format announces content
this build does not interpret, and a member appearing without a version
change carries nothing this build would have acted on: the CFC
specification leaves a migrating writer free to keep a legacy field beside
the ones the profile defines, and gives an entry view-specific refinements
beside its label (spec §4.6.4). Refusing those would read a labeled document
as unreadable with its labels sitting right there, which costs availability
and buys no confidentiality.

`stampPlacement` is such a member, and the reason it is one. An envelope
carrying `stampPlacement: "committed"` says that each writer's stamp at a
slot holding a reference was persisted beside the reference its attempt
placed, which is what lets such a stamp count as an input witness
(`cfc-transformed-by-input-witnesses.md`). A reader that predates the member
reads the envelope and its labels as it always did. A writer that predates it
rewrites the envelope without it, and the envelope then says nothing of its
stamps, which is the conservative reading. A version of its own would have
made every document carrying it unreadable to those builds for the sake of a
statement they lose nothing by ignoring.

A member this build does not read is also one the resolved envelope does not
carry. The reader builds its answer from the members it validated, so a
stored label map's own `documentEntries` member, which no stored format
defines, never stands in for the templates the reader decodes out of
`entries`.

## The tree form

The entries of one document repeat a few labels and share most of their
path prefixes. A version-3 envelope holds its label map as a tree: each
label once, under a name, and each entry as a row in a tree of records that
follows the entries' paths.

```jsonc
{
  "version": 3,
  "schemaHash": "fid1:…",
  "labelMap": {
    "version": 2,
    "labels": {
      "Qm8xLr2v": { "$ref": "cid:fid1:Qm8xLr2v…" },
      "t0aZ_e4N": { "confidentiality": ["room-title"] },
    },
    "rows": {
      ".messages": {
        "k35": "Qm8xLr2v",
        ".*": {
          ".text": { "k8": "Qm8xLr2v" },
        },
      },
      ".title": { "k24": "t0aZ_e4N" },
    },
  },
}
```

- `labels` holds each label once, inline or as a
  `{ "$ref": "cid:…" }` reference to a label document, under the inline
  limit and the rules version 2 holds an entry's label to
  ([content-addressed-cfc-labels.md](content-addressed-cfc-labels.md)).
- `rows` is the node of the root path `[]`. A node is a record. A member
  named `.` followed by a segment holds the node of the path one segment
  longer, so `.` alone is the node of the empty segment. Above, the node
  holding `k8` is the path `["messages", "*", "text"]`.
- Every other member of a node is a row: an entry at the node's path. The
  member's name is the entry's kind, and its value is the name of the
  entry's label in `labels`. Where a map holds more than one entry of one
  path and kind, the row holds the list of their labels' names, in the
  entries' order.
- A kind holds what an entry holds beside its path and its label. Where
  that is an origin and an observation class from the two lists below, or
  neither, the kind is `k` followed by the number
  `origin * 8 + observes`, each taken by its position in its list. Above,
  `k8` is `declared` with no class, `k24` is `derived` with no class, and
  `k35` is `structure` observing `enumerate`.

  | Position | Origin            | Observation class |
  | -------- | ----------------- | ----------------- |
  | 0        | none              | none              |
  | 1        | `declared`        | `value`           |
  | 2        | `link`            | `shape`           |
  | 3        | `derived`         | `enumerate`       |
  | 4        | `structure`       | `followRef`       |
  | 5        | `minted`          | `labelMetadata`   |
  | 6        | `external-ingest` |                   |
  | 7        | `label-metadata`  |                   |

  The positions are part of the stored format: a name is added at the end
  of its list, and none is moved or removed. An entry holding an origin or
  a class neither list holds, or a member beside the two, has for its kind
  the JSON of its members other than `path` and `label`, with the keys in
  order and no space. So an entry no number denotes is stored all the same,
  where those members hold strings, finite numbers other than negative
  zero, booleans or `null`, each of which JSON reads back as written.

No member of the form names a position in a list. A row, or a node with
everything beneath it, is added, replaced or removed by the name of that
member alone, and a label is added or removed by its name.

### The name of a label

A label's name is a start of its content hash. For an inline label that is
the hash of the label, and for a reference it is the hash its label
document is addressed by, each without the tag that names the hash
algorithm. A label document's content is the label, so a label has one
hash whichever way an envelope holds it, and it keeps its name when an
envelope moves it from one spelling to the other.

A writer gives a label the first 8 characters of its hash. Where the
document already holds another label under those 8 characters, the label
takes the first 16, then the first 32, then the whole hash. A label the
stored map already holds keeps the name it has. Eight characters of a
base64url hash carry 48 bits, which no two labels of one document are
expected to share, and most rows hold nothing but a name, so the length of
a name sets most of the size of a tree. A shared start costs a longer name
and nothing else, because three checks keep a name from standing for the
wrong label:

- A reader refuses a tree holding a label under a name that is not a start
  of that label's hash, or that is shorter than 8 characters and not the
  whole hash. A reference outside the `cid:` namespace names no hash, so no
  name is right for it.
- The store refuses a commit that leaves such a tree
  ([What the store refuses of a handed envelope](#what-the-store-refuses-of-a-handed-envelope)).
- The store refuses a commit that changes which label a name stands for:
  where the stored envelope and the one the commit leaves both hold a
  name, it holds the same label in both, inline or by reference.

So a row read from the store names the label its writer named, for as long
as the tree holds that name.

### Reading a tree

The rows read as the entries of the list form, so a reader of entries
reads either form, and a version-3 envelope resolves to the metadata the
version-2 envelope holding those entries resolves to. A tree holds no
order of its own. Its entries are read in the order the persist path
writes a list in: the entries of every origin but `label-metadata`, then
those of that origin, each group by path as a JSON Pointer, then origin,
then observation class. Entries of one path and kind keep the order of
their row's list. Entries of one path that agree in origin and class and
differ in another member come in the order of their rows' names: the one
a number denotes first, then the others by the JSON that names them.

The codec is
[cfc-label-tree.ts](../../../runtime/memory/v2/cfc-label-tree.ts):
`labelTreeEntries` reads a tree as entries, and `labelTreeOf` writes the
tree of a list of entries, which reads back as those entries in the order
above. The runner resolves each label of a tree once, however many rows
name it, so the entries that share a label share the resolved label, and
the entries of one node share one path array. Both walk a tree without a
call for each level, so how deep a tree is does not decide whether it is
read.

A tree is read whole or not at all. Each of these makes the envelope
unreadable, as one entry no label can be produced from does in the list
form:

- a label map that is not a record of map version 2 holding `labels` and
  `rows`, each a record, and no other member;
- a member of a node that is neither a child node nor a row: a name that
  starts with `.` holding anything but a record, a `k` name whose number
  denotes no origin and class of the two lists, or a JSON name that is not
  the JSON this form writes for an entry no number denotes;
- a row that holds neither the name of a label the tree holds nor a list
  of two or more such names, one at every index;
- a label that is neither a label nor a reference, or an inline label
  that holds more than 64 levels of arrays and records within itself,
  whether or not a row names it;
- a label held under a name that is not a start of its content hash, as
  [The name of a label](#the-name-of-a-label) says;
- a row that stands for a template-origin entry not keyed and classed as a
  template.

A tree may hold a label no row names, and a node with no members. A
reader reads the rows it has.

The runtime's persist path writes version 3 where the
`cfcLabelTableEnvelopes` flag is on and it would otherwise write version 2.
With the flag on it also rewrites a stored envelope of an earlier version
in version 3 on the document's next persist, though its labels are
unchanged, so a store moves to the tree form one document at a time. The
tree it writes holds a stored label once for the entries whose labels have
equal canonical content. A label the stored tree holds keeps the name it
has there, and no name the stored tree holds is given to another label, so
a persist never changes which label a stored name stands for. Where the
document already stores a tree, the persist path writes the members that
differ and not the envelope
([Changing a tree in place](#changing-a-tree-in-place)).

With the flag off, which is the default, the persist path writes versions 1
and 2. It leaves a stored version-3 envelope as it is when a write derives
the same schema and labels and does not add `stampPlacement: "committed"`
to it. A write that changes either, or adds that member, writes the version
`cfcContentAddressedLabels` selects.

The store's labeling of the anchors an edit moves rewrites an envelope in
the version it holds, so a version-3 envelope it adds a label to stays a
tree, in which every label that was there keeps its name. A build that
predates version 3 fails closed on one, as on any version it does not know.

### Changing a tree in place

Where the flag is on and the document stores a version-3 envelope that a
reader reads, a persist does not replace the envelope. It writes the
members that differ between the stored envelope and the one it derived:

- `schemaHash` and `stampPlacement`, each where it changed;
- each label the stored tree does not hold, at `labelMap/labels/<name>`;
- each row that is new, or that names other labels than the stored row
  does, at its own member beneath `labelMap/rows`;
- each row no entry stands for any longer, which it removes, and each node
  left with no row at or beneath it, which it removes whole.

A row beneath a node the stored tree lacks is written at its own path, and
the store creates the nodes above it. So two writers that add rows beneath
one new node write different members. Every row the two envelopes share is
left as the store holds it, so two writers that label different paths of
one document at once both keep their rows.

A row written by itself carries its whole path, so a persist that changes
many rows can write more than the rows of the tree take together. Where
the operations that write the rows and nodes that differ would take more
than 4,096 characters, and more than the whole of the derived rows, the
persist writes `labelMap/rows` whole instead, as one member
(`ROWS_WHOLE_FLOOR` in
[prepare.ts](../../../runtime/runner/src/cfc/prepare.ts)). Below that size a
tree is always changed by member, because a write of `rows` whole conflicts
with every other writer of a row. Labels are added by name either way.

A member write adds a label and never removes one. A label no row names
any longer stays in the tree, where a reader reads past it, until the
envelope is next written whole. Removing it by itself could leave a row
that another writer adds at the same time naming nothing, which the store
refuses.

A document whose labels keep changing would gather such labels without
bound, so a persist counts the labels its member writes would leave with
no row that names them. Where they would be more than 16, and more than
the labels the derived tree holds, the persist writes the envelope whole
instead, as the one member `cfc` (`UNUSED_LABELS_FLOOR` in
[prepare.ts](../../../runtime/runner/src/cfc/prepare.ts)). The envelope it
writes holds the labels its rows name and no other. So the map a persist
leaves holds no more unused labels than 16, or than the labels it uses
where those are more.

Both conditions limit how often the envelope is written whole, because
that write conflicts with every other writer of the document's label map
and restates every row. Sixteen unused labels take about two kilobytes at
most, a label held inline being 128 bytes at most, so a document that
drops one label at each write writes its envelope whole once in seventeen
writes. A document that uses more labels than 16 writes it whole only once
it has dropped as many labels as it uses, so the size of the whole write
is spread over that many member writes. Writers that change one map at
once each count against the map they read, so the store can hold more
unused labels than the bound until the next persist that changes the
document's labels, which then writes the envelope whole.

The commit carries a read of each member the write rests on
(`labelMemberWriteRead` in
[reactivity-log.ts](../../../runtime/runner/src/storage/reactivity-log.ts)):

- each row it writes or removes;
- each node it removes;
- the node of each value path the transaction wrote in the document;
- `labelMap/rows`, in place of all of the above, where it writes that
  whole;
- `schemaHash` and `stampPlacement`, where it changes neither;
- the envelope, in place of all of the above, where it changes `schemaHash`
  or `stampPlacement`, or writes the envelope whole to drop the labels no
  row names.

The rows a persist leaves were derived beside the schema the stored
envelope names and what that envelope says of its stamps. So a persist
that changes either member reads every row, and every other persist reads
both members.

The store refuses the commit as a conflict where another writer has
changed one of those members, or anything above or beneath one, since the
transaction read the document, and the writer derives its labels again
against the tree that writer left. So two writers of one row conflict, and
two writers of different rows do not. A writer of `rows` whole conflicts
with every writer of a row. A writer that drops unused labels, or that
changes `schemaHash` or `stampPlacement`, conflicts with every other writer
of the document's envelope. The node of a written
value path is
read because the rows at and beneath it describe the value the
transaction replaced: a row another writer added there in the meantime
would otherwise stay beside a value it was not derived for. In every other
way these are the persist path's own reads of the envelope. They are not
among the reads an attempt consumed, and they schedule nothing.

The persist path also writes the envelope whole, as the one member `cfc`,
where the document stores no envelope, an envelope of another version, or
a tree no reader reads, and where the transaction has already written the
envelope or the whole document.

The store judges a commit that writes members of an envelope on the
document those writes leave, as it judges one that writes the envelope
whole, so
[what it refuses of a handed envelope](#what-the-store-refuses-of-a-handed-envelope)
and the checks of [a label's name](#the-name-of-a-label) apply to it
unchanged. A revision that changed a tree in place holds operations on
members beneath `/cfc/labelMap`. A reader of past revisions applies them
as it applies any operation on a member: the state inspector and
`cf inspect` rebuild the envelope of each revision from them.

## What each consumer owes the rule

Reading an envelope happens on many paths, and the ones that swallow other
read failures must let this one through. Every consumer below rethrows or
converts a `StoredCfcMetadataError`, and none of them reads the document as
unlabeled:

| Consumer | What it does |
|---|---|
| The prepare pass ([prepare.ts](../../../runtime/runner/src/cfc/prepare.ts)) | Propagates out of `prepareCfc()`, so the boundary verification fails loudly rather than deriving a join from labels it never read |
| `loadStoredCfcEnvelope` (same file) | Converts to `{status: "unreadable"}`, which the commit boundary records as a reason and rejects in enforcing modes |
| `storedCfcMetadataAppliesToPath` | Reports that policy applies, so the write it gates reaches the same envelope at prepare time |
| The dereference label view ([label-view-state.ts](../../../runtime/runner/src/cfc/label-view-state.ts)) | Rethrows where every other failure yields no view, because this view feeds the flow join |
| The link-write merge ([data-updating.ts](../../../runtime/runner/src/data-updating.ts)) | Keeps the write CFC-relevant, routing it to prepare |
| The stored-schema lookup ([cell.ts](../../../runtime/runner/src/cell.ts)) | Propagates, so the write throws where it is made rather than serving the document schemaless. This is the arm that catches a write no other gate would: a transaction writing through a cell whose schema declares no policy is CFC-relevant only because the document's stored envelope says so, and an envelope no reader can interpret answers that question by failing |
| The compilation cache ([cell-cache.ts](../../../runtime/runner/src/compilation-cache/cell-cache.ts)), the pattern manager ([pattern-manager.ts](../../../runtime/runner/src/pattern-manager.ts)), and the agent connector's graph ([fabric-graph.ts](../../../connectors/agents/connector/src/fabric-graph.ts)) | Propagate |
| The display label view ([label-view.ts](../../../runtime/runner/src/cfc/label-view.ts)) | Records the read as failed; the fail-closed variant merges a blocking entry into the view it hands back |
| The label-introspection builtin ([label-introspection.ts](../../../runtime/runner/src/cfc/label-introspection.ts)) | Declines to answer, the same as for a target it cannot observe — it discloses a label rather than reading a payload, so declining is the refusal, and a write the caller then makes still reaches the envelope at the gates above |
| The label-erasure guard ([extended-storage-transaction.ts](../../../runtime/runner/src/storage/extended-storage-transaction.ts)) | Counts an uninterpretable envelope as a label map, so a root write replacing one with nothing records as an erasure |
| A sink that decides on what its read consumed (`includeConsumedLabel`, [cell.ts](../../../runtime/runner/src/cell.ts)) | Converts to no consumed labels and the projection of no value, which its consumer decides on as labels that could not be read; the sink stays subscribed, so a later write it can interpret runs it again |
| The host read gate ([host-read-gate.ts](../../../runtime/runtime-client/src/backends/host-read-gate.ts)) | Converts a one-shot read's failure to a refusal naming `unreadable`; a subscription's arrives through the sink above |

Other code looks at the reserved position for purposes that produce no
labels, and the rule does not reach it. The delivery seams read the
documents an envelope names rather than the labels it carries —
`loadLabelSchemaDoc` ([traverse.ts](../../../runtime/runner/src/traverse.ts))
follows the schema document and the label documents into the query result
and watch set, over `cfcEnvelopeLabelDocumentHashes`
([label-documents.ts](../../../runtime/runner/src/cfc/label-documents.ts)),
the one scan every seam applies — and the prepare pass's
self-minted-document scan asks only whether a write carried a `cfc` member
at all. An envelope those walks cannot make sense of delivers nothing extra,
and the reader that goes on to want its labels fails closed.

A new consumer adopts the rule by leaving `StoredCfcMetadataError` alone.

## What the store refuses of a handed envelope

The rule above is the reader's. The store that receives an envelope has a
check of its own, because a writer can hand it an envelope the runtime never
derived: a client that skips its runtime's label machinery and writes the
reserved position itself. Specification §8.12.8 makes the declared
component, the store policy, monotone, so the store can judge it against
what it already holds without re-deriving anything.

The memory engine refuses a commit that leaves a path whose stored declared
entries (`origin: "declared"`) hold a confidentiality clause with no
declared entry at that path, the whole `cfc` member erased included
([envelope-admission.ts](../../../runtime/memory/v2/envelope-admission.ts),
called from `applyCommitTransaction` in
[engine.ts](../../../runtime/memory/v2/engine.ts)). The runtime writes that
shape only in the two owner releases of
[confidentiality-release.ts](../../../runtime/runner/src/cfc/confidentiality-release.ts).
In the first, §8.12.7 route 2c, a commit the space's owner signs, every clause
of whose dropped entries is the owner's alone to release, is admitted. That
decision is `clauseReleasableBy()`, which the runtime's release makes too
and which lives in the memory package
([cfc-release-authority.ts](../../../runtime/memory/v2/cfc-release-authority.ts))
so that both read it. A label held by reference is read from the label
document the space stores; one that doesn't resolve can't be released. A
commit leaving the document deleted is admitted, and a later commit writing
it is a creation; a commit that deletes the document and writes it again is
judged by what it writes.

In the second, a release by intent (§8.12.7 route 2d), the dropped clauses
need not be the owner's alone, and the store admits the drop on the record the
commit creates beside it
([cfc-owner-release-by-intent.ts](../../../runtime/memory/v2/cfc-owner-release-by-intent.ts)).
The record holds the request the space's owner signed, and the store verifies
it at the commit: the signature, that the signer is the owner the space's
access list names, that the request names this space and a document the commit
writes an envelope of, that the stored envelope's digest is the one the
request names, that every clause it releases is stored at its path and gone
from it afterwards while every other clause there stays, in an entry of the
same component and class, that the record's stored label holds a declared
`User(owner)` clause at its root, and that its record is new, at the id the
document's id and the request's digest derive. A dropped declared path that
such a release names is admitted. Any write to an id under the record scheme
other than that one creation is refused, so a record is never forged, altered
or removed by a commit.

The refusal of a dropped declared path is the interim rule of
[specs#89](https://github.com/commonfabric/specs/pull/89), which this
runtime implements ahead of the ruling. The rule that pull request proposes
also refuses a lowering that keeps a declared entry at the path, and a
change to a still-existing path's existence entry. Those are left to the
runtime here until its own declared-monotonicity gate
([`cfcDeclaredMonotonicity`](../../development/EXPERIMENTAL_OPTIONS.md#cfcdeclaredmonotonicity))
runs at `enforce`. The derived and link-carried components are the
runtime's to get right under either rule, since judging them means
re-deriving them.

The store holds a version-3 envelope to two more checks, because a row of
its tree holds the name of its label and nothing else of it.

It refuses a commit that leaves a document whose version-3 label map
breaks a rule of [Reading a tree](#reading-a-tree) other than the last:
one that is no tree, one with a node member that is neither a child node
nor a row, one with a row naming a label the tree does not hold, one with
a label that is neither a label nor a reference or that nests too deep, or
one with a label under a name that is not a start of its content hash. The
rule for template-origin entries is the readers' alone, for a tree as for
a list. The check reads the document a `set` writes and the document a
patch that can reach `cfc` produces (`requireInlineLabelMetadata` in
[engine.ts](../../../runtime/memory/v2/engine.ts)). A document already stored
with such a map stays writable by a write that leaves the map exactly as
stored, the exception the store makes for a numeric label or path in the
list form ([04-protocol.md](memory-v2/04-protocol.md)). The store does not
ask such a write for the label documents the map references: no reader
produces labels from the map, so nothing reads them.

It also refuses a commit that changes which label a name stands for. Where
the stored envelope and the one a commit leaves are both of version 3, a
name both hold has to hold the same label in both: the same content,
inline in one and by reference in the other or the same way in both
(`reboundCfcLabelName` in
[cfc-stored-envelope.ts](../../../runtime/memory/v2/cfc-stored-envelope.ts)).
A commit may add a name, and may remove one no row of the tree it leaves
holds. Two labels whose hashes share the start that names one of them are
the case this check exists for: the second writer's tree is well formed by
every other rule, and without the check the rows the first writer stored
would stand for the second writer's label.

## Recovery

Two of the three errors are permanent for the stored bytes: an unknown
version and an unwalkable label map are properties of the document, and
reading again gives the same result until the document is rewritten or the
build advances. `UnresolvableCfcLabelDocumentError` is not, because the
label document it names may arrive by sync, so that failure is never
memoized and the read succeeds once the document lands. Resolution results
are memoized by the identity of the stored label map, never failures.

## Where this is pinned

- [cfc-envelope-version-guard.test.ts](../../../runtime/runner/test/cfc-envelope-version-guard.test.ts)
  — every reader refuses the same stored values, across the shapes an
  envelope can be damaged or postdated in;
  the commit path rejects a write whose target or read source carries one; a
  document storing nothing at the reserved position reads as unlabeled.
- [cfc-content-addressed-labels.test.ts](../../../runtime/runner/test/cfc-content-addressed-labels.test.ts)
  — a version-2 entry naming a label document nothing backs, one naming a
  document that does not hold a label, one whose content does not hash to
  its id, and a reference in a version-1 envelope; a version-3 envelope
  resolving to the label map its version-2 spelling resolves to, each
  tree the reader refuses, and what the persist path does with a stored
  one.
- [v2-cfc-label-tree.test.ts](../../../runtime/memory/test/v2-cfc-label-tree.test.ts)
  — the tree codec: a list of entries and the tree written from it read
  back the same, across empty maps, labels held by reference, deep and
  shared paths, and entries no kind number denotes; the name a label gets,
  and the longer one it gets where another label holds the shorter; each
  defect of a tree.
- [v2-cfc-stored-envelope.test.ts](../../../runtime/memory/test/v2-cfc-stored-envelope.test.ts)
  — the envelope checks every reader shares, for each version; the hash a
  label is named by, and each name a reader refuses.
- [v2-engine-validation.test.ts](../../../runtime/memory/test/v2-engine-validation.test.ts)
  — the store refuses a commit leaving a version-3 label map no reader can
  produce labels from, one whose tree references a label document nothing
  backs, and one that changes which label a held name stands for.
- [v2-envelope-admission.test.ts](../../../runtime/memory/test/v2-envelope-admission.test.ts)
  — the store refuses a commit dropping another principal's declared label,
  by erasure, by a rewrite or patch leaving its entry out, or through a
  label held by reference, and admits the space owner's drop of their own
  clause, a lowering that keeps the entry, and a delete.
- [cfc/verifier-metadata.test.ts](../../../runtime/runner/test/cfc/verifier-metadata.test.ts)
  — a transaction that consumed an uninterpretable envelope is refused even
  when its write target declares no gate.
