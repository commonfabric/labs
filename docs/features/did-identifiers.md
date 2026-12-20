# Identifiers

A DID names a principal or space. An instance address also names a deployment
and a path. Keep the DID separate from display names and preserve the entire
address when passing an instance between clients.

Use `bin/cf identity` to check the selected signer's DID. A DID alone does
not establish membership. Check the [session](../specs/compiled-row-runtime/17-connection-and-compatibility.md),
[delegation](../specs/compiled-row-runtime/22-identity-and-delegation.md)
and [member relation](../specs/compiled-row-runtime/21-spaces-and-membership.md)
for authority. See [addresses](../specs/compiled-row-runtime/18-addresses.md)
for the grammar and [identity](../../base/identity/) for key handling.
