# Compiled-row metadata and partition storage

Label meanings are split into confidentiality and integrity components with
space-local identifiers. The SQLite writer can intern both components and
declare a policy or admit a trusted display fact in the same transaction as the
first row that needs it. Reopen resolves identifiers against immutable meanings.
Exact duplicates are collapsed. The CNF absorption question in LABEL-62 remains
open. Expiry is row metadata for this subset.

The policy and grant positions identify one dictionary snapshot. The authorized
read helper uses the caller's SQLite transaction and produces the same empty
observation for a missing row, a denied label, and an unresolved identity. It
fetches payloads after clearance. The caller supplies an authenticated actor and
any trusted evidence. The prototype server installs the schema and reconciles
the journal on open. Production row and column label enforcement, integrity
floors, policy replacement, claim consumption, and external evidence admission
remain separate work.

The label journal appends a SHA-256-checked checkpoint of the committed plane.
The writer lock coordinates capture with the primary transaction. The
`journal::update` boundary syncs the checkpoint before returning success.
Restart advances a primary-ahead checkpoint only when it preserves the prior
state and advances positions. The backup tool verifies the latest checkpoint
against the stopped primary and reapplies that plane to the staged restore.
Checkpoint growth is proportional to the full label plane per change. Current
workloads do not mutate this plane. Restore tests cover ordinary backup
reconciliation, older-primary refusal, and retained grant revocation.

The partition store binds SQLite reads, writes, and revisions to a declared
space or user scope. A session partition cannot become a durable partition. The
portable IR session compartment has independent in-memory values and revisions.
The caller authorizes writes before supplying their contents. Cross-scope writes
involving confidential labels remain subject to the rulings listed in
[Labels and policy](../../../docs/specs/compiled-row-runtime/08-labels-and-policy.md#rulings-needed).

## Collection occurrences and owned state

The native collection store assigns each occurrence a distinct identity and
keeps its order in an index. Moving an occurrence keeps its identity. Multiple
occurrences and registered explicit references can keep the same row alive. Row-
and occurrence-owned state is allocated on first write and collected with its
respective owner. These operations use the caller's transaction and accept
identifiers and state scope from the trusted host. Redirected columns,
source-level derivation of stable stateful element keys, and production label
checks on references remain open.

The native grouped-read primitive groups authorized instance references by
installed plan and restores collection order, including repeated occurrences. A
test sends 50 distinct instances in three batches and 500 distinct instances in
five batches. Interface binding, late-installed plan selection, and fallback
display still need host integration.

FabriChat uses compiler-produced collection metadata for append sequencing and
ordered message reads. Its plan digest remains the same. The server validates
the descriptor against the executable plan. First open with a new layout
backfills existing rows in a transaction. Later opens use the stored layout. A
reply can refer only to a root in the same room. This thread edge does not give
a reply ownership over its root.

A native test with 120 and 10,000 pre-existing messages measures 16 SQLite VM
steps to read the indexed append maximum at both sizes. The same SQL read
returns a 50-message test window in 767 VM steps at each size, with exact
reference-view parity. The installed room plan serves its full message list.
Cold-open latency, production parking, durable settlement, detached thread
delivery, and per-user subpattern state on the installed room remain open. The
index joins the existing row table for payloads. The row-embedded layout and its
single-scan gate remain open.

## Durable row images

The portable `image::Relation` stores columns in 256-slot chunks. A persistent
identifier map resolves live rows to slots. Deletion retires a slot. A change
copies the touched field chunk and its index path, and preserves other chunks by
reference. Scalar chunks store fixed-width tags and bits, including exact
integer and floating-point representations. String chunks pack UTF-8 bytes with
end offsets and separate presence bits. A chunk that needs mixed or structured
values shares immutable JSON cells by reference. Mixed and nested values use the
same bit-preserving comparison as fixed chunks when deciding whether to retain a
chunk. A change from one signed zero to the other updates the stored value, and
a second write of the same sign shares the chunk. Engine write staging, patch
coalescing, and authorized subscription deltas use the same comparison.
Author-level numeric equality keeps its existing behavior. The same image tests
run natively and in WebAssembly.

The native host keeps the most recently demanded partition image. Full reads and
handler scans load rows, while keyed cold reads and bounded SQL windows continue
to use indexes. A batch starts with a private root and publishes it after the
SQLite commit. The next Lunch Poll recomputation uses this new revision without
rescanning the row table. A scope change, revision mismatch, offline upgrade or
reopening discards the cached root. Eligible cold views can build an image on a
read-only worker and revalidate the snapshot on the writer connection. The
server uses typed SQLite storage for its ballot and checked public reaction
relations. Other layouts, cached reference targets, general concurrent host
readers, and accounting for allocator overhead remain open.
