# Row filesystem

The mount opens a signed deployment through the row client.
[The entry point](mod.ts) loads the native FUSE library, registers the
[callbacks](operations.ts) and reports mount state to the supervisor.
[The row mount](row-mount/) maps paths to the projection and submits edits.

With FUSE installed, run from the repository root with a mount directory, server
URL, identity and deployment identifier.

```sh
deno run -A runtime/fuse/mod.ts "$MOUNTPOINT" --api-url "$URL" \
  --identity "$IDENTITY" --row-deployment "$DEPLOYMENT"
```

A row file holds JSON with the names the pattern declares, inside nested records
too. A string literal union shows its literal, and a tagged record shows an
object with its case name, such as `{"closed":{"by":"Ada"}}`. Write an event to
a verb's file in the same form. Nested fields show their positions as keys when
the installed plan does not record their names, or when a description is too
large to carry them. An event then uses those keys.

After a lost connection, a restart of the server or an expired session, the next
operation opens a new session. If the server ends or refuses the session for a
reason that a new one does not repair, operations fail until you mount again:
with `EACCES` when the identity, its delegation or its access no longer holds,
and otherwise with `EIO`. The mount reads the delegation file when it starts, so
mount again after you replace it. If a newer server gives a reason that the
mount does not know and states a time to wait, operations fail with `EAGAIN`
until that time has passed, and the next one opens a new session. A write
without an outcome stays in the journal. A later mount recovers it if it uses
the same server URL, identity, read bound, delegation and journal directory, and
selects the space of the write. With a delegation, it has to select the same
spaces.

Use `--space` to select spaces, `--row-delegation` for a delegation file and
`--row-journal` for the journal directory. Run
`deno test -A --frozen runtime/fuse/` for the platform and projection tests.
