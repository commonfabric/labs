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
