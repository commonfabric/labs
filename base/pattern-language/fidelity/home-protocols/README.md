# Compiled-row Home and sharing protocols

Install `Home` from [main.tsx](main.tsx) in a personal space with the principal
as its `owner` input. Only the owner has read access. Delivery requires sender
admission in that space. Use [home.lock](home.lock) to preserve the lineage and
the field, verb and view identifiers.

## What the owner sees

- `spaces` lists one entry per space. Call `recordSpace` after creation or
  redemption. The first write stamps `joinedAt` from the event clock. Later
  writes update the title, role and root address. Removing an absent entry does
  nothing.
- `deliverOffer` appends a pending row with the authenticated issuer. The
  handler writes the listing status in the delivery itself, without reading
  other offers. Its confidentiality ceiling lets the owner read the row. Sender
  access to a row requires an explicit user clause, which these rows lack.
- `activeOffers` selects pending rows for the owner. `inboxSummary` counts them.
  The owner passes an offer row reference to `dismissOffer` or, after joining,
  `acceptOffer`. Each decision is final. Acceptance alone grants no membership.
  Treat the note and target as sender input and verify the invitation before
  joining.

## Client contract

[protocols.ts](protocols.ts) accepts authenticated client operations. Writes
resolve after commit or redelivery. Failures reject and stop subsequent steps. A
fresh client for the same principal can repeat the original request without a
progress record.

| Operation | Identifier                               | Ordered steps                              |
| --------- | ---------------------------------------- | ------------------------------------------ |
| Join      | 16-byte invitation ID                    | `redeem`, `record-home-space`, `open-root` |
| Leave     | 32-byte space ID and 32-byte Home row ID | `leave`, `remove-home-space`               |
| Offer     | 16-byte invitation ID                    | `offer-invite`, `deliver-offer`            |

The [shared step encoder](steps.ts) is available at
`@commonfabric/pattern-language/home-steps`. Each ID is SHA-256 over the UTF-8
prefix `commonfabric/home/v1\0<decimal subject byte length>\0`, the subject
bytes and the UTF-8 step. Each `\0` denotes one zero byte. Home rows store
identifiers as lowercase hex. Reuse the same terms and title on retry.

The caller supplies the reviewed offer terms and an invitation ID generated once
for that offer. The receiver's 32-byte principal ID identifies their Home. An
open invitation's secret goes only to redemption. The join client returns the
role and root address from redemption and waits for the root's first frame. This
protocol requires a target with a designated root.

Call `runLeaveProtocol(client, spaceId)` for a membership recorded in Home. On
each attempt, `membershipRow` reads the owner's `spaces` view and resolves the
unique row for that space. Both steps use the space ID followed by the raw row
ID. Changing the title or role preserves that row ID. If the target has
committed and the device disconnects, another device reads the same Home row and
derives the same two event IDs.

The adapter must confirm removal or absence of the caller's own target entry
before removing the directory row. A refusal alone is insufficient. Return
`undefined` from `membershipRow` only when both entries are confirmed absent.
Reject incomplete reads and ambiguous matches. Finish cleanup before rejoining
the space. Recording the new membership then allocates a fresh Home row even
when the role, root address and join time are identical.

## Native verification and integration limits

From the repository root with the pinned Rust toolchain and cached crates, run

```sh
deno test -A --frozen --shuffle=$(deno task -q test-seed) base/pattern-language/fidelity/home-protocols/protocols.test.ts
```

The native case requires subprocess permission. It builds
`commonfabric-compiler`, checks the lock, verifies the executable again and
drives the compiled handlers and subscriptions through the Rust executor. The
fixture uses native space instances, invitation accounting and event admission,
deterministic test signatures, and an in-memory Home row snapshot. It replaces
the client between attempts while keeping the writers alive. This exercises
client disconnects. It does not simulate server recovery.

The server supports a complete, input-independent
[`verbRoles` declaration](../../../../runtime/core/server/src/describe/roles.rs)
including `sender`. Home declares `sender` for `deliverOffer` and `owner` for
the other verbs. The fixture evaluates that declaration and exercises sender
admission and commit checks directly. End-to-end offer delivery to an installed
Home over a sender-only server connection remains unverified by this suite.

The fixture evaluates the compiled summary at delivery before the first receiver
subscription. The plan stores pending status at commit and computes the views on
demand. It has no separate scheduled rule. No receiver process is needed to
maintain the listing.
