# Rehearsing an update against an isolated copy

Before changing a populated deployment, check the new entry against a
writable copy. Keep the original deployment and its keys protected. Never
run the copy against production connectors or allow clients to discover
it as another server for the same deployment.

This is for a pattern's new source. For a change to the runtime itself, read
[Updating patterns and updating the runtime](../common/concepts/updating-patterns-and-the-runtime.md).

## Prepare the copy

Use an authorized, consistent backup of the deployment. Include the
catalog, databases, referenced blobs and deployment metadata together.
See [signed space storage](../../runtime/core/server/README.md#signed-space-storage).
Restore to a separate directory on an isolated host. Block outbound effects
and restrict access to the test operator. Keep an untouched backup for
each fresh attempt.

## Compare and repeat

1. Serve the restored directory on a dedicated loopback port. Confirm the
   origin, selected principal and space before issuing any write.
2. Record the installed revision, lock, visible fields, counts and important
   links. Repeat the reads for a second viewer with different authority.
3. Use [the update commands](cf.md#spaces-and-source) to preview the entry
   against the expected revision. Review every field retirement or rename.
   Save to the copy only.
4. Repeat the reads, exercise a representative write and a refusal, then
   reload. Check the result after a restart. Investigate every unexplained
   difference before proceeding.

Stop the test server and discard the writable copy after the comparison.
For a retry, restore a fresh copy. Check the live revision again before an
authorized update. A changed base needs a fresh comparison.
