---
name: fuse-workflow
description: >
  Use when mounting a signed row deployment or working with projected files
  alongside the browser and CLI.
user-invocable: false
---

# FUSE workflow

Read `runtime/fuse/README.md` for the mount command. Use the deployment URL,
deployment identifier and identity for the same session as the browser. Confirm
the selected spaces and read bound before editing. Use
`runtime/fuse/row-mount/connection.ts` for connection and delegation options.

Inspect the entries a mount exposes before choosing a file. The projection and
write rules live in `runtime/fuse/row-mount/vfs.ts`. A refused operation does
not authorize retrying with a broader scope. After a write, verify the committed
value from the subscription in the browser.

For a mount failure, check the supervisor state in `runtime/fuse/mod.ts`, the
platform callbacks in `runtime/fuse/operations.ts` and the row handlers in
`runtime/fuse/row-mount/fuse.ts`. Run `deno test -A --frozen runtime/fuse/` for
the adapter tests.
