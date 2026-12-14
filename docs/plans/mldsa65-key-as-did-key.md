# A signer's ML-DSA-65 key travels as a `did:key`

## Why

[`hybrid-identity.md`](../specs/hybrid-identity.md) gives an ML-DSA-65 key an
identifier, a `did:peer:3` that names a hash of the key, and sends the key
itself inside every signature made with it: a principal signature is the
1,952-byte key followed by the ML-DSA-65 signature. A signature field then holds
a key and a signature, and its length is what tells a reader which forms it
holds.

This plan sends the key as a key. Whatever an ML-DSA-65 principal signs names
its signer by the `did:key` of the ML-DSA-65 key, and the signature beside it is
the ML-DSA-65 signature alone. Every other mention of a principal stays its
identifier.

## Status

Not started. Step 1 of that specification's rollout changes no signer, and
signers take up ML-DSA-65 keys in step 2. The form changes without a reader for
both forms while this work, and the decision "Open" asks for about a bound
Ed25519 principal, land before that step. After it, signatures in the earlier
form are stored: a delegation that a self-owned space's key signs once cannot be
signed again.

## The rule

- A principal's identifier is what `hybrid-identity.md` says it is: an Ed25519
  principal's `did:key`, or an ML-DSA-65 principal's `did:peer:3`.
- The `did:key` of an ML-DSA-65 key K is
  `did:key:z<base58btc(varint(0x1211) || K)>`, 2,678 characters. Its text after
  `did:key:` is the text the identifier hashes after `.V`, so a reader derives
  the identifier from the `did:key` by hashing its text, without decoding it:

      did:peer:3z<base58btc(0x12 || 0x20 || SHA-256(".V" || "z…"))>

- A reader refuses a `did:key` that does not decode to the bytes `91 24`
  followed by 1,952 bytes, or whose text is not the base58btc encoding of those
  bytes, so a key has one `did:key` and one identifier.
- Where an ML-DSA-65 principal signs, what it signs names the signer by that
  `did:key`, and the signature there is the ML-DSA-65 signature, 3,309 bytes.
  The signed things are a delegation, a `session.open` or `connection.auth`
  invocation, a first-party HTTP request, a routed record, and an owner's
  release of a value by intent.
- Where a principal is named and does not sign, the name is its identifier: a
  delegation's `aud` and `sub`, a space, an access-list entry, an invite, and
  whatever a server records about a signer. A reader that compares a signer with
  one of these compares the identifier of the signer's `did:key`.
- The context of an ML-DSA-65 signature stays the UTF-8 identifier of the
  principal it is made as. FIPS 204 limits a context to 255 bytes, which a
  2,678-character `did:key` exceeds.
- An Ed25519 principal's `did:key` and its bare signature are unchanged. What an
  Ed25519 principal that has bound an ML-DSA-65 key sends is open.

## What it costs

For an ML-DSA-65 principal:

| What travels                                     | With the key in the signature | With this plan                |
| ------------------------------------------------ | ----------------------------- | ----------------------------- |
| A delegation's envelope                          | 5,520 bytes                   | 6,190 bytes                   |
| That envelope as `FabricBytes` in JSON           | 7,360 characters              | 8,254                         |
| An invocation's `iss` and signature, in JSON     | 57 + 7,015 = 7,072 characters | 2,678 + 4,412 = 7,090         |
| A request's two copies of its DID, and its proof | 57 + 61 + 7,015 = 7,133       | 2,678 + 2,682 + 4,412 = 9,772 |

The envelope is measured: one ML-DSA-65 principal's delegation to another, over
`/memory`, with itself as the subject and no expiry, issued by
`issueDelegation`, and the same fields encoded by the same codec with the
issuer's `did:key` as `iss` and the bare signature. The other rows are computed
from the lengths.

A signature travels as unpadded base64url nearly everywhere, and there the two
forms differ by 18 characters: an ML-DSA-65 key's `did:key` is 75 characters
longer than the key in base64url, and the 57-character identifier is no longer
sent beside it. Three carriers cost more than that:

- A delegation's envelope is binary, with its signature as bytes and its `iss`
  as text, as UCAN defines it, and the key as base58btc text is the 670 bytes in
  the table. A delegation keeps that standard form wherever it is presented as a
  proof. A JSON carrier writes the envelope's bytes as base64url, so there the
  one copy of the key is under two encodings, base58btc and then base64url over
  it.
- A routed statement is binary in the same way, and its principal is text. With
  the `did:key` there it is 669 bytes longer. No standard fixes how it travels,
  so its key stays under one encoding, base58btc alone: see "Open".
- An HTTP request names its signer in two places, `CF-User-DID` and,
  percent-encoded, the `proof-did` of `CF-Request-Auth`. It carries two copies
  of the key, each under one encoding.

## Where it stands

- **The principal signature.** `signAsPrincipal` in
  `base/identity/src/principals/principal-signature.ts` returns the key followed
  by the signature, and `verifyPrincipalSignature` reads the key from the front
  of the signature and tells the forms apart by length: 64, 5,261 or 5,325
  bytes. `Identity` builds the 5,325-byte bound form from `signAsPrincipal` and
  the binding statement's signature.
- **What a signer's DID may be.** `isPrincipalDID` admits an ML-DSA-65
  identifier or a canonical Ed25519 `did:key`, and refuses the `did:key` of an
  ML-DSA-65 key. `isWellFormedDID` refuses a DID longer than 256 characters.
  `isDIDKey` and `hasPrincipalMethod` decode nothing and admit that `did:key`,
  so a caller that admits a mention by one of them alone would record a
  principal under a second name.
- **Base58.** `base/identity/src/principals/base58.ts` encodes and does not
  decode. The `multiformats` decoder takes about 5 ms for an ML-DSA-65 key's
  `did:key` on one Apple silicon Mac, where that file's encoder takes 0.2 ms for
  the same bytes.
- **Delegations.** `checkPayload` in `base/identity/src/delegation.ts` requires
  `iss` and `aud` to be principal DIDs and `sub` to be one or `null`, and
  `verifyDelegation` verifies the signature against `iss`. These readers compare
  `iss`, `aud` and `sub` as strings:
  - `verifySessionOpenProofs` in `runtime/memory/v2/session-open-auth.ts`
    requires each `aud` to equal the next `iss`, and returns the first `iss` as
    the chain's root issuer and every `iss` as its issuers. The memory server
    (`runtime/memory/v2/server.ts`) reads the access list with the root issuer,
    and compares the issuers with the space and with its read-only peers.
  - `runtime/runner/src/storage/delegation-store.ts` requires each `aud` to
    equal the next `iss`, and takes a chain as rooted where its first `iss`
    equals the space.
  - `runtime/pattern-index/src/membership.ts` requires each `aud` to equal the
    next `iss` and every `sub` to equal the first `iss`, and
    `runtime/pattern-index/src/join.ts` requires a move's `sub` to equal its
    `iss`.
  - `runtime/cli/lib/pattern-named.ts`, `runtime/cli/lib/retire.ts`,
    `runtime/cli/lib/delegation.ts` and
    `runtime/piece/src/ops/profile-space-root.ts` compare a delegation's `iss`
    with a space or its `aud` with the signer.
- **Sessions.** `verifySignedInvocation` returns `invocation.iss` as the
  principal the open authenticated. The memory server reads the access list with
  it where the open carries no chain.
- **HTTP requests.** `runtime/runner/src/toolshed-http-auth.ts` sends the
  signer's DID in `CF-User-DID` and in the `proof-did` of `CF-Request-Auth`,
  signs it in the `user-did` line of the proof text, and requires the two sent
  values to be equal.
- **Routed records.** [`routed-mode-a.md`](../specs/memory-v2/routed-mode-a.md)
  has seven signed records: `mra1` by a client, `mrc1`, `mrr1`, `rpc1` and
  `rdb1` by a router, and `rph1` and `rdh1` by a toolshed. Each ends in a
  principal signature whose length `routedSignatureLength` in
  `runtime/memory/v2/routed-wire.ts` takes from the signer's DID and the
  record's length. A record names a principal in a `text` field of at most 256
  bytes, a statement's payload is at most 1,024 bytes, and a signed record at
  most 8,192. `verifyRoutedProof` compares the statement's principal with the
  receipt's as strings.
- **An owner's release by intent.**
  `runtime/memory/v2/cfc-owner-release-by-intent.ts` names the request's
  `signer`, carries its principal signature as base64url, stores the request and
  the signature in the committed record with the signer again as `owner`, and
  compares the signer with the space's owner as strings.
- **A key derived from a signature.** `blindedEntryKey` in
  `runtime/runner/src/cfc/custody-seal.ts` is a digest of a signature's bytes.
- **Test vectors.**
  [`hybrid-identity.json`](../../base/identity/test/vectors/hybrid-identity.json)
  holds principal signatures in the form with the key in front, and
  `hybrid-identity.md` has every implementation check itself against it.

## The steps

Each step changes `hybrid-identity.md`, the test vectors and the documents of
the carrier it touches in the same change.

1. **The `did:key` of an ML-DSA-65 key, in `base/identity`.** The `did:key` of a
   key, the identifier a `did:key` names, the key a `did:key` decodes to with a
   decoder as fast as the encoder, and verification of a bare ML-DSA-65
   signature against a `did:key`.
2. **Delegations.** `iss` is the issuer's `did:key` and the envelope's signature
   is the bare signature. One function in `base/identity` returns the identifier
   a delegation's `iss` names, and every reader under "Delegations" above
   compares through it, so a root issuer and a chain's issuers reach the memory
   server as identifiers.
3. **Invocations.** `session.open` and `connection.auth` name their signer by
   its `did:key`, and the principal a server authenticates, records and reads
   the access list with is the identifier.
4. **HTTP requests.** The request names its signer by its `did:key`, and the
   route receives the identifier.
5. **Routed records.** Each signed record's signature is the bare signature,
   once "Open" settles how a record's verifier gets the key.
6. **An owner's release by intent.** The request names its signer by its
   `did:key`, the record's `owner` is the identifier, and the comparison with
   the space's owner is of identifiers.
7. **The key leaves the principal signature.** With no carrier left that sends
   an ML-DSA-65 principal's key in front of its signature, the 5,261-byte form
   is removed. `signAsPrincipal`'s concatenation goes with it once the bound
   form no longer builds on it.

## The memory router

The memory router ([routed Mode A](../specs/memory-v2/routed-mode-a.md))
replaces the authentication of each `session.open` with authentication of the
connection. A client authenticates to the router with a signed `mra1` statement
in `connection.auth`. The router verifies the statement and vouches for the
client to each toolshed with an issuance and a receipt it signs, and the
client's sessions then open without a signature of their own. The router is a
Rust program in another repository, `commonfabric/infra/memory-router`, and it
reads, verifies and signs Ed25519 alone.

A principal that signs with an ML-DSA-65 key cannot authenticate through a
router that does not verify its statement. Until the router verifies and signs
with ML-DSA-65 keys in the form this plan gives, a deployment whose principals
sign with them runs with the router off: it leaves `MEMORY_PUBLIC_URL` unset, so
its clients open Memory at the toolshed, which verifies each `session.open` or
`connection.auth` itself.

With the router off no routed record is signed with an ML-DSA-65 key. Step 5 and
the two open questions about routed records are therefore settled with the
router's own change, and do not have to land before step 2 of the rollout.

## Open

- **A bound Ed25519 principal.** It signs as its Ed25519 `did:key` with an
  ML-DSA-65 key, and its 5,325-byte signature also carries the Ed25519 signature
  of the binding statement. Which field carries the ML-DSA-65 key's `did:key`,
  and which the binding statement's signature, is not decided. From step 2 of
  the rollout every Ed25519 principal signs in this form.
- **A routed record's principal.** A `did:key` of 2,678 characters fits neither
  a `text` field of 256 bytes nor a statement's 1,024-byte payload. Either the
  limits grow or the key reaches the verifier another way. The receipt names the
  statement's principal without signing as it, so the comparison between the two
  is of identifiers.
- **How a routed statement travels.** `connection.auth` carries the record as
  base64url in a JSON frame, which would put the key's base58btc text under a
  second encoding, base64url over base58btc: a record of 6,144 bytes in a frame
  of 8,255 characters, measured with a deployment name of 17 characters. The key
  travels under one encoding, so either the record travels as a binary frame, or
  the frame carries the principal as a string of its own beside the rest of the
  record.

- **A key derived from a signature.** `blindedEntryKey` in
  `runtime/runner/src/cfc/custody-seal.ts` is a digest of a signature's bytes.
- **Test vectors.**
  [`hybrid-identity.json`](../../base/identity/test/vectors/hybrid-identity.json)
  holds principal signatures in the form with the key in front, and
  `hybrid-identity.md` has every implementation check itself against it.

## The steps

Each step changes `hybrid-identity.md`, the test vectors and the documents of
the carrier it touches in the same change.

1. **The `did:key` of an ML-DSA-65 key, in `base/identity`.** The `did:key` of a
   key, the identifier a `did:key` names, the key a `did:key` decodes to with a
   decoder as fast as the encoder, and verification of a bare ML-DSA-65
   signature against a `did:key`.
2. **Delegations.** `iss` is the issuer's `did:key` and the envelope's signature
   is the bare signature. One function in `base/identity` returns the identifier
   a delegation's `iss` names, and every reader under "Delegations" above
   compares through it, so a root issuer and a chain's issuers reach the memory
   server as identifiers.
3. **Invocations.** `session.open` and `connection.auth` name their signer by
   its `did:key`, and the principal a server authenticates, records and reads
   the access list with is the identifier.
4. **HTTP requests.** The request names its signer by its `did:key`, and the
   route receives the identifier.
5. **Routed records.** Each signed record's signature is the bare signature,
   once "Open" settles how a record's verifier gets the key.
6. **An owner's release by intent.** The request names its signer by its
   `did:key`, the record's `owner` is the identifier, and the comparison with
   the space's owner is of identifiers.
7. **The key leaves the principal signature.** With no carrier left that sends
   an ML-DSA-65 principal's key in front of its signature, the 5,261-byte form
   is removed. `signAsPrincipal`'s concatenation goes with it once the bound
   form no longer builds on it.

## The memory router

The memory router ([routed Mode A](../specs/memory-v2/routed-mode-a.md))
replaces the authentication of each `session.open` with authentication of the
connection. A client authenticates to the router with a signed `mra1` statement
in `connection.auth`. The router verifies the statement and vouches for the
client to each toolshed with an issuance and a receipt it signs, and the
client's sessions then open without a signature of their own. The router is a
Rust program in another repository, `commonfabric/infra/memory-router`, and it
reads, verifies and signs Ed25519 alone.

A principal that signs with an ML-DSA-65 key cannot authenticate through a
router that does not verify its statement. Until the router verifies and signs
with ML-DSA-65 keys in the form this plan gives, a deployment whose principals
sign with them runs with the router off: it leaves `MEMORY_PUBLIC_URL` unset, so
its clients open Memory at the toolshed, which verifies each `session.open` or
`connection.auth` itself.

With the router off no routed record is signed with an ML-DSA-65 key. Step 5 and
the two open questions about routed records are therefore settled with the
router's own change, and do not have to land before step 2 of the rollout.

## Open

- **A bound Ed25519 principal.** It signs as its Ed25519 `did:key` with an
  ML-DSA-65 key, and its 5,325-byte signature also carries the Ed25519 signature
  of the binding statement. Which field carries the ML-DSA-65 key's `did:key`,
  and which the binding statement's signature, is not decided. From step 2 of
  the rollout every Ed25519 principal signs in this form.
- **A routed record's principal.** A `did:key` of 2,678 characters fits neither
  a `text` field of 256 bytes nor a statement's 1,024-byte payload. Either the
  limits grow or the key reaches the verifier another way. The receipt names the
  statement's principal without signing as it, so the comparison between the two
  is of identifiers.
- **How a routed statement travels.** `connection.auth` carries the record as
  base64url in a JSON frame, which would put the key's base58btc text under a
  second encoding, base64url over base58btc: a record of 6,144 bytes in a frame
  of 8,255 characters, measured with a deployment name of 17 characters. The key
  travels under one encoding, so either the record travels as a binary frame, or
  the frame carries the principal as a string of its own beside the rest of the
  record.
- **A request's two copies of its DID.** Whether a request sends two copies of
  the `did:key`, or one header carries the identifier. With two, a request's headers
  grow by about 2,600 characters, which matters to a server that limits the
  headers in total.
- **A key derived from a signature.** Whether the custody seal's entry key is
  made from a signature before this lands, since the bytes it digests change.
- **Length limits.** `isWellFormedDID`'s 256 characters, and every proxy, log
  and column a signer's DID passes through. `hybrid-identity.md` asks proxies
  for a header line of 8 KiB, which a `did:key` and a proof each fit.
- **Verifiers in other repositories.** They follow `hybrid-identity.md` and its
  vectors, and change with them.
