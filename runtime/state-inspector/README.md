# State inspector

## Compiled row backups

From this package, run `deno task inspect summary /path/to/space.sqlite --json`
on a checkpointed backup with its adjacent journals. The inspector checks the
input hashes before and after inspection and runs core recovery only on a
verified private copy. It rejects a nonempty write-ahead log.

Keep the adjacent `.upgrade-<generation>` directories with the backup. Their
`rows` and `succession` files supply the executable plans and the owner or
follow admission for each upgrade. The report lists publications, signed
statements, follows, standing follows and upgrade records. It checks the
publisher chain, checks follow history and recomputes reach differences from the
retained plans.

For a directory space, each active entry in `revisions` gives the `lineage`,
root `hash`, revision and an `execution` check. Filter for
`execution.executable == false` to find plans rejected by the current verifier.
The `plan` and `reason` in that check identify the failing root or imported
executable. A null result means a required plan was unavailable. A true result
covers the root and its executable imports. Live bindings, permissions and
provider availability are checked at use. Historical entries without an
execution check carry no admission claim. `recompile` tells what came of the
server's last try to compile the plan again, and `recompile.refused` why there
is no new plan.

For directory spaces, `writerUpdates` lists changes to the authorized handlers
and trusted controls on retained fields and collections. An update from a
configured plan includes that predecessor. Configuration alone supplies no owner
admission and creates no entry. Each entry identifies the lineage, revision,
installation batch, owner, predecessor and installed plan. A release links to
its signed record. An explicit apply names the acting owner. A merge names the
owner who authorized the merge. The signed event retains the rehearsal's origin.
An automatic update names the issuer of the active lineage follow in the `owner`
field, including when a standing follow created that follow.

With `recorded: true`, the entry reports the writer sets committed with the
installation. These remain readable without the predecessor executable. A
trusted backup's follow history carries the approval mode and actor with the
signed upgrade. `admissionRevision` is the revision at approval. The local
`revision` can differ after a restore that omitted source-only edits. A release
link without the local admission mode reports `unknown` and leaves the owner
unset. With `recorded: false`, the inspector reconstructs a legacy change from
both retained executables using the current verifier, or reports an error if
either is missing or invalid. A malformed record fails inspection. Damage to the
catalog can prevent the store from opening.

Standalone source workers report retained approvals in `writerUpdates`. For
source workers and standalone generations, `succession[].writerChanges` is the
recorded list, empty for unchanged writers and null when no record exists. A
source-only edit of the same executable updates the revision on its link and
keeps the writer changes from the installation.

Pass `--server-did <deployment DID>` to pin the expected upgrade signer and
`--publication-source <source.sqlite>` to check remote release digests against a
checkpointed publisher backup. The inspector copies both backups before
decoding. An upgrade's `valid` is `true` when all checks pass, `false` on a
failed check and `null` when the pin or source evidence is unavailable. Without
a pin, `signatureValid` checks only the server named in the record.

Set `CF_INSPECTOR_DECODER` to a matching native decoder or install Rust and
cache the locked core dependencies for an offline build. The inspector uses the
native store for both standalone checkpoints and complete backups. Delegations,
revocations and acts-for records appear when the backup includes those
projections. An empty section gives no information about separate deployment
journals.
