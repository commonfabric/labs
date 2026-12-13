# Offline transition client

Use this client for the
[deployment transition](../../docs/specs/compiled-row-runtime/13-lifecycle-and-migration.md#the-transition).
It calls ordinary verbs on an isolated compiled-row server. The operator
provisions the target spaces, memberships, installations and transition
principal before running it. The client does not create spaces or issue grants.

## Rehearse on copies

1. Prepare checkpointed memory v2 copies of every space at one synced position.
   Pass a single database or a flat directory of `.sqlite`, `.sqlite3` and `.db`
   files. The reader uses immutable read-only SQLite and refuses copies with
   WAL, shared memory or rollback journal files. It checks each whole file's
   SHA-256 before and after the run, including on failure.
2. Prepare the trusted inventory below. Keep seeds, profile controls, the report
   and the target server's database outside the source directory. Give the
   writer permission to call the selected verbs. Use distinct viewer identities
   to check access, including at least one reader and one outsider.
3. Run from the repository root. **Rehearsal writes to the selected target.**
   Use a fresh, disposable deployment for each new rehearsal.

```sh
deno run -A --frozen runtime/transition/cli.ts \
  --source /copies --target https://rehearsal.example.org \
  --config /private/inventory.json --identity /private/writer.seed \
  --carry topics,comments --rehearsal --verify \
  --viewer /private/owner.seed --viewer /private/member.seed \
  --viewer /private/outsider.seed --json
```

Use an HTTPS origin without a trailing slash, or HTTP on loopback. Seed files
contain 32 raw bytes or 64 hexadecimal digits. The writer defaults to
`CF_ROW_IDENTITY`. Omit `--json` for a readable summary. Protect both formats as
they can contain source data, identifiers and differences. The JSON report also
includes verified profile controls, event IDs and creation receipts.

Inspect per-kind omissions, refusals, identity decisions and viewer differences.
A successful exit permits reported omissions. A verification discrepancy,
unresolved committed creation, source integrity failure or operational error
exits nonzero. To resume after interruption, use exactly the same inventory,
copies, seeds, controls and target while the server still accepts the event
time. Stable event IDs let the server return the original receipts.

For cutover, stop admission across the deployment, drain admitted events, sync
and take new copies. Run again without `--rehearsal` against a fresh, closed
target. The owner reviews the report before opening it. If rejected, discard the
target and resume the original runtime. Once opened, keep the old databases
unwritten for the agreed archive period and repair issues on the new deployment.

## Inventory

Replace the placeholders and set `createdAtMs` to the run's start time in Unix
milliseconds. Pin the server's ML-DSA-65 DID. Each key in `spaces` is a source
basename. Use the old space DID for its ACL and the target space and instance
identifiers in lowercase hex. The plan file must match the installed executable.

```json
{
  "server": "<server DID>",
  "createdAtMs": 0,
  "spaces": {
    "board.sqlite": {
      "legacy": "<source space DID>",
      "space": "<64 hex digits>",
      "catalog": [
        {
          "pattern": "<board identity>",
          "schemaHash": "<topic hash>",
          "kind": "topics"
        },
        {
          "pattern": "<board identity>",
          "schemaHash": "<comment hash>",
          "kind": "comments"
        }
      ],
      "installations": {
        "topics": { "plan": "/plans/root.plan", "instance": "<instance ID>" },
        "comments": {
          "plan": "/plans/root.plan",
          "instance": "<same instance ID>"
        }
      }
    }
  },
  "bindings": [
    {
      "legacy": "<Ed25519 DID>",
      "publicKey": "<1952-byte ML-DSA-65 public key in hex>",
      "mldsa65Did": "<bound DID>",
      "signature": "<64-byte Ed25519 signature in hex>"
    }
  ]
}
```

- Match `patternIdentity.identity` on the document or its local result owner and
  `taggedHashStringOf` of the schema resolved by the state inspector. Each pair
  must be unique. Mark excluded kinds of state with `"state": "derived"`,
  `"view"`, `"pending"` or `"effect"` in the catalog. Only current space-scoped
  values with an explicit public root label, matching root schema hash and no
  restrictive label entries qualify.
- Export bindings from the deciding Home service's frozen pre-cutover records.
  The client checks each signed statement and derives the DID from the public
  key. Optional `bytes` gives the exact statement in hex. The signature alone
  cannot establish when the service accepted the binding. For profiles, supply
  `profiles` as an array of objects with `legacy` and `root` (signed Home root
  delegation bytes in hex). Set `controls` to an existing private directory.
  Keep the signed public control files for retries. The profile signing keys are
  discarded.
- The optional `addresses` object maps old space IDs to new root addresses. An
  installation may give a different output name in `view` and a creation site in
  `site` to select one minted row when a verb creates several.

## Carry contracts

Each row below describes one source document. The view must preserve row IDs.
The columns are listed in permanent field order. The authenticated writer is the
issuer. Historical names are text and no timestamp is synthesized.

| Kind       | Source fields               | Verb        | View and columns                             |
| ---------- | --------------------------- | ----------- | -------------------------------------------- |
| topics     | createdBy.name, body, title | file        | topics (author, body, issuer, number, title) |
| comments   | author.name, body, topic    | comment     | comments (author, issuer, text, topic)       |
| lunch-poll | title                       | addOption   | options (title)                              |
| fabrichat  | name, text                  | submit      | messages (name, text)                        |
| home       | role, spaceId, title        | recordSpace | spaces (role, rootAddress, spaceId, title)   |

Comments require a carried topic in the same installation and a declared local
reference or source ID. Retracted comments are omitted. Home resolves the space
ID and address through `addresses`. Text resembling a link stays text.

Check the installed interface before choosing a kind. Some fidelity entries
expose only UI or counts, or keep a handler private. A missing verb is a skip. A
missing projection for a carried kind or a truncated delivery (one window of up
to 65,536 rows) fails verification. Viewer checks reopen the source, resolve ACL
access through verified identities and read live views on separate signed
sessions. Each visible field and checked issuer counts as one match. Each
correctly hidden entity counts as one visibility match.

[mod.ts](mod.ts) exposes `runTransition`, custom `CarryMap` definitions,
`formatReport` and `verifyTransition(options, report)` for a fresh check without
replaying writes. Run
`deno test -A --frozen runtime/transition/test/transition.test.ts` from the
root. The suite builds the locked native compiler and server and exercises
SQLite fixtures with the Topics board handlers and test projections.
