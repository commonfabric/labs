---
paths:
  - "**/guest.ts"
  - "**/guest.tsx"
  - "**/guest.js"
---

# Iframe guests and their bundles

An iframe pattern's `guest.js` is build output, committed beside the
`guest.ts` or `guest.tsx` it is built from, and the pattern reads it as a data
file. It inlines everything the guest imports: its own modules,
`@commonfabric/iframe-sandbox`, part of the data model's codec, and pinned
`npm:` modules. So it goes stale on a change to any of those, and most often
on one that never touches a pattern at all, such as a change to the data
model.

`deno task bundle-iframe-guests` rebuilds every stale bundle in the tree, and
`deno task check-iframe-bundles` fails, naming the bundle, on one that differs
from what its source builds now. Rebuild in the same change that made a bundle
stale, and commit the rewritten `guest.js` files with it.

Every guest bundle is built by one command, held in
`tasks/iframe-guest-bundles.ts`: the `deno bundle` command the iframe pattern
guides give, run from the guest's own directory.
`scripts/write-iframe-wrapper.ts` builds through it as well, so a generated
wrapper's bundle is checked and rebuilt like any other. A React `guest.tsx`
names React's JSX factory in pragmas at its top, because the JSX settings the
build reads from the repository's configuration are the pattern runtime's.

A `guest.ts` that no `guest.js` sits beside, such as a module a guest imports
from a subdirectory, is not built as a bundle of its own. It is inlined into
the bundle of the guest that imports it, so a change to it makes that
`guest.js` stale, and the gate reports that bundle.
`docs/development/automated-gates.md` has the rest of what the gate reads.
