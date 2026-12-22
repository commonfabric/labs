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
a verb's file in the same form. If a description is too large to carry its
nested names, nested fields show their positions as keys, and an event uses
those keys.

Use `--space` to select spaces, `--row-delegation` for a delegation file and
`--row-journal` for the journal directory. Run
`deno test -A --frozen runtime/fuse/` for the platform and projection tests.
