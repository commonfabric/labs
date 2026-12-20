---
name: pattern-iframe
description: Build a sandboxed guest with a typed contract and bound pattern handlers.
---

# Guest frames

Read `docs/specs/iframe-static-assets.md` and the guest frame rules in
`docs/specs/compiled-row-runtime/09-client-and-rendering.md`. Use
`patterns/examples/guest-counter/main.tsx` with its sibling `contract.ts` as the
minimal binding. `patterns/examples/guest-list/main.tsx` shows a collection.
Declare the document and script with `guest` from
`@commonfabric/pattern-language`.

Ship local assets. Pass only the projection the frame needs and declare each
event payload. Keep durable state and authority checks in the pattern. Test an
event from the frame, observe the host view, then change state from the host and
check the frame. Exercise reload and refusal separately. Follow
`skills/pattern-dev/SKILL.md` for compiling and testing the entry.
