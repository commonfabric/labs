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
