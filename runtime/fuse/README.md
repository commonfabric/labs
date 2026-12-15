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

Use `--space` to select spaces, `--row-delegation` for a delegation file and
`--row-journal` for the journal directory. Run
`deno test -A --frozen runtime/fuse/` for the platform and projection tests.
