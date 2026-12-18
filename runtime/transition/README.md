# Offline row transition

The tool reads frozen memory v2 copies and builds a new, stopped, signed row
directory. It requires Deno, Cargo, the locked Rust workspace and a private
working directory. Use an absolute `CARGO_TARGET_DIR` outside the checkpoint
tree to reuse builds.

## Cutover procedure

1. Stop admission, drain and sync the old runtime. Copy each checkpointed
   database into a private directory. Include the deciding Home records for
   every person or profile to carry. Keep the original databases untouched.
2. Prepare the inventory below. Keep the transition principal's ML-DSA-65 seed
   separate from the source. Only that principal's seed is an input.
3. Run from the repository root with a fresh target path. Redirect the report to
   a private file. It includes identifiers, public control statements and field
   values for any differences.

```sh
umask 077
deno run -A --frozen --config deno.jsonc runtime/transition/cli.ts \
  --source "$copies" --config "$inventory" --target "$new_directory" \
  --identity "$transition_seed" --carry topics,comments,lunch-poll,fabrichat \
  --json > "$report"
```

4. Inspect the proposed member lists on the terminal, including the temporary
   roles and directory readers. Enter `yes` to approve. Cancellation or closed
   input stops the run before any grant. Discard an incomplete deployment. A
   retry requires a new target.
5. Review the report and decide whether to open the result. Exit status 1
   indicates failure or a comparison difference. A successful process may still
   report omissions. Keep the old deployment stopped if the new one opens.
   Otherwise discard the new deployment and resume the old one.

Keep the loopback host isolated from other clients during the run. The tool
starts an empty `commonfabric-row-server`. The transition principal creates the
carried spaces and directory. Each new profile has a quota of one space to
create its own Home. The server receives signed genesis requests, conditional
pattern saves, instantiations, application calls and membership changes over
CRAB. Each grant and revoke has its own server nonce and signed terminal
evidence. The tool revokes each temporary member after checking and leaves each
carried space. A wildcard role still applies to any signed user.

The server stops before the final integrity check. The tool then publishes
`open.json` for a separate, owner-controlled start. The directory stores each
space's membership. Keep the server seed, directory data and client plans
together. The operator supplies routing for the inventory's authority and sets
creation quotas for users who will create Homes. The tool never opens the
deployment for users. Keep the transition key while the directory exists.

## Inventory

The keys under `spaces` are exact input filenames. The following illustrates the
shape with placeholders for source identifiers and document coordinates.

```json
{
  "authority": "rows.example.org",
  "controls": "/private/controls",
  "spaces": {
    "board.sqlite": { "legacy": "<old board DID>" },
    "person.sqlite": {
      "legacy": "<Ed25519 person DID>",
      "home": { "binding": "<current binding document ID>" }
    },
    "profile.sqlite": {
      "legacy": "<Ed25519 profile DID>",
      "home": { "root": "<current root document ID>" }
    },
    "poll.sqlite": {
      "legacy": "<old poll DID>",
      "catalog": [
        {
          "pattern": "<patternIdentity.identity>",
          "schemaHash": "<canonical stored schema hash>",
          "kind": "lunch-poll"
        }
      ]
    }
  }
}
```

The deciding service must identify its current record coordinates. This checkout
has no production Home binding registry to discover them. The reader uses the
current space-scoped document at each supplied coordinate, including patches. A
signed historical revision cannot substitute for a missing or invalid current
value. Trust the checkpoint and its coordinates only after checking their
provenance. Choosing a different document can select a different decision.

- A binding document's value has `legacy`, `publicKey` (hex), `mldsa65Did`,
  `signature` (hex) and optionally `bytes` (hex). Verification checks the
  earlier signature, key digest and principal. Inventory-level binding arrays
  cannot supply identities.
- A profile root value is the hex-encoded full, unexpired Ed25519 memory
  delegation to its person. The tool verifies it and makes a fresh profile with
  an IDENT-11 control to the carried person. The tool reads back the stored
  control and checks its bytes, issuer, delegate and signature. The profile then
  signs its Home genesis as sole owner so the server can check revocations. The
  tool discards the profile key after signing. Supply an existing private
  `controls` directory. It holds only public statements named by the profile's
  hex digest with a `.control` suffix. Retrying in a new deployment creates a
  fresh profile and Home. Use the successful run's `principalMap` to identify
  the profile.
- The report includes `principalMap`, identity failures, omitted member entries
  and item coordinates. The tool skips source Homes and spaces that lack a valid
  ACL or a carried owner. The transition owns a separate directory. Its
  server-side view compares the authenticated viewer with the typed recipient of
  each address.

## Carry maps and checks

An omitted catalog selects the [Topics result pairs](src/topic-inventory.ts). An
explicit catalog replaces that list. A declaration matches both the source
pattern identity and the canonical stored schema hash. Direct durable cells use
the kind names below. Results with kind `topic-view` and state `view` select
their local argument and its ordered comment list. The result itself stays
behind. The reader follows only declared whole-document links, also accepts
inline replies, and uses creation receipts for parent references.

| Kind                 | Source fields                                                 | Verb and projection |
| -------------------- | ------------------------------------------------------------- | ------------------- |
| topics               | title, body, createdBy.name or createdByName                  | file, topics        |
| comments             | body, author.name or authorName, parent from list or topic    | comment, comments   |
| lunch-poll           | title of a durable option                                     | addOption, options  |
| fabrichat            | name and text of a message                                    | submit, messages    |
| fabrichat (personal) | name, text and recipient from scope, label or recipient field | deliver, notes      |

The [bundled row patterns](patterns/) implement these ordinary write and read
interfaces. They are standalone applications with limited fields. They do not
install the full UI bundles under `patterns/`, migrate poll votes or reconstruct
chat attachments. Topic text uses continuation fields to preserve long bodies.
The event issuer is always the transition principal. A recorded author name is
data.

Q24 assigns an absent envelope to space access with bottom confidentiality and
integrity. Explicit public labels and supported personal messages are counted
separately from that default. For personal messages a single root User subject
and any user scope or recipient must agree. The destination uses a typed
ML-DSA-65 recipient and a server-side viewer filter. It does not recreate a
native CFC envelope. Unknown restrictions, explicit integrity, incomplete
envelopes and unsupported personal destinations stay behind. The report
separates `missingCarryMap`, `unmappedLabels`, `explicit` and `spaceGoverned`
per kind, with reasons for history and other exclusions.

Verification is mandatory. Independent sessions use one generated key per
represented role and an additional outsider. The verifier rereads the
checkpoint, checks visibility against its ACL, and compares projected fields,
issuers and minted references across all pages. Each named note must resolve to
its recipient. Temporary viewers check that no personal notes are visible. They
cannot read a note's name or text, so each viewer's result lists every carried
note under `unchecked` and counts none under `matches`. With the recipient's own
signing key, the comparison also checks names, text and the number of
occurrences of each note.

### Large boards

The evaluator limits an unwindowed result to 4,096 rows before the server
applies a subscription cursor. The tool instantiates the saved Topics pattern
again in the same space when a whole thread would take either view past that
limit. Each instance has its own numbering and directory address. Replies beyond
the limit in a single discussion are reported as `view-capacity`. Each viewer
check covers every instance.

## Offline Topics rehearsal

```sh
deno run -A --frozen --config deno.jsonc runtime/transition/rehearsal.ts \
  --snapshot "$copy" --target-dir "$scratch" --full --require-actual-carry --json
```

Run from the repository root with the explicit root configuration so Deno
resolves the workspace imports. Use a copy named after its space DID with
extension `.sqlite` or `.sqlite.gz`. The scratch parent must already exist
outside the archive. Use `--limit N` instead of `--full` for a bounded
selection. Strict mode requires at least one committed entity of each kind
unless one is explicitly exempted with `--allow-empty-kind`.

The rehearsal hashes the input and opens only a private immutable copy. It scans
the full board, requires an ACL with an owner and copies current documents,
schemas and label references into a disposable board. A generated owner and
reader have signed bindings in separate test Homes. This measures real data
carry and view parity with test membership. It establishes no authority for the
archived members. The runner removes scratch databases and the target on exit.

Run `deno test -A --frozen runtime/transition/test/` from the repository root
for the signed directory and inspector tests.
